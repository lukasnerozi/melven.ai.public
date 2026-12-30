use super::folders::Naming;
use super::*;
use gpui_kit::component::input::{InputEvent, InputState};
use std::collections::{HashMap, HashSet};
use std::cell::Cell;
use std::path::{Path, PathBuf};

/// Altura da árvore, menor em janelas baixas.
fn tree_height(screen: f32) -> f32 {
    // o resto do diálogo ocupa 340, e a margem em volta dele, 32
    (screen - 372.).clamp(140., 8. * ROW + 12.)
}

/// Altura de uma linha da árvore (`.ds-tree-row`).
const ROW: f32 = 32.;

/// Imagem escolhida no formulário; só vai para o disco ao salvar.
#[derive(Clone)]
enum Picture {
    /// a que o projeto já tinha (`None` = a arte sorteada)
    Keep(Option<String>),
    /// a arte sorteada, escolhida agora
    Art,
    /// cópia pequena de um arquivo do computador
    File(std::sync::Arc<Image>),
}

/// O que o diálogo cria ou edita.
#[derive(Clone, PartialEq)]
enum Kind {
    /// só o nome; com o `id`, edita um que já existe
    Workspace(Option<String>),
    /// uma pasta; `beside` traz o projeto novo para o lado do que está aberto
    Project { workspace: String, beside: bool },
    /// o nome e a imagem do projeto desta pasta
    Edit(String),
}

pub(super) struct Form {
    kind: Kind,
    picture: Picture,
    /// número da arte que aparece na janela
    art: u32,
    picture_error: Option<String>,
    /// o nome que veio da pasta; se a pessoa escreveu outro, ele fica
    auto: String,
    /// subpastas já lidas de cada pasta: (caminho, nome)
    pub children: HashMap<String, Vec<(String, String)>>,
    /// pastas abertas na árvore
    pub open: HashSet<String>,
    /// a linha que é um campo: pasta nova ou outro nome
    pub naming: Option<Naming>,
    /// pasta a escolher no próximo desenho, no lugar de uma apagada
    pub repick: Option<String>,
    tree_focus: FocusHandle,
    tree_scroll: Scroll,
    pub path: Entity<InputState>,
    name: Entity<InputState>,
    _subs: Vec<Subscription>,
}

/// Rolagem da árvore e a altura visível dela, medida no último desenho.
#[derive(Default)]
struct Scroll {
    glide: ds::Glide,
    view: Cell<f32>,
}

impl Scroll {
    /// Anda um quadro. `end` é a altura final das linhas e `now` a atual (elas podem
    /// estar abrindo). Devolve a posição e se ainda falta chegar.
    fn step(&self, end: f32, now: f32) -> (f32, bool) {
        let limit = |h: f32| (h - self.view.get()).max(0.);
        let to = &self.glide.to;
        to.set(to.get().clamp(0., limit(end)));
        let moving = self.glide.step(to.get().min(limit(now)));
        (self.glide.at.get(), moving)
    }
}

/// Uma linha da árvore; `name` vazio é o aviso "Empty folder" ou, com `new`, a pasta sendo criada.
struct Row {
    path: String,
    name: Option<String>,
    new: bool,
    level: usize,
    open: bool,
    /// todas as pastas acima estão abertas
    shown: bool,
}

pub(super) fn home_dir() -> String {
    std::env::home_dir().unwrap_or_else(|| "/".into()).display().to_string()
}

/// Caminho digitado, com o `~` expandido e sem a barra do fim.
fn typed_path(raw: &str) -> String {
    let raw = raw.trim();
    let full = match Path::new(raw).strip_prefix("~") {
        Ok(rest) => Path::new(&home_dir()).join(rest).display().to_string(),
        _ => raw.to_string(),
    };
    match full.trim_end_matches('/') {
        "" => full,
        cut => cut.to_string(),
    }
}

/// Pastas entre a raiz da árvore e `path`, sem incluir `path`.
fn ancestors(root: &str, path: &str) -> Vec<String> {
    let mut list: Vec<String> = Path::new(path)
        .ancestors()
        .skip(1)
        .take_while(|p| p.starts_with(root))
        .map(|p| p.display().to_string())
        .collect();
    list.reverse();
    list
}

/// O último nome do caminho.
fn last_name(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

impl Form {
    pub fn current(&self, cx: &App) -> String {
        typed_path(&self.path.read(cx).value())
    }

    /// Todas as linhas já lidas, na ordem da tela, inclusive as escondidas.
    fn rows(&self) -> Vec<Row> {
        fn walk(form: &Form, path: &str, name: &str, level: usize, shown: bool, out: &mut Vec<Row>) {
            let open = form.open.contains(path);
            out.push(Row { path: path.into(), name: Some(name.into()), new: false, level, open, shown });
            let new = form.naming.as_ref().is_some_and(|n| n.new && n.path == path);
            if new {
                out.push(Row { path: path.into(), name: None, new, level: level + 1, open: false, shown: shown && open });
            }
            let Some(children) = form.children.get(path) else { return };
            if children.is_empty() && !new {
                out.push(Row { path: path.into(), name: None, new: false, level: level + 1, open: false, shown: shown && open });
            }
            for (path, name) in children {
                walk(form, path, name, level + 1, shown && open, out);
            }
        }
        let mut out = vec![];
        walk(self, &home_dir(), "~/", 0, true, &mut out);
        out
    }

    /// Rola o mínimo para a pasta escolhida aparecer.
    fn scroll_to_current(&self, cx: &App) {
        let current = self.current(cx);
        let Some(i) = self.rows().iter().filter(|r| r.shown).position(|r| r.name.is_some() && r.path == current) else {
            return;
        };
        self.scroll_to(i);
    }

    /// A pasta já foi lida e está na árvore.
    pub fn has(&self, path: &str) -> bool {
        self.rows().iter().any(|r| r.name.is_some() && r.path == path)
    }

    pub fn scroll_to_new(&self) {
        if let Some(i) = self.rows().iter().filter(|r| r.shown).position(|r| r.new) {
            self.scroll_to(i);
        }
    }

    fn scroll_to(&self, i: usize) {
        let (top, view, at) = (i as f32 * ROW, self.tree_scroll.view.get(), self.tree_scroll.glide.to.get());
        if view <= 0. {
            // ainda não foi desenhada: já nasce na posição certa, no meio da lista
            let to = (top - 3. * ROW).max(0.);
            self.tree_scroll.glide.jump(to);
        } else if top < at {
            self.tree_scroll.glide.to.set(top);
        } else if top + ROW > at + view {
            self.tree_scroll.glide.to.set(top + ROW - view);
        }
    }
}

pub fn short_path(path: &str) -> String {
    if let Some(home) = std::env::home_dir()
        && let Ok(rest) = Path::new(path).strip_prefix(home)
    {
        return Path::new("~").join(rest).display().to_string();
    }
    path.into()
}

pub(super) fn resolve_folder(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    let path = Path::new(if raw.is_empty() { "." } else { raw });
    let expanded = match (path.strip_prefix("~"), std::env::home_dir()) {
        (Ok(rest), Some(home)) => home.join(rest),
        _ => path.to_owned(),
    };
    let path = expanded.canonicalize().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("Folder not found: {}", expanded.display()),
        std::io::ErrorKind::PermissionDenied => format!("No access to the folder {}", expanded.display()),
        _ => format!("Couldn't open {}. {e}", expanded.display()),
    })?;
    if !path.is_dir() {
        return Err(format!("{} is not a folder.", path.display()));
    }
    path.into_os_string()
        .into_string()
        .map_err(|_| "O caminho precisa estar em UTF-8.".into())
}

pub(super) fn folders(path: &Path) -> std::io::Result<Vec<(String, String)>> {
    let mut children = vec![];
    for entry in std::fs::read_dir(path)?.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !name.starts_with('.') && entry.path().is_dir() {
            children.push((entry.path().display().to_string(), name));
        }
    }
    children.sort_by_cached_key(|(_, name)| name.to_lowercase());
    Ok(children)
}

impl MelvenApp {
    /// Lê as subpastas em segundo plano. Com `animate`, as linhas novas entram crescendo;
    /// com `reveal`, rola até a pasta escolhida (abrir pela setinha não mexe na visão).
    fn load_folders(&self, paths: Vec<String>, animate: bool, reveal: bool, cx: &mut Context<Self>) {
        let Some(form) = &self.home.form else { return };
        if paths.is_empty() {
            return;
        }
        let id = form.path.entity_id();
        cx.spawn(async move |this, cx| {
            let read = smol::unblock(move || {
                paths
                    .into_iter()
                    .map(|p| {
                        let list = folders(Path::new(&p));
                        (p, list)
                    })
                    .collect::<Vec<_>>()
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                let Some(form) = this.home.form.as_mut().filter(|f| f.path.entity_id() == id) else {
                    return;
                };
                for (path, list) in read {
                    let list = match list {
                        Ok(list) => list,
                        Err(e) => {
                            form.open.remove(&path);
                            this.toasts.slip(format!("Couldn't list {path}. {e}"));
                            continue;
                        }
                    };
                    let old = form.children.get(&path);
                    if animate {
                        // Linha nova começa fechada; no próximo quadro ela abre.
                        let start = |key: &str| {
                            this.fx.slide(&format!("tree-row-{key}"), false);
                            this.fx.show(&format!("tree-fade-{key}"), false, 130);
                        };
                        if list.is_empty() && old.is_none_or(|o| !o.is_empty()) {
                            start(&format!("{path}/"));
                        }
                        for (p, _) in &list {
                            if old.is_none_or(|o| !o.iter().any(|(q, _)| q == p)) {
                                start(p);
                            }
                        }
                    }
                    form.children.insert(path, list);
                }
                if reveal {
                    if !animate && let Some(form) = &this.home.form {
                        // diálogo abrindo: vai direto para o lugar, sem deslizar
                        form.tree_scroll.view.set(0.);
                    }
                    this.reveal_folder(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Rola até a pasta escolhida.
    fn reveal_folder(&self, cx: &mut Context<Self>) {
        if let Some(form) = &self.home.form {
            form.scroll_to_current(cx);
        }
        cx.notify();
    }

    /// Abre as pastas acima do caminho escrito no campo.
    fn open_to_current(&mut self, animate: bool, cx: &mut Context<Self>) {
        let Some(form) = &mut self.home.form else { return };
        let mut load = vec![];
        for dir in ancestors(&home_dir(), &form.current(cx)) {
            if !form.open.contains(&dir) && Path::new(&dir).is_dir() {
                form.open.insert(dir.clone());
                load.push(dir);
            }
        }
        self.load_folders(load, animate, true, cx);
        self.reveal_folder(cx);
        cx.notify();
    }

    /// Abre a pasta e as de cima, sem escolher outra.
    pub(super) fn open_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        for dir in ancestors(&home_dir(), path).iter().map(String::as_str).chain([path]) {
            self.toggle_folder(dir, true, cx);
        }
    }

    fn toggle_folder(&mut self, path: &str, open: bool, cx: &mut Context<Self>) {
        let Some(form) = &mut self.home.form else { return };
        if open {
            if form.open.insert(path.into()) {
                self.load_folders(vec![path.into()], true, false, cx);
            }
        } else {
            form.open.remove(path);
        }
        cx.notify();
    }

    pub(super) fn pick_folder(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &mut self.home.form else { return };
        // foi para outra pasta: desiste do nome que estava escrevendo
        form.naming = None;
        self.home.folders.note = None;
        let value = if path == home_dir() { "~/".to_string() } else { short_path(path) };
        form.path.update(cx, |s, cx| s.set_value(value, window, cx));
        self.name_from_folder(window, cx);
        self.toasts.retry();
        self.reveal_folder(cx);
        cx.notify();
    }

    /// Setas na árvore, como no protótipo; Enter confirma o diálogo.
    fn tree_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // as teclas do nome de uma pasta são do campo
        let Some(form) = self.home.form.as_ref().filter(|f| f.tree_focus.is_focused(window)) else { return };
        let current = form.current(cx);
        let rows: Vec<Row> = form.rows().into_iter().filter(|r| r.shown && r.name.is_some()).collect();
        let at = rows.iter().position(|r| r.path == current);
        match event.keystroke.key.as_str() {
            "down" => self.pick_folder(&rows[at.map_or(0, |i| (i + 1).min(rows.len() - 1))].path, window, cx),
            "up" => self.pick_folder(&rows[at.map_or(0, |i| i.saturating_sub(1))].path, window, cx),
            "right" => {
                if let Some(i) = at {
                    if !rows[i].open {
                        self.toggle_folder(&current, true, cx);
                    } else if let Some(next) = rows.get(i + 1).filter(|n| n.level > rows[i].level) {
                        self.pick_folder(&next.path, window, cx);
                    }
                }
            }
            "left" => {
                if let Some(i) = at {
                    if rows[i].open {
                        self.toggle_folder(&current, false, cx);
                    } else if let Some(up) = rows[..i].iter().rev().find(|r| r.level < rows[i].level) {
                        self.pick_folder(&up.path, window, cx);
                    }
                }
            }
            "enter" => self.submit_form(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    pub fn new_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_form(Kind::Workspace(None), window, cx);
    }

    /// Abre o diálogo já preenchido, por cima da tela atual.
    pub fn edit_workspace(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_form(Kind::Workspace(Some(id.into())), window, cx);
    }

    /// O nome e a imagem de um projeto.
    pub fn edit_project(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_form(Kind::Edit(path.into()), window, cx);
    }

    /// Projeto novo no workspace aberto.
    pub fn new_project(&mut self, beside: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.clone() else { return };
        self.open_form(Kind::Project { workspace, beside }, window, cx);
    }

    fn open_form(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        self.toasts.retry();
        self.home.confirm = None;
        let editing = match &kind {
            Kind::Edit(path) => self.store.project(path).cloned(),
            _ => None,
        };
        let title = match &kind {
            Kind::Workspace(Some(id)) => self.store.workspace(id).map(|w| w.name.clone()),
            _ => editing.as_ref().map(|p| p.name.clone()),
        }
        .unwrap_or_default();
        let art = match &kind {
            Kind::Project { workspace, .. } => self.store.fresh_art(workspace),
            _ => editing.as_ref().map_or(0, |p| p.art()),
        };
        let project = matches!(kind, Kind::Project { .. });
        let start = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")).display().to_string();
        let path = cx.new(|cx| InputState::new(window, cx).default_value(short_path(&start)).placeholder("~/"));
        let auto = if project { last_name(&start) } else { String::new() };
        let title = if project { auto.clone() } else { title };
        let hint = match kind {
            Kind::Project { .. } => "Use folder name",
            Kind::Edit(_) => "Project",
            Kind::Workspace(_) => "Clients, studies, side projects",
        };
        let name = cx.new(|cx| InputState::new(window, cx).default_value(title).placeholder(hint));
        let subs = vec![
            cx.subscribe_in(&path, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.toasts.retry();
                    this.name_from_folder(window, cx);
                    this.open_to_current(true, cx);
                } else if matches!(event, InputEvent::PressEnter { .. })
                {
                    this.submit_form(window, cx);
                }
            }),
            cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit_form(window, cx);
                }
            }),
        ];
        // já selecionado: quem quer outro nome só escreve
        name.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        self.fx.forget("tree-");
        self.fx.forget("form-");
        self.home.form_last = None;
        self.home.folders.clear();
        let root = home_dir();
        self.home.form = Some(Form {
            kind,
            picture: Picture::Keep(editing.as_ref().and_then(|p| p.image.clone())),
            art,
            picture_error: None,
            auto,
            children: HashMap::new(),
            open: HashSet::from([root.clone()]),
            naming: None,
            repick: None,
            tree_focus: cx.focus_handle().tab_stop(true),
            tree_scroll: Scroll::default(),
            path,
            name,
            _subs: subs,
        });
        if project {
            // o diálogo já abre com a árvore no lugar, sem animar
            self.load_folders(vec![root], false, true, cx);
            self.open_to_current(false, cx);
        }
        cx.notify();
    }

    /// O nome acompanha a pasta, enquanto a pessoa não escreve outro.
    fn name_from_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.home.form.as_mut().filter(|f| matches!(f.kind, Kind::Project { .. })) else { return };
        let next = last_name(&form.current(cx));
        if form.name.read(cx).value() == form.auto {
            form.name.update(cx, |s, cx| s.set_value(next.clone(), window, cx));
            form.auto = next;
        }
    }

    /// Fecha o diálogo guardando o formulário para a animação de saída.
    pub fn close_form(&mut self) {
        self.home.folders.clear();
        if let Some(f) = self.home.form.take() {
            self.home.form_last = Some(f);
        }
    }

    fn set_picture(&mut self, picture: Picture, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.home.form {
            form.picture = picture;
            form.picture_error = None;
        }
        cx.notify();
    }

    /// Abre o seletor de arquivos do sistema e prepara a cópia pequena.
    fn choose_picture(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.home.form.as_ref().map(|f| f.path.entity_id()) else { return };
        let ask = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose image".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = match ask.await {
                Ok(Ok(Some(paths))) => {
                    let Some(path) = paths.into_iter().next() else { return };
                    smol::unblock(move || crate::picture::thumbnail(&path)).await
                }
                // fechou o seletor sem escolher
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(e)) => Err(format!("Couldn't open the file picker. {e}")),
            };
            let _ = this.update(cx, |this, cx| {
                // o diálogo pode ter sido fechado, ou ser outro
                let Some(form) = this.home.form.as_mut().filter(|f| f.path.entity_id() == id) else {
                    return;
                };
                match result {
                    Ok(png) => {
                        let picture = Image::from_bytes(ImageFormat::Png, png);
                        this.set_picture(Picture::File(std::sync::Arc::new(picture)), cx);
                    }
                    Err(e) => form.picture_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn submit_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // um nome ainda no campo vale como se tivesse dado Enter
        if !self.finish_folder(window, cx) {
            return;
        }
        let Some(form) = &self.home.form else { return };
        let name = form.name.read(cx).value().trim().chars().take(80).collect::<String>();
        let result = match form.kind.clone() {
            Kind::Workspace(id) => self.save_workspace(id, &name, window, cx),
            Kind::Project { workspace, beside } => self.save_project(&workspace, beside, &name, window, cx),
            Kind::Edit(path) => self.save_edit(&path, &name, window, cx),
        };
        if let Err(e) = result {
            self.toasts.slip(e);
        }
        cx.notify();
    }

    fn save_workspace(&mut self, id: Option<String>, name: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let fail = |e: std::io::Error| format!("Couldn't save the workspace. {e}");
        let new = id.is_none();
        let id = match id {
            Some(id) => {
                self.store.rename_workspace(&id, name).map_err(fail)?;
                id
            }
            None => self.store.add_workspace(if name.is_empty() { "Workspace" } else { name }).map_err(fail)?,
        };
        if new {
            self.open_workspace(&id, window, cx);
        } else {
            // editar só salva: continua onde estava
            self.close_form();
            self.focus.focus(window, cx);
        }
        let name = self.store.workspace(&id).map_or("", |w| &w.name);
        let done = if new { "created" } else { "saved" };
        self.toast(crate::toast::Kind::Success, format!("“{}” {done}", ds::cut(name, 40)), None, cx);
        Ok(())
    }

    /// A arte e a foto escolhidas no formulário.
    fn save_picture(&mut self, path: &str) -> std::io::Result<()> {
        let Some(form) = &self.home.form else { return Ok(()) };
        let (picture, art) = (form.picture.clone(), form.art);
        self.store.set_art(path, art)?;
        match picture {
            Picture::File(image) => self.store.set_image(path, Some(&image.bytes)),
            Picture::Art => self.store.set_image(path, None),
            Picture::Keep(_) => Ok(()),
        }
    }

    fn save_edit(&mut self, path: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let fail = |e: std::io::Error| format!("Couldn't save the project. {e}");
        self.store.rename_project(path, name).map_err(fail)?;
        self.save_picture(path).map_err(fail)?;
        // continua onde estava
        self.close_form();
        self.focus.focus(window, cx);
        let name = self.store.project(path).map_or(String::new(), |p| ds::cut(&p.name, 40));
        self.toast(crate::toast::Kind::Success, format!("“{name}” saved"), None, cx);
        Ok(())
    }

    fn save_project(&mut self, workspace: &str, beside: bool, name: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let Some(form) = &self.home.form else { return Ok(()) };
        let path = resolve_folder(&form.path.read(cx).value())?;
        // uma pasta é de um projeto só: as conversas dela ficam num lugar
        if let Some(p) = self.store.project(&path) {
            let place = self.store.workspace(&p.workspace).map_or(String::new(), |w| ds::cut(&w.name, 40));
            return Err(format!("This folder is already the project “{}”, in {place}", ds::cut(&p.name, 40)));
        }
        let art = form.art;
        self.store.add_project(workspace, &path, name, art).map_err(|e| format!("Couldn't save the project. {e}"))?;
        // o projeto já existe: sem a foto, ele abre com a arte
        let photo = self.save_picture(&path);
        if beside && self.side.project.is_some() {
            self.close_form();
            self.add_beside(&path, cx);
            self.new_chat(&path, window, cx);
        } else {
            self.open_project(&path, window, cx);
        }
        let name = self.store.project(&path).map_or(String::new(), |p| ds::cut(&p.name, 40));
        self.toast(crate::toast::Kind::Success, format!("“{name}” created"), None, cx);
        if let Err(e) = photo {
            self.toasts.error(format!("Couldn't save the image. {e}"));
        }
        Ok(())
    }

    /// `FolderTree`: as linhas crescem e somem em 260ms e a setinha gira 90 graus.
    fn render_tree(&self, form: &Form, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let d = ds(cx);
        let current = form.current(cx);
        let screen = f32::from(window.viewport_size().height);
        let height = tree_height(screen);
        form.tree_scroll.view.set(height - 12.);
        let rows = form.rows();
        let end = rows.iter().filter(|r| r.shown).count() as f32 * ROW;
        let from = form.tree_scroll.glide.at.get() - height;
        let to = form.tree_scroll.glide.at.get() + 2. * height;
        let mut y = 0.;
        let mut list = div().relative().w_full();
        for (i, row) in rows.into_iter().enumerate() {
            // o aviso de pasta vazia usa a chave da pasta com "/" no fim
            let key = match (&row.name, row.new) {
                (Some(_), _) => row.path.clone(),
                (None, true) => "//new".into(),
                (None, false) => format!("{}/", row.path),
            };
            let size = self.fx.slide(&format!("tree-row-{key}"), row.shown);
            // ao abrir, a opacidade acompanha a altura; ao fechar, some antes (--fade)
            let fade = self.fx.show(&format!("tree-fade-{key}"), row.shown, 130).unwrap_or(0.);
            let turn = self.fx.slide(&format!("tree-caret-{key}"), row.open).unwrap_or(0.);
            let Some(size) = size else { continue };
            let (top, h) = (y, ROW * size);
            y += h;
            if top + h < from || top > to {
                continue;
            }
            let line = div()
                .id(("tree-row", i))
                .absolute()
                .left_0()
                .right_0()
                .top(px(top))
                .h(px(h))
                .flex()
                .items_center()
                .overflow_hidden()
                .rounded(px(8.))
                .opacity(if row.shown { size } else { size.min(fade) })
                .text_size(px(14.))
                .line_height(px(20.));
            let indent = 16. * row.level as f32;
            // a linha com o campo do nome não é clicável
            let field = form.naming.as_ref().filter(|n| n.path == row.path && n.new == row.new && (n.new || row.name.is_some()));
            if let Some(n) = field {
                let line = line.pl(px(indent + 28.)).pr(px(8.)).gap(px(8.)).child(icon("folder", 16., d.icon_default));
                list = list.child(line.child(Self::naming_field(&n.input, cx)));
                continue;
            }
            let Some(name) = row.name else {
                list = list.child(line.pl(px(indent + 18.)).text_color(d.text_secondary).child("Empty folder"));
                continue;
            };
            let selected = row.path == current;
            let hover = d.hover;
            let (p1, p2, open) = (row.path.clone(), row.path, row.open);
            let (p3, p4) = (p1.clone(), p1.clone());
            let menu = self.home.folders.menu_on(&p1);
            let group = SharedString::from(format!("tree-line-{i}"));
            let more = div()
                .when(!menu, |s| s.invisible().group_hover(group.clone(), |s| s.visible()))
                .child(icon_button(("tree-more", i), "dots", true, &d).on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_folder_menu(&p4, ev.position(), cx);
                })));
            list = list.child(
                line.pl(px(indent))
                    .text_color(d.icon_active)
                    .group(group)
                    .when(selected || menu, |s| s.bg(hover))
                    .hover(move |s| s.bg(hover))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_folder_menu(&p3, ev.position, cx);
                        }),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        // clicar na pasta já escolhida abre ou fecha
                        this.toggle_folder(&p2, !selected || !open, cx);
                        this.pick_folder(&p2, window, cx);
                    }))
                    .child(
                        div()
                            .id(("tree-caret", i))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .w(px(28.))
                            .h(px(ROW))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_folder(&p1, !open, cx)
                            }))
                            .child(
                                icon("caret", 12., d.icon_default)
                                    .with_transformation(Transformation::rotate(radians(
                                        std::f32::consts::FRAC_PI_2 * turn,
                                    ))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(8.))
                            .h(px(ROW))
                            .pr(px(8.))
                            .child(if selected {
                                icon("folderopen", 16., d.icon_active)
                            } else {
                                icon("folder", 16., d.icon_default)
                            })
                            .child(div().flex_1().min_w_0().truncate().child(name))
                            .when(selected && !menu, |s| s.child(icon("check", 16., d.icon_active)))
                            .child(more),
                    ),
            );
        }
        let ring = ds::field_ring(&d);
        let (at, moving) = form.tree_scroll.step(end, y);
        if moving {
            self.fx.keep_going();
        }
        div()
            .id("folder-tree")
            .relative()
            .flex_none()
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let Some(form) = &this.home.form else { return };
                let scroll = &form.tree_scroll;
                let end = form.rows().iter().filter(|r| r.shown).count() as f32 * ROW;
                let delta = f32::from(event.delta.pixel_delta(px(ds::WHEEL_LINE)).y);
                let to = (scroll.glide.to.get() - delta).clamp(0., (end - scroll.view.get()).max(0.));
                if to == scroll.glide.to.get() {
                    return;
                }
                scroll.glide.to.set(to);
                if event.delta.precise() {
                    // touchpad: já vem contínuo, acompanha o dedo
                    scroll.glide.jump(to);
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .track_focus(&form.tree_focus)
            .on_key_down(cx.listener(Self::tree_key))
            .h(px(height))
            .p(px(6.))
            .rounded(px(14.))
            .bg(d.surface)
            .shadow(d.shadow_surface())
            .focus_visible(move |s| s.shadow(ring.clone()))
            .overflow_hidden()
            .child(list.h(px(y)).top(px(-at)))
            .children(self.home.folders.note.clone().map(|note| {
                div()
                    .absolute()
                    .left(px(6.))
                    .right(px(6.))
                    .bottom(px(6.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .bg(d.surface_raised)
                    .shadow(d.shadow_menu())
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(d.danger_text)
                    .child(note)
            }))
    }

    /// Um texto que se escreve no lugar dele, sem a caixa do campo.
    pub(crate) fn bare_input(input: &Entity<InputState>, size: f32, line: f32, color: Hsla) -> impl IntoElement {
        gpui_kit::component::input::Input::new(input).appearance(false).w_full().h(px(line)).p_0().text_size(px(size)).line_height(px(line)).text_color(color)
    }

    /// O alto do diálogo de projeto, igual ao do cartão: a imagem, o nome e a pasta, que se mudam ali mesmo.
    fn render_top(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let d = ds(cx);
        let picture = match &form.picture {
            Picture::Keep(file) => crate::picture::saved(file.as_deref(), form.art, 64.),
            Picture::Art => crate::picture::saved(None, form.art, 64.),
            Picture::File(image) => crate::picture::round(img(image.clone()), 64.),
        };
        let hover = d.hover;
        let photo = div()
            .id("choose-image")
            .flex()
            .items_center()
            .justify_center()
            .size(px(26.))
            .rounded(px(9.))
            .bg(d.surface)
            .shadow(d.shadow_surface())
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(|this, _, _, cx| {
                this.tip_over = None;
                this.choose_picture(cx)
            }))
            .child(icon("image", 14., d.icon_active));
        let path = match &form.kind {
            Kind::Edit(path) => div().truncate().text_size(px(13.)).line_height(px(20.)).text_color(d.text_secondary).child(short_path(path)).into_any_element(),
            _ => Self::bare_input(&form.path, 13., 20., d.text_secondary).into_any_element(),
        };
        ds::dotted(&d)
            .rounded_t(px(16.))
            .h_flex()
            .items_center()
            .gap(px(16.))
            .h(px(120.))
            .pl(px(24.))
            .pr(px(56.))
            .child(div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(d.divider))
            .child(
                div().relative().flex_none().child(picture.rounded(px(16.))).child(
                    div().absolute().right(px(-6.)).bottom(px(-6.)).child(self.tip(photo, "choose-image", "Use a photo", ds::Side::Bottom, cx)),
                ),
            )
            .child(
                div()
                    .relative()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(div().font_weight(FontWeight::MEDIUM).child(Self::bare_input(&form.name, 20., 28., d.text_primary)))
                    .child(path),
            )
            .child(div().absolute().right(px(16.)).top(px(16.)).child(self.form_close(cx)))
    }

    fn form_close(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let d = ds(cx);
        icon_button("dialog-close", "close", false, &d).on_click(cx.listener(|this, _, window, cx| this.cancel_home_action(window, cx)))
    }

    /// As cores do degradê; clicar na que já está escolhida sorteia outro desenho dela.
    fn render_colors(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let d = ds(cx);
        let own = matches!(&form.picture, Picture::Keep(Some(_)) | Picture::File(_));
        let art = form.art;
        div().h_flex().flex_none().justify_between().mx(px(-3.)).children((0..cover::COLORS).map(|color| {
            let on = !own && art % cover::COLORS == color;
            let ring = if on { d.text_primary } else { gpui_kit::transparent_black() };
            let hover = if on { ring } else { d.neutral_300 };
            div()
                .id(("form-color", color as usize))
                .flex_none()
                .p(px(2.))
                .rounded_full()
                .border_2()
                .border_color(ring)
                .hover(move |s| s.border_color(hover))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(form) = &mut this.home.form {
                        form.art = if on { cover::again(art) } else { cover::tinted(art, color) };
                    }
                    this.set_picture(Picture::Art, cx);
                }))
                // sempre o mesmo desenho: aqui só a cor importa
                .child(crate::picture::saved(None, color, 24.))
        }))
    }

    fn form_buttons(&self, yes: &'static str, cx: &mut Context<Self>) -> Div {
        let d = ds(cx);
        div()
            .h_flex()
            .flex_none()
            .justify_end()
            .gap(px(8.))
            .child(
                button("cancel-form", "Cancel", None, Variant::Secondary, &d)
                    .on_click(cx.listener(|this, _, window, cx| this.cancel_home_action(window, cx))),
            )
            .child(button("save-form", yes, None, Variant::Primary, &d).on_click(cx.listener(|this, _, window, cx| this.submit_form(window, cx))))
    }

    pub(super) fn render_form(&self, form: &Form, motion: (f32, f32), window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let d = ds(cx);
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.cancel_home_action(window, cx));
        if let Kind::Workspace(id) = &form.kind {
            let (title, yes) = if id.is_none() { ("New workspace", "Create") } else { ("Edit workspace", "Save") };
            let art = ds::dotted(&d)
                .rounded_l(px(16.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(px(230.))
                .child(div().absolute().right_0().top_0().bottom_0().w(px(1.)).bg(d.divider))
                .child(crate::empty::drawing(crate::empty::Art::Workspaces, 176., &d));
            let side = div()
                .v_flex()
                .flex_1()
                .min_w_0()
                .p(px(24.))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .h(px(24.))
                        .child(div().text_size(px(16.)).font_weight(FontWeight::MEDIUM).text_color(d.text_strong).child(title))
                        .child(div().mr(px(-8.)).child(self.form_close(cx))),
                )
                .child(
                    div()
                        .mt(px(6.))
                        .mb(px(18.))
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .text_color(d.text_secondary)
                        .child("Keep projects that belong together in one place."),
                )
                .child(crate::ds::field("Name", &form.name, window, cx))
                .child(self.form_buttons(yes, cx).mt(px(28.)));
            return crate::dialog_bare(560., div().flex().flex_none().child(art).child(side), close, motion, &d);
        }
        let new = matches!(form.kind, Kind::Project { .. });
        let body = div()
            .v_flex()
            .px(px(24.))
            .pt(px(20.))
            .pb(px(20.))
            .child(self.render_colors(form, cx))
            .children(form.picture_error.clone().map(|e| {
                div().mt(px(10.)).text_size(px(12.)).line_height(px(16.)).text_color(d.danger_text).child(e)
            }))
            .when(new, |s| {
                s.child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .h(px(24.))
                        .mt(px(16.))
                        .mb(px(6.))
                        .child(div().text_size(px(14.)).line_height(px(20.)).text_color(d.icon_active).child("Folder"))
                        .child(
                            button("new-folder", "New folder", Some("folderplus"), Variant::Quiet, &d)
                                .mr(px(-8.))
                                .on_click(cx.listener(|this, _, window, cx| this.start_folder(window, cx))),
                        ),
                )
                .child(self.render_tree(form, window, cx))
            })
            .when(!new, |s| {
                s.child(crate::sidebar::menu::note("Only the name in Melven changes. The folder keeps its name.", &d).mt(px(16.)))
            })
            .child(self.form_buttons(if new { "Create project" } else { "Save" }, cx).mt(px(20.)));
        crate::dialog_bare(500., div().v_flex().flex_none().child(self.render_top(form, cx)).child(body), close, motion, &d)
    }
}

#[cfg(test)]
mod tests {
    use super::{ancestors, folders, resolve_folder};
    use std::fs;

    #[test]
    fn tree_only_lists_visible_folders_at_this_level() {
        let tmp = tempfile::tempdir().unwrap();
        for name in ["z", "Alpha/child", ".hidden"] {
            fs::create_dir_all(tmp.path().join(name)).unwrap();
        }
        let file = tmp.path().join("arquivo");
        fs::write(&file, "").unwrap();
        let dirs = folders(tmp.path()).unwrap();
        assert_eq!(
            dirs.iter().map(|(_, name)| name.as_str()).collect::<Vec<_>>(),
            ["Alpha", "z"]
        );
        assert!(resolve_folder(file.to_str().unwrap()).is_err());
        assert!(resolve_folder(tmp.path().join("missing").to_str().unwrap()).is_err());
    }

    #[test]
    fn ancestors_stop_at_the_tree_root() {
        assert_eq!(ancestors("/home/a", "/home/a/x/y"), ["/home/a", "/home/a/x"]);
        assert!(ancestors("/home/a", "/home/a").is_empty());
        assert!(ancestors("/home/a", "/opt/x").is_empty());
    }

    #[test]
    fn wheel_glides_to_its_target_and_stays_in_the_list() {
        let scroll = super::Scroll::default();
        scroll.view.set(268.);
        scroll.glide.to.set(48.);
        let (first, moving) = scroll.step(640., 640.);
        assert!(moving && first > 0. && first < 48.);
        let mut last = first;
        for _ in 0..200 {
            std::thread::sleep(std::time::Duration::from_millis(4));
            let (at, moving) = scroll.step(640., 640.);
            assert!(at >= last && at <= 48.);
            last = at;
            if !moving {
                break;
            }
        }
        assert_eq!(last, 48.);
        scroll.glide.to.set(9999.);
        scroll.step(640., 640.);
        assert_eq!(scroll.glide.to.get(), 640. - 268.);
    }
}
