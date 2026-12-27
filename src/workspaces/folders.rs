//! O que dá para fazer nas pastas do diálogo de projeto novo: criar, renomear e apagar (para a lixeira).
use super::form::{folders, home_dir};
use super::*;
use crate::store::Project;
use crate::files::{moved, name_of, new_folder, rename, trash};
use gpui_kit::component::input::{InputEvent, InputState};
use std::path::Path;
use std::time::{Duration, Instant};

/// O menu de uma pasta, e onde foi aberto.
#[derive(Clone)]
struct Menu {
    path: String,
    at: Point<Pixels>,
}

#[derive(Default)]
pub(super) struct Acts {
    menu: Option<Menu>,
    menu_last: std::cell::RefCell<Option<Menu>>,
    /// o clique que fecha o menu não o abre de novo
    shut: Option<(String, Instant)>,
    /// a pasta que vai para a lixeira, se a pessoa confirmar
    ask: Option<String>,
    ask_last: std::cell::RefCell<Option<String>>,
    /// o que não deu certo, embaixo da árvore
    pub note: Option<String>,
}

impl Acts {
    pub fn clear(&mut self) {
        (self.menu, self.ask, self.note) = (None, None, None);
    }

    pub fn menu_on(&self, path: &str) -> bool {
        self.menu.as_ref().is_some_and(|m| m.path == path)
    }
}

/// A linha da árvore que virou campo de texto.
pub(super) struct Naming {
    /// a pasta que muda de nome ou, criando, a que vai receber a nova
    pub path: String,
    pub new: bool,
    pub input: Entity<InputState>,
    _typing: Subscription,
}

/// Por que esta pasta não pode mudar de nome nem ser apagada aqui.
fn locked(path: &str, home: &str, projects: &[Project]) -> Option<&'static str> {
    let path = Path::new(path);
    if Path::new(home).starts_with(path) {
        return Some("Your home folder");
    }
    // um atalho pode levar à pasta de um projeto
    let real = path.canonicalize().unwrap_or_else(|_| path.into());
    let used = |p: &Project| [path, &real].iter().any(|dir| Path::new(&p.path).starts_with(dir));
    projects.iter().any(used).then_some("Used by a project")
}

impl MelvenApp {
    pub(super) fn open_folder_menu(&mut self, path: &str, at: Point<Pixels>, cx: &mut Context<Self>) {
        let acts = &mut self.home.folders;
        if acts.shut.take().is_some_and(|(p, t)| p == path && t.elapsed() < Duration::from_millis(300)) {
            return;
        }
        acts.menu = Some(Menu { path: path.into(), at });
        cx.notify();
    }

    /// Esc fecha primeiro o que está por cima do diálogo. Diz se havia algo.
    pub(super) fn folder_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let acts = &mut self.home.folders;
        if acts.ask.take().is_some() || acts.menu.take().is_some() {
            cx.notify();
            return true;
        }
        let naming = self.home.form.as_ref().is_some_and(|f| f.naming.is_some());
        if naming {
            self.stop_folder(window, cx);
        }
        naming
    }

    fn name_folder(&mut self, path: String, new: bool, window: &mut Window, cx: &mut Context<Self>) {
        let name = if new { "New folder".to_string() } else { name_of(Path::new(&path)) };
        let end = name.len();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        input.update(cx, |s, cx| {
            s.focus(window, cx);
            s.set_selected_range(0..end, cx);
        });
        let _typing = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::PressEnter { .. } => {
                this.finish_folder(window, cx);
            }
            InputEvent::Change => {
                this.home.folders.note = None;
                cx.notify();
            }
            _ => {}
        });
        self.home.folders.note = None;
        if let Some(form) = &mut self.home.form {
            form.naming = Some(Naming { path, new, input, _typing });
        }
        cx.notify();
    }

    /// Uma linha nova na pasta escolhida, pronta para receber o nome.
    pub(super) fn start_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.home.form else { return };
        let current = form.current(cx);
        // um caminho digitado que não está na árvore: a pasta nasce na pessoal, à vista
        let parent = if form.has(&current) { current } else { home_dir() };
        self.open_folder(&parent, cx);
        self.fx.forget("tree-row-//new");
        self.fx.forget("tree-fade-//new");
        self.fx.slide("tree-row-//new", false);
        self.fx.show("tree-fade-//new", false, 130);
        self.name_folder(parent, true, window, cx);
        if let Some(form) = &self.home.form {
            form.scroll_to_new();
        }
    }

    /// Desiste do nome.
    pub(super) fn stop_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.home.folders.note = None;
        if let Some(form) = &mut self.home.form
            && form.naming.take().is_some()
        {
            // o Enter seguinte é o do diálogo
            form.path.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    /// Cria ou renomeia. `false`: não deu, e o campo continua para corrigir.
    pub(super) fn finish_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(form) = &self.home.form else { return false };
        let Some(n) = &form.naming else { return true };
        let (path, new) = (n.path.clone(), n.new);
        let name = n.input.read(cx).value().trim().to_string();
        let old = Path::new(&path);
        if !new && name == name_of(old) {
            self.stop_folder(window, cx);
            return true;
        }
        let done = if new {
            new_folder(old, &name)
        } else if let Some(why) = locked(&path, &home_dir(), &self.store.projects) {
            Err(format!("This folder can’t be renamed: {}", why.to_lowercase()))
        } else {
            rename(old, &name)
        };
        let to = match done {
            Ok(to) => to,
            Err(e) => {
                self.home.folders.note = Some(e);
                cx.notify();
                return false;
            }
        };
        self.stop_folder(window, cx);
        let made = to.display().to_string();
        let Some(form) = &mut self.home.form else { return true };
        let current = form.current(cx);
        // o que estava aberto dentro dela continua aberto
        let follow = |p: &str| moved(Path::new(p), old, &to).map_or_else(|| p.to_string(), |p| p.display().to_string());
        if !new {
            form.open = form.open.drain().map(|p| follow(&p)).collect();
            let all = form.children.drain();
            form.children = all.map(|(p, l)| (follow(&p), l.into_iter().map(|(q, n)| (follow(&q), n)).collect())).collect();
        }
        if let Some(parent) = to.parent()
            && let Ok(list) = folders(parent)
        {
            form.children.insert(parent.display().to_string(), list);
        }
        if new {
            self.pick_folder(&made, window, cx);
        } else {
            if Path::new(&current).starts_with(old) {
                self.pick_folder(&follow(&current), window, cx);
            }
            self.files_renamed(old, &to, window, cx);
        }
        true
    }

    fn trash_folder(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.home.folders.ask.take() else { return };
        cx.notify();
        if locked(&path, &home_dir(), &self.store.projects).is_some() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let gone = path.clone();
            let result = smol::unblock(move || trash(Path::new(&gone))).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.folder_gone(&path, cx),
                    // o diálogo pode já ter fechado
                    Err(e) if this.home.form.is_none() => this.toasts.error(e),
                    Err(e) => this.home.folders.note = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn folder_gone(&mut self, path: &str, cx: &mut Context<Self>) {
        let gone = Path::new(path);
        self.files_gone(gone, cx);
        let Some(form) = &mut self.home.form else { return };
        form.open.retain(|p| !Path::new(p).starts_with(gone));
        form.children.retain(|p, _| !Path::new(p).starts_with(gone));
        for list in form.children.values_mut() {
            list.retain(|(p, _)| p != path);
        }
        if form.naming.as_ref().is_some_and(|n| Path::new(&n.path).starts_with(gone)) {
            form.naming = None;
        }
        // a escolhida foi embora: fica a pasta de cima
        if Path::new(&form.current(cx)).starts_with(gone) {
            form.repick = gone.parent().map(|p| p.display().to_string());
        }
    }

    pub(crate) fn render_folder_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let acts = &self.home.folders;
        if acts.menu.is_some() {
            *acts.menu_last.borrow_mut() = acts.menu.clone();
        }
        let t = self.fx.show("folder-menu", acts.menu.is_some(), 130)?;
        let menu = acts.menu_last.borrow().clone()?;
        let d = ds(cx);
        let _shade = ds::faded(t);
        let why = locked(&menu.path, &home_dir(), &self.store.projects);
        let item = |label: &'static str, glyph: &str, danger: bool| {
            let glyph = icon(glyph, 16., if danger { d.danger_text } else { d.icon_default });
            if why.is_none() {
                return crate::menu_item_tone(label, danger, &d).child(glyph).child(label);
            }
            // apagado: o desenho do item, sem hover nem clique
            let row = div().id(label).h_flex().items_center().gap(px(8.)).h(px(32.)).px(px(8.)).text_size(px(14.));
            row.text_color(d.icon_active).opacity(0.4).child(glyph).child(label)
        };
        let (p1, p2) = (menu.path.clone(), menu.path.clone());
        let free = why.is_none();
        let list = div()
            .w(px(168.))
            .p(px(6.))
            .rounded(px(14.))
            .bg(d.surface_raised)
            .shadow(d.shadow_menu())
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                let acts = &mut this.home.folders;
                acts.shut = acts.menu.take().map(|m| (m.path, Instant::now()));
                cx.notify();
            }))
            .child(item("Rename", "edit", false).when(free, |s| {
                s.on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    // durante a saída do menu, o segundo clique não conta
                    if this.home.folders.menu.take().is_some() {
                        this.name_folder(p1.clone(), false, window, cx);
                    }
                }))
            }))
            .child(item("Delete", "trash", true).when(free, |s| {
                s.on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if this.home.folders.menu.take().is_some() {
                        this.home.folders.ask = Some(p2.clone());
                    }
                    cx.notify();
                }))
            }))
            .children(why.map(|why| {
                div().px(px(8.)).py(px(4.)).text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(why)
            }));
        let list = div().opacity(t).pt(px(4. * t)).child(list);
        Some(
            deferred(anchored().position(menu.at).snap_to_window_with_margin(px(8.)).child(list))
                .with_priority(2)
                .into_any_element(),
        )
    }

    pub(crate) fn render_folder_ask(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let acts = &self.home.folders;
        if acts.ask.is_some() {
            *acts.ask_last.borrow_mut() = acts.ask.clone();
        }
        let fade = self.fx.show("folder-ask", acts.ask.is_some(), 130);
        let lift = self.fx.show("folder-ask-card", acts.ask.is_some(), 200).unwrap_or(0.);
        let (fade, path) = (fade?, acts.ask_last.borrow().clone()?);
        let d = ds(cx);
        let _shade = ds::faded(fade);
        let lost = match self.files.unsaved_in(Path::new(&path)) {
            0 => String::new(),
            n => format!(" Open files with unsaved changes: {n}. Those changes will be lost."),
        };
        let message = format!("“{}” and everything inside it will go to the system trash.{lost}", name_of(Path::new(&path)));
        let cancel = |this: &mut Self, cx: &mut Context<Self>| {
            this.home.folders.ask = None;
            cx.notify();
        };
        let no = button("folder-ask-no", "Cancel", None, Variant::Secondary, &d).on_click(cx.listener(move |this, _, _, cx| cancel(this, cx)));
        let yes = button("folder-ask-yes", "Move to trash", None, Variant::Danger, &d)
            .on_click(cx.listener(|this, _, _, cx| this.trash_folder(cx)));
        let text = div().mt(px(-20.)).mb(px(24.)).text_size(px(14.)).line_height(px(20.)).text_color(d.text_on_muted).child(message);
        Some(crate::dialog(
            "Delete this folder?",
            div().v_flex().child(text).child(div().h_flex().justify_end().gap(px(8.)).child(no).child(yes)),
            cx.listener(move |this, _, _, cx| cancel(this, cx)),
            (fade, lift),
            &d,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{Project, locked};

    #[test]
    fn folders_in_use_are_locked() {
        let ws: Vec<Project> = vec![serde_json::from_value(serde_json::json!({ "path": "/home/a/dev/app", "name": "app", "workspace": "w" })).unwrap()];
        let locked = |p: &str| locked(p, "/home/a", &ws).is_some();
        // a pessoal, a do projeto e a que tem um dentro
        assert!(locked("/home/a") && locked("/home/a/dev/app") && locked("/home/a/dev"));
        assert!(!locked("/home/a/dev/app/src") && !locked("/home/a/dev/app2") && !locked("/home/a/music"));
    }
}
