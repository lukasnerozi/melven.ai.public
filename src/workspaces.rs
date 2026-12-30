//! A tela dos workspaces: a lista ao lado (`home`) e os projetos do escolhido (`projects`).
pub mod cover;
mod folders;
mod form;
pub mod home;
mod projects;

use super::{Store, MelvenApp, Workspace};
use crate::store::{Chat, now};
use form::{Form, resolve_folder};
pub use form::short_path;
use crate::ds::{self, Variant, button, ds, icon, icon_button};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub struct Home {
    // A seleção acompanha a pasta quando uma resposta muda a ordem dos cartões.
    selected: Option<String>,
    pub confirm: Option<Gone>,
    form: Option<Form>,
    scroll: ScrollHandle,
    /// o formulário que acabou de fechar, para animar a saída
    form_last: Option<Form>,
    /// o menu e a pergunta das pastas do formulário
    folders: folders::Acts,
    /// título e texto da última pergunta antes de apagar, para animar a saída
    confirm_last: std::cell::RefCell<Option<(&'static str, String)>>,
    /// o campo de busca da lateral
    search: Option<(Entity<gpui_kit::component::input::InputState>, Subscription)>,
    /// projeto com o mouse em cima: os bichinhos dele se mexem
    over: Option<(String, std::time::Instant)>,
    /// quantos cartões cabem por linha, desde o último desenho
    cols: std::cell::Cell<usize>,
    /// seleção feita pelo teclado: mostra o anel de foco
    pub kbd: bool,
}

/// O que a pergunta antes de apagar vai tirar do app.
#[derive(Clone, PartialEq, Debug)]
pub enum Gone {
    Workspace(String),
    Project(String),
}

/// "1 chat", "3 chats".
pub fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// Onde o app abre: no workspace usado por último, se ainda existir.
pub fn opening(store: &Store, last: Option<&str>) -> Option<String> {
    let last = last.and_then(|id| store.workspace(id)).map(|w| w.id.clone());
    last.or_else(|| cards(store).first().map(|c| c.workspace.id.clone()))
}

impl Home {
    pub fn new() -> Self {
        Self {
            selected: None,
            confirm: None,
            form: None,
            scroll: ScrollHandle::new(),
            form_last: None,
            folders: Default::default(),
            confirm_last: Default::default(),
            search: None,
            over: None,
            cols: std::cell::Cell::new(2),
            kbd: false,
        }
    }
}

struct Card<'a> {
    workspace: &'a Workspace,
    projects: usize,
    chats: usize,
    last: f64,
}

fn cards(store: &Store) -> Vec<Card<'_>> {
    let mut cards: Vec<_> = store.workspaces.iter().map(|workspace| Card {
        workspace, projects: 0, chats: 0, last: workspace.added,
    }).collect();
    let ids: std::collections::HashMap<_, _> = cards.iter().enumerate().map(|(i, c)| (c.workspace.id.as_str(), i)).collect();
    let mut paths = std::collections::HashMap::new();
    for project in &store.projects {
        if let Some(&i) = ids.get(project.workspace.as_str()) {
            cards[i].projects += 1;
            paths.entry(project.path.as_str()).or_insert(i);
        }
    }
    for c in store.chats.iter().filter(|c| !c.empty()) {
        let Some(&i) = paths.get(c.cwd.as_str()) else { continue };
        let card = &mut cards[i];
        if card.chats == 0 || c.updated > card.last {
            card.last = c.updated;
        }
        card.chats += 1;
    }
    cards.sort_by(|a, b| b.last.total_cmp(&a.last));
    cards
}

/// Há quanto tempo, curto: "now", "5m ago", "2h ago", "3d ago"; depois, a data.
pub(crate) fn ago(at: f64, now: f64) -> String {
    let m = ((now - at) / 60.).max(0.) as u64;
    match m {
        0 => "now".into(),
        1..60 => format!("{m}m ago"),
        60..1440 => format!("{}h ago", m / 60),
        1440..10080 => format!("{}d ago", m / 1440),
        _ => ds::when(at).split(',').next().unwrap_or_default().into(),
    }
}

impl Home {
    /// Um formulário ou uma pergunta na frente de tudo.
    pub(crate) fn asking(&self) -> bool {
        self.form.is_some() || self.confirm.is_some()
    }
}

impl MelvenApp {
    /// O que foi usado por último, de todos os workspaces.
    pub fn show_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_room(cx);
        self.overview.shown = false;
        self.workspace = None;
        self.side.project = None;
        let search = self.home.search.take();
        self.home = Home { search, ..Home::new() };
        self.clear_search(window, cx);
        self.switch_chat(None, window, cx);
    }

    /// `melven <pasta>`: abre o projeto dela, criando se for nova.
    pub fn open_path(&mut self, raw: &str, window: &mut Window, cx: &mut Context<Self>) {
        let result = resolve_folder(raw).and_then(|path| {
            self.store.register(&path).map_err(|e| format!("Couldn't save the project. {e}"))?;
            Ok(path)
        });
        match result {
            Ok(path) => self.open_project(&path, window, cx),
            Err(error) => {
                self.toasts.slip(error);
                cx.notify();
            }
        }
    }

    /// Diálogo de novo/editar workspace, se estiver aberto.
    pub fn render_workspace_form(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.home.form.as_ref().is_some_and(|f| f.repick.is_some()) {
            // o campo só muda fora do desenho
            cx.defer_in(window, |this, window, cx| {
                if let Some(path) = this.home.form.as_mut().and_then(|f| f.repick.take()) {
                    this.pick_folder(&path, window, cx);
                }
            });
        }
        let open = self.home.form.is_some();
        let fade = self.fx.show("ws-form", open, 130)?;
        let lift = self.fx.show("ws-form-card", open, 200).unwrap_or(0.);
        let _shade = ds::faded(fade);
        let form = self.home.form.as_ref().or(self.home.form_last.as_ref())?;
        Some(self.render_form(form, (fade, lift), window, cx).into_any_element())
    }

    /// Escolhe um workspace: os projetos dele aparecem ao lado.
    pub fn open_workspace(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.workspace(id).is_none() {
            return self.show_home(window, cx);
        }
        self.close_room(cx);
        self.toasts.retry();
        self.close_form();
        self.home.confirm = None;
        self.home.scroll = ScrollHandle::new();
        self.clear_search(window, cx);
        self.home.kbd = false;
        self.home.over = None;
        self.overview.shown = false;
        self.workspace = Some(id.into());
        self.side.set_last(id);
        self.side.project = None;
        self.home.selected = self.project_cards().first().map(|c| home::project_row(&c.project.path));
        self.switch_chat(None, window, cx);
    }

    /// Volta do projeto para a página dos projetos do workspace.
    pub fn show_projects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.workspace.clone() {
            Some(id) => self.open_workspace(&id, window, cx),
            None => self.show_home(window, cx),
        }
    }

    /// Os projetos que saem com isto.
    fn going(&self, gone: &Gone) -> Vec<String> {
        match gone {
            Gone::Project(path) => vec![path.clone()],
            Gone::Workspace(id) => self.store.projects_in(id).into_iter().map(|p| p.path.clone()).collect(),
        }
    }

    fn busy(&self, paths: &[String]) -> bool {
        self.running.keys().any(|id| self.store.head(id).is_some_and(|c| paths.contains(&c.cwd)))
    }

    pub fn request_remove(&mut self, gone: Gone, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.toasts.retry();
        self.home.confirm = None;
        if self.busy(&self.going(&gone)) {
            let what = if matches!(gone, Gone::Project(_)) { "project" } else { "workspace" };
            self.toast(crate::toast::Kind::Warning, format!("Wait for the agent to finish before deleting this {what}"), None, cx);
        } else {
            self.home.confirm = Some(gone);
        }
        cx.notify();
    }

    fn confirm_remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gone) = self.home.confirm.take() else { return };
        let paths = self.going(&gone);
        let lost: Vec<String> = self.store.chats.iter().filter(|c| paths.contains(&c.cwd)).map(|c| c.id.clone()).collect();
        let (name, result) = match &gone {
            Gone::Workspace(id) => (self.store.workspace(id).map(|w| w.name.clone()), self.store.remove_workspace(id)),
            Gone::Project(path) => (self.store.project(path).map(|p| p.name.clone()), self.store.remove_project(path)),
        };
        if let Err(e) = result {
            self.toasts.error(format!("Couldn't delete it. {e}"));
            return cx.notify();
        }
        for id in &lost {
            self.close_term(id, cx);
            self.side.unread.remove(id);
        }
        self.drafts.retain(|id, _| !lost.contains(id));
        self.attached.retain(|id, _| !lost.contains(id));
        self.prune_thumbs();
        for path in &paths {
            self.files.drop_shell(std::path::Path::new(path));
        }
        let main = self.side.project.clone();
        let here = self.folder().is_some_and(|f| paths.contains(&f));
        self.settle_projects();
        match gone {
            // o que está à vista não muda ao apagar outro
            Gone::Workspace(id) if self.workspace.as_ref() != Some(&id) => {}
            Gone::Workspace(_) => self.show_home(window, cx),
            // o projeto aberto, ou nenhum: a página dos projetos
            Gone::Project(path) => match main.filter(|m| *m != path) {
                Some(main) if here => self.open_project(&main, window, cx),
                Some(_) => {}
                None => self.show_projects(window, cx),
            },
        }
        self.toast(crate::toast::Kind::Success, format!("“{}” deleted", ds::cut(&name.unwrap_or_default(), 40)), None, cx);
    }

    fn confirm_text(&self, gone: &Gone) -> (&'static str, String) {
        let paths = self.going(gone);
        let chats = self.store.chats.iter().filter(|c| paths.contains(&c.cwd) && !c.empty()).count();
        let its = |n: usize, what: &str| if n == 1 { format!("its {what}") } else { format!("its {}", count(n, what)) };
        match gone {
            Gone::Project(path) => {
                let name = self.store.project(path).map_or(String::new(), |p| ds::cut(&p.name, 40));
                let with = if chats == 0 { String::new() } else { format!(" and {}", its(chats, "chat")) };
                ("Delete project?", format!("This removes “{name}”{with} from Melven. The folder stays on your computer."))
            }
            Gone::Workspace(id) => {
                let name = self.store.workspace(id).map_or(String::new(), |w| ds::cut(&w.name, 40));
                let with = match (paths.len(), chats) {
                    (0, _) => String::new(),
                    (n, 0) => format!(" and {}", its(n, "project")),
                    (n, c) => format!(", {} and {}", its(n, "project"), count(c, "chat")),
                };
                let stay = match paths.len() {
                    0 => "",
                    1 => " The folder stays on your computer.",
                    _ => " The folders stay on your computer.",
                };
                ("Delete workspace?", format!("This removes “{name}”{with} from Melven.{stay}"))
            }
        }
    }

    /// A pergunta antes de apagar um workspace ou um projeto.
    pub fn render_confirm(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = ds(cx);
        let open = self.home.confirm.is_some();
        if let Some(gone) = &self.home.confirm {
            *self.home.confirm_last.borrow_mut() = Some(self.confirm_text(gone));
        }
        let fade = self.fx.show("confirm", open, 130)?;
        let lift = self.fx.show("confirm-card", open, 200).unwrap_or(0.);
        let (title, text) = self.home.confirm_last.borrow().clone()?;
        let _shade = ds::faded(fade);
        let body = div()
            .v_flex()
            .child(div().mt(px(-20.)).mb(px(24.)).text_size(px(14.)).line_height(px(20.)).text_color(d.text_on_muted).child(text))
            .child(
                div()
                    .h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        button("cancel-remove", "Cancel", None, Variant::Secondary, &d)
                            .on_click(cx.listener(|this, _, window, cx| this.cancel_home_action(window, cx))),
                    )
                    .child(
                        button("confirm-remove", "Delete", None, Variant::Danger, &d)
                            .on_click(cx.listener(|this, _, window, cx| this.confirm_remove(window, cx))),
                    ),
            );
        Some(crate::dialog(title, body, cx.listener(|this, _, window, cx| this.cancel_home_action(window, cx)), (fade, lift), &d))
    }

    fn cancel_home_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_form();
        self.home.confirm = None;
        self.toasts.retry();
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Teclas do menu do terminal e da lista "/", pegas antes de o campo de texto usá-las.
    pub fn early_key(&mut self, stroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let key = stroke.key.as_str();
        let mods = stroke.modifiers;
        if let Some(used) = self.help_key(stroke, cx) {
            return used;
        }
        if let Some(used) = self.shell_key(stroke, window, cx) {
            return used;
        }
        if self.files_key(stroke, window, cx) {
            return true;
        }
        if self.room_key(stroke, window, cx) {
            return true;
        }
        // com o cursor num arquivo aberto, o teclado é dele
        if self.in_file(window, cx) {
            return false;
        }
        if self.home_key(stroke, window, cx) {
            return true;
        }
        // a tela do agente pede um texto (o código do login): colar vai para ela, sem a quebra do fim.
        // Num menu de opções não: o texto colado poderia escolher uma
        if self.popup == crate::Popup::None
            && key == "v"
            && mods.control
            && !mods.alt
            && self.menu().is_some_and(|m| m.options.is_empty())
            && let Some(text) = cx.read_from_clipboard().and_then(|c| c.text())
        {
            let text = text.trim().to_string();
            if !text.is_empty() {
                self.type_in(crate::term::Cmd::Paste(text), cx);
            }
            return true;
        }
        // com um menu do terminal aberto, as teclas vão para ele
        if self.popup == crate::Popup::None && self.menu().is_some() && !mods.control && !mods.alt && !mods.platform {
            let name = match key {
                "up" => "Up",
                "down" => "Down",
                "left" => "Left",
                "right" => "Right",
                "tab" => "Tab",
                "enter" => "Enter",
                "escape" => "Escape",
                "backspace" => "BSpace",
                _ => stroke.key_char.as_deref().unwrap_or(""),
            };
            if !name.is_empty() {
                self.type_in(crate::term::Cmd::Key(name.into()), cx);
                return true;
            }
        }
        if matches!(key, "up" | "down") && !mods.modified() && self.recall(key == "up", window, cx) {
            return true;
        }
        if self.current.is_some()
            && self.popup == crate::Popup::None
            && matches!(key, "up" | "down" | "tab" | "escape")
            && self.slash_key(key, window, cx)
        {
            return true;
        }
        false
    }

    pub fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.key_used {
            cx.stop_propagation();
            return;
        }
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        if key == "escape" && self.popup == crate::Popup::Settings {
            self.settings_escape(cx);
            cx.stop_propagation();
            return;
        }
        if key == "escape" && self.popup == crate::Popup::Pet && self.selects.close() {
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if key == "escape" && self.popup != crate::Popup::None {
            self.popup = crate::Popup::None;
            cx.notify();
            cx.stop_propagation();
            return;
        }
        // Esc dentro de um arquivo não para a resposta do agente
        if key == "escape" && self.in_file(window, cx) {
            return;
        }
        if key == "escape" && self.home.confirm.is_some() {
            self.cancel_home_action(window, cx);
            cx.stop_propagation();
            return;
        }
        // o formulário também abre por cima de um chat: Esc fecha ele, sem mexer no chat
        if key == "escape" && self.home.form.is_some() {
            if !self.folder_escape(window, cx) {
                self.cancel_home_action(window, cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.overview_key(key, mods, window, cx) {
            return;
        }
        if let Some(id) = &self.current {
            let picking = self
                .store
                .get(id)
                .is_some_and(|c| c.empty() && !c.picked);
            if key == "escape" && self.running.contains_key(id) {
                self.stop(cx);
                cx.stop_propagation();
            } else if (mods.control && key == "g") || (picking && key == "escape") {
                self.show_projects(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if mods.control && key == "g" {
            // de uma sala para os projetos; dali, para os recentes
            match self.side.project {
                Some(_) => self.show_projects(window, cx),
                None => self.show_home(window, cx),
            }
            cx.stop_propagation();
            return;
        }
        // uma sala vazia: não há cartões na tela
        if self.side.project.is_some() || self.popup != crate::Popup::None {
            return;
        }
        if key == "escape" {
            self.clear_search(window, cx);
            self.cancel_home_action(window, cx);
            cx.stop_propagation();
            return;
        }
        // escrevendo na busca, só o Enter é da página
        let typing = self.searching(window, cx);
        if typing && key != "enter" {
            return;
        }
        if self.home.form.is_some() || mods.control || mods.platform || mods.alt {
            return;
        }
        match key {
            "up" | "down" | "left" | "right" => self.home_step(key, cx),
            "n" if self.workspace.is_some() => self.new_project(false, window, cx),
            "n" => self.new_workspace(window, cx),
            // com a pergunta aberta, Enter não abre o que está atrás dela
            "enter" | "space" if self.home.confirm.is_some() => {}
            "enter" | "space" => match self.home.selected.clone() {
                // o campo vazio não escolhe nada
                _ if typing && !self.home.kbd => {}
                Some(id) => self.open_row(&id, window, cx),
                None if self.store.workspaces.is_empty() => self.new_workspace(window, cx),
                None if self.workspace.is_some() => self.new_project(false, window, cx),
                None => {}
            },
            "delete" | "backspace" if !event.is_held => {
                if self.home.confirm.is_some() {
                    self.confirm_remove(window, cx);
                } else if let Some(id) = self.home.selected.clone() {
                    if let Some(path) = id.strip_prefix("project ") {
                        self.request_remove(Gone::Project(path.into()), window, cx);
                    } else if self.store.workspace(&id).is_some() {
                        self.request_remove(Gone::Workspace(id), window, cx);
                    }
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Vai até uma conversa, de onde quer que se esteja; com a sala dela à vista, continua na sala.
    pub fn open_recent(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.store.head(id).map(|c| c.cwd.clone()) else { return };
        if self.can_open(&path, cx) {
            self.toasts.retry();
            self.switch_chat(Some(id.into()), window, cx);
        }
    }
}

/// A primeira tela de quem abre o app sem nada ainda: os agentes deste computador e o primeiro passo.
fn welcome(app: &MelvenApp, cx: &mut Context<MelvenApp>) -> impl IntoElement {
    let d = ds(cx);
    let agents = app.render_welcome_agents(cx);
    let line = |size: f32, height: f32, color, text: &'static str| {
        div().flex_none().text_center().text_size(px(size)).line_height(px(height)).text_color(color).child(text)
    };
    div().id("welcome").size_full().overflow_y_scroll().child(
        div()
            .v_flex()
            .min_h_full()
            .items_center()
            .justify_center()
            .px(px(24.))
            .py(px(32.))
            .child(crate::empty::drawing(crate::empty::Art::Workspaces, 200., &d).mb(px(20.)))
            .child(line(24., 32., d.text_strong, "Welcome to Melven"))
            .child(line(14., 20., d.text_secondary, "Your AI agents, side by side, in one place.").mt(px(4.)))
            .child(div().w_full().max_w(px(440.)).mt(px(28.)).child(agents))
            .child(
                div().flex_none().mt(px(28.)).child(
                    button("empty-new", "Create your first workspace", Some("plus"), Variant::Primary, &d)
                        .on_click(cx.listener(|this, _, window, cx| this.new_workspace(window, cx))),
                ),
            )
            .child(line(12., 16., d.text_secondary, "A workspace groups your projects. You choose the folders next.").mt(px(10.))),
    )
}

#[cfg(test)]
mod tests {
    use super::{Store, cards, opening, resolve_folder, short_path};
    use crate::store::Item;
    use std::fs;

    #[test]
    fn a_known_folder_is_not_added_twice() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().to_str().unwrap();
        let file = tmp.path().join("workspaces.json");
        fs::write(&file, serde_json::json!([{"path":path,"name":"Meu app","added":12.5}]).to_string()).unwrap();
        let mut store = Store::load(tmp.path().into()).unwrap();
        store.register(&resolve_folder(&format!("{path}/.")).unwrap()).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        assert_eq!(value, serde_json::json!([{"id":path,"name":"Meu app","added":12.5}]));
        assert_eq!(store.projects.len(), 1);
    }

    #[test]
    fn art_is_given_once_and_kept() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("workspaces.json"), r#"[{"path":"/a","name":"a"},{"path":"/b","name":"b","art":31}]"#).unwrap();
        let mut store = Store::load(tmp.path().into()).unwrap();
        let given = store.projects[0].art;
        assert!(given.is_some() && store.projects[1].art == Some(31));
        store.set_art("/b", 42).unwrap();
        let again = Store::load(tmp.path().into()).unwrap();
        assert_eq!((again.projects[0].art, again.projects[1].art), (given, Some(42)));
    }

    #[test]
    fn image_is_saved_replaced_and_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::load(tmp.path().into()).unwrap();
        let ws = store.add_workspace("a").unwrap();
        let path = "/a";
        store.add_project(&ws, path, "a", 1).unwrap();
        let files = || fs::read_dir(tmp.path().join("images")).map_or(0, |d| d.count());
        store.set_image(path, Some(b"1")).unwrap();
        let first = store.projects[0].image.clone().unwrap();
        store.set_image(path, Some(b"2")).unwrap();
        let second = Store::load(tmp.path().into()).unwrap().projects[0].image.clone().unwrap();
        assert!(first != second && files() == 1);
        assert_eq!(fs::read(tmp.path().join("images").join(second)).unwrap(), b"2");
        store.set_image(path, None).unwrap();
        assert!(store.projects[0].image.is_none() && files() == 0);
        store.set_image(path, Some(b"3")).unwrap();
        store.remove_workspace(&ws).unwrap();
        assert_eq!(files(), 0);
    }

    #[test]
    fn discovers_saved_chats_sorts_and_ignores_empty_chats() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("chats.json");
        fs::write(
            &file,
            r#"[
            {"cwd":"/a","agent":"codex","updated":10,"items":[{"k":"user","t":"x"}]},
            {"cwd":"/b","agent":"claude","updated":20,"items":[{"k":"user","t":"x"}]},
            {"cwd":"/a","agent":"claude","updated":30,"items":[{"k":"user","t":"x"}]},
            {"cwd":"/a","agent":"codex","updated":25,"items":[{"k":"user","t":"x"}]},
            {"cwd":"/c","agent":"ollama","updated":50,"items":[]}
        ]"#,
        )
        .unwrap();
        let store = Store::load(tmp.path().into()).unwrap();
        let list = cards(&store);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].workspace.name, "a");
        assert_eq!(list[0].chats, 3);
        assert_eq!(list[0].last, 30.);
        assert_eq!((list[1].workspace.name.as_str(), list[1].projects, list[1].chats), ("b", 1, 1));
        // abre no usado por último; se ele não existe mais, no que tem a conversa mais nova
        let (a, b) = (list[0].workspace.id.clone(), list[1].workspace.id.clone());
        assert_eq!((opening(&store, Some(&b)), opening(&store, Some("x")), opening(&store, None)), (Some(b), Some(a.clone()), Some(a)));
        assert!(tmp.path().join("workspaces.json").is_file());
    }

    #[test]
    fn removal_keeps_files_and_other_projects() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::load(tmp.path().into()).unwrap();
        for name in ["a", "ab"] {
            let dir = tmp.path().join(name);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("README.md"), "Olá").unwrap();
            let path = dir.to_str().unwrap();
            store.register(path).unwrap();
            let id = store.new_chat("codex", path);
            store
                .get_mut(&id)
                .unwrap()
                .items
                .push(Item::User { t: "Oi".into(), at: 0., voice: false, files: vec![] });
        }
        store.save().unwrap();
        store
            .remove_project(tmp.path().join("a").to_str().unwrap())
            .unwrap();
        let store = Store::load(tmp.path().into()).unwrap();
        assert_eq!((store.workspaces.len(), store.projects.len()), (2, 1));
        assert_eq!(store.projects[0].name, "ab");
        assert_eq!(store.chats.len(), 1);
        assert_eq!(store.chats[0].cwd, store.projects[0].path);
        assert_eq!(fs::read_to_string(tmp.path().join("a/README.md")).unwrap(), "Olá");
    }

    #[test]
    fn bad_json_is_not_overwritten() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("workspaces.json");
        fs::write(&file, "[").unwrap();
        assert!(Store::load(tmp.path().into()).is_err());
        assert_eq!(fs::read_to_string(file).unwrap(), "[");
    }

    #[test]
    fn home_shortcut_round_trips() {
        let home = std::env::home_dir().unwrap().canonicalize().unwrap();
        assert_eq!(
            resolve_folder(&short_path(home.to_str().unwrap())).unwrap(),
            home.to_str().unwrap()
        );
        assert_eq!(resolve_folder("~").unwrap(), home.to_str().unwrap());
    }
}
