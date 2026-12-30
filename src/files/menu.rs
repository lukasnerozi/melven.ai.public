//! Botão direito na árvore de arquivos: abrir, renomear, copiar, colar, excluir (para a lixeira).
use super::{Ask, Entry, Files, Mode, View, list};
use crate::MelvenApp;
use crate::ds::{ds, faded, icon, icon_button};
use crate::preview;
use gpui_kit::component::StyledExt;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const WIDTH: f32 = 208.;

/// O menu aberto e onde: numa linha, ou no espaço vazio (a pasta do workspace).
#[derive(Clone)]
pub(super) struct Menu {
    pub path: PathBuf,
    dir: bool,
    root: bool,
    /// o ⋯ do arquivo aberto, e não a árvore
    file: bool,
    at: Point<Pixels>,
}

/// O nome da linha de um arquivo que ainda não existe. Nenhum arquivo do disco pode ter este nome.
const UNBORN: &str = "\0";
/// O tempo de a pasta terminar de abrir (o `slide` dela).
const OPENING: Duration = Duration::from_millis(300);

/// A linha que virou campo de texto.
pub(super) struct Naming {
    pub path: PathBuf,
    /// arquivo novo, e não a troca de um nome: embaixo de qual arquivo a linha fica, ou no alto da pasta
    pub making: Option<Option<PathBuf>>,
    pub input: Entity<InputState>,
    _typing: Subscription,
}

/// O estado do menu e do que ele faz.
#[derive(Default)]
pub(super) struct Acts {
    pub menu: Option<Menu>,
    last: std::cell::RefCell<Option<Menu>>,
    pub naming: Option<Naming>,
    copied: Option<PathBuf>,
    copying: bool,
    /// o que não deu certo, embaixo da árvore
    note: Option<String>,
}

pub(crate) fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

fn why(e: &std::io::Error) -> String {
    match e.kind() {
        ErrorKind::PermissionDenied => "you don’t have permission here".into(),
        ErrorKind::StorageFull => "the disk is full".into(),
        ErrorKind::NotFound => "it is no longer here".into(),
        _ => e.to_string(),
    }
}

/// O caminho deste nome na pasta, se ele serve e está livre.
fn spot(dir: &Path, name: &str) -> Result<PathBuf, String> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']) {
        return Err("This name can’t be used".into());
    }
    let to = dir.join(name);
    if exists(&to) {
        return Err(format!("“{name}” already exists in this folder"));
    }
    Ok(to)
}

pub(crate) fn new_folder(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let to = spot(dir, name)?;
    std::fs::create_dir(&to).map_err(|e| format!("Could not create the folder: {}", why(&e)))?;
    Ok(to)
}

pub(crate) fn new_file(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let to = spot(dir, name)?;
    // falha se alguém criou o mesmo nome neste instante
    std::fs::File::create_new(&to).map_err(|e| format!("Could not create the file: {}", why(&e)))?;
    Ok(to)
}

/// Troca o nome na mesma pasta, sem nunca passar por cima de outro arquivo.
pub(crate) fn rename(path: &Path, name: &str) -> Result<PathBuf, String> {
    let to = spot(path.parent().unwrap_or(path), name)?;
    std::fs::rename(path, &to).map_err(|e| format!("Could not rename: {}", why(&e)))?;
    Ok(to)
}

/// O primeiro nome livre na pasta: "a.txt", "a copy.txt", "a copy 2.txt"…
fn free(dir: &Path, name: &std::ffi::OsStr, folder: bool) -> PathBuf {
    let whole = Path::new(name);
    let (stem, ext) = match (folder, whole.file_stem(), whole.extension()) {
        (false, Some(stem), Some(ext)) => (stem, Some(ext)),
        _ => (name, None),
    };
    let mut to = dir.join(name);
    let mut n = 1;
    while exists(&to) {
        let mut next = OsString::from(stem);
        next.push(" copy");
        if n > 1 {
            next.push(format!(" {n}"));
        }
        if let Some(ext) = ext {
            next.push(".");
            next.push(ext);
        }
        to = dir.join(next);
        n += 1;
    }
    to
}

/// Copia para um lugar que ainda não existe. Atalhos dentro de pastas continuam atalhos.
fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    let kind = from.symlink_metadata()?.file_type();
    if kind.is_symlink() {
        return std::os::unix::fs::symlink(std::fs::read_link(from)?, to);
    }
    if kind.is_dir() {
        std::fs::create_dir(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy_all(&e.path(), &to.join(e.file_name()))?;
        }
        // só no fim: uma pasta somente leitura não deixaria copiar para dentro
        return std::fs::set_permissions(to, from.metadata()?.permissions());
    }
    // canos e dispositivos travariam a leitura
    if !kind.is_file() {
        return Err(std::io::Error::other(format!("“{}” is not a regular file", name_of(from))));
    }
    // falha se alguém criou o mesmo nome neste instante
    std::fs::File::create_new(to)?;
    std::fs::copy(from, to).map(|_| ())
}

fn paste(from: &Path, dir: &Path) -> Result<PathBuf, String> {
    let fail = |e: std::io::Error| format!("Could not paste: {}", why(&e));
    let real = from.canonicalize().map_err(fail)?;
    let folder = real.is_dir();
    if folder && dir.canonicalize().map_err(fail)?.starts_with(&real) {
        return Err("A folder can’t be pasted inside itself".into());
    }
    let to = free(dir, from.file_name().unwrap_or_default(), folder);
    copy_all(&real, &to).map_err(|e| {
        // o que ficou pela metade foi criado agora, por esta cópia
        if e.kind() != ErrorKind::AlreadyExists {
            let _ = if folder { std::fs::remove_dir_all(&to) } else { std::fs::remove_file(&to) };
        }
        fail(e)
    })?;
    Ok(to)
}

/// Para a lixeira do sistema, de onde dá para restaurar.
pub(crate) fn trash(path: &Path) -> Result<(), String> {
    let out = Command::new("gio").args(["trash", "--"]).arg(path).stdin(Stdio::null()).output();
    match out {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stderr).trim().to_string();
            Err(format!("Could not move to the trash. {text}"))
        }
        Err(_) => Err("Could not move to the trash: “gio” was not found".into()),
    }
}

/// O novo caminho de algo que era `old` ou estava dentro dele.
pub(crate) fn moved(path: &Path, old: &Path, new: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(old).ok()?;
    Some(if rest.as_os_str().is_empty() { new.into() } else { new.join(rest) })
}

impl Files {
    /// O nome de `old` mudou: abas, pastas abertas e a árvore acompanham. Devolve as abas a reler.
    fn follow(&mut self, old: &Path, new: &Path) -> Vec<PathBuf> {
        let mut again = vec![];
        let shelves = self.shelves.values_mut().map(|s| (&mut s.shown, &mut s.tabs));
        for (shown, tabs) in std::iter::once((&mut self.shown, &mut self.tabs)).chain(shelves) {
            if let Some(p) = shown
                && let Some(to) = moved(p, old, new)
            {
                *p = to;
            }
            for o in tabs {
                let Some(to) = moved(&o.path, old, new) else { continue };
                let ext = |p: &Path| p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                if ext(&to) != ext(&o.path) {
                    o.markdown = ["md", "markdown"].contains(&ext(&to).as_str());
                    o.page = preview::is_page(&to);
                    if o.mode == Mode::Preview && !o.markdown && !o.page {
                        o.mode = Mode::Read;
                    }
                    // outra linguagem: monta de novo, a não ser que haja algo não salvo
                    if !o.dirty {
                        o.view = View::Loading;
                        o.typing = None;
                    }
                }
                o.web = None;
                o.changed = None;
                o.path = to.clone();
                again.push(to);
            }
        }
        self.expanded = self.expanded.drain().map(|p| moved(&p, old, new).unwrap_or(p)).collect();
        self.children = self.children.drain().map(|(p, l)| (moved(&p, old, new).unwrap_or(p), l)).collect();
        for l in self.children.values_mut() {
            for e in l {
                if let Some(to) = moved(&e.path, old, new) {
                    e.path = to;
                }
            }
        }
        if let Some(p) = self.acts.copied.as_mut()
            && let Some(to) = moved(p, old, new)
        {
            *p = to;
        }
        if let Some(dir) = new.parent().filter(|d| self.children.contains_key(*d)) {
            self.children.insert(dir.into(), list(dir, super::hidden()));
        }
        again
    }

    /// Quantas abas com algo não salvo estão neste arquivo ou pasta.
    pub(crate) fn unsaved_in(&self, path: &Path) -> usize {
        let all = self.tabs.iter().chain(self.shelves.values().flat_map(|s| &s.tabs));
        all.filter(|o| o.dirty && o.path.starts_with(path)).count()
    }
}

impl MelvenApp {
    pub(super) fn open_menu(&mut self, entry: Option<Entry>, root: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.files.acts.menu = Some(match entry {
            Some(e) => Menu { path: e.path, dir: e.dir, root, file: false, at },
            None => Menu { path: self.files.root.clone(), dir: true, root: true, file: false, at },
        });
        cx.notify();
    }

    /// O ⋯ do arquivo aberto.
    pub(super) fn open_file_menu(&mut self, path: PathBuf, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.files.acts.menu = Some(Menu { path, dir: false, root: false, file: true, at });
        cx.notify();
    }

    fn start_naming(&mut self, path: PathBuf, dir: bool, window: &mut Window, cx: &mut Context<Self>) {
        let name = name_of(&path);
        self.name_line(path, name, dir, None, window, cx);
    }

    /// "New file": uma linha vazia na pasta, à espera do nome. Num arquivo, a linha fica embaixo dele.
    fn start_making(&mut self, m: Menu, window: &mut Window, cx: &mut Context<Self>) {
        let (dir, after) = if m.dir { (m.path, None) } else { (m.path.parent().unwrap_or(&m.path).to_path_buf(), Some(m.path)) };
        let top = self.files.roots.len() < 2 && dir == self.files.root;
        let root = self.files.roots.iter().any(|(r, _)| *r == dir);
        if top || if root { !self.files.shut.contains(&dir) } else { self.files.expanded.contains(&dir) } {
            return self.make_line(&dir, after, window, cx);
        }
        self.toggle_dir(dir.clone(), cx);
        // o campo só entra com a pasta já aberta: escondido, ele perderia o cursor
        cx.spawn_in(window, async move |this, cx| {
            smol::Timer::after(OPENING).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.files.holds(&dir) && this.files.acts.naming.is_none() {
                    this.make_line(&dir, after, window, cx);
                }
            });
        })
        .detach();
    }

    fn make_line(&mut self, dir: &Path, after: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let path = dir.join(UNBORN);
        self.name_line(path.clone(), String::new(), false, Some(after), window, cx);
        // fora da vista, a linha não é desenhada
        let f = &self.files;
        let (from, room) = (-f32::from(f.tree_scroll.offset().y), f32::from(f.tree_scroll.bounds().size.height));
        if let Some(row) = f.rows(&self.fx).0.iter().find(|r| r.entry.path == path)
            && (row.y < from || row.y + super::ROW > from + room)
        {
            let to = if row.y < from { row.y } else { row.y + 1.5 * super::ROW - room };
            f.tree_glide.jump(to.max(0.));
            f.tree_scroll.set_offset(point(px(0.), px(-to.max(0.))));
        }
    }

    fn name_line(&mut self, path: PathBuf, name: String, dir: bool, making: Option<Option<PathBuf>>, window: &mut Window, cx: &mut Context<Self>) {
        // seleciona só o nome, para a extensão ficar
        let stem = match Path::new(&name).file_stem() {
            Some(s) if !dir => s.to_string_lossy().len(),
            _ => name.len(),
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        input.update(cx, |s, cx| {
            s.focus(window, cx);
            s.set_selected_range(0..stem, cx);
        });
        let _typing = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::PressEnter { .. } => this.finish_naming(window, cx),
            InputEvent::Change => {
                this.files.acts.note = None;
                cx.notify();
            }
            // clicar fora desiste; trocar de janela, não
            InputEvent::Blur if window.is_window_active() => {
                this.files.acts.naming = None;
                cx.notify();
            }
            _ => {}
        });
        self.files.acts.note = None;
        self.files.acts.naming = Some(Naming { path, making, input, _typing });
        cx.notify();
    }

    pub(super) fn stop_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.files.acts.naming = None;
        self.files.acts.note = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn finish_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = &self.files.acts.naming else { return };
        let (old, name) = (n.path.clone(), n.input.read(cx).value().trim().to_string());
        if n.making.is_some() {
            return self.finish_making(old.parent().unwrap_or(&old).to_path_buf(), &name, window, cx);
        }
        if name == name_of(&old) {
            return self.stop_naming(window, cx);
        }
        match rename(&old, &name) {
            Ok(new) => {
                self.stop_naming(window, cx);
                self.files_renamed(&old, &new, window, cx);
                if name.starts_with('.') && !super::hidden() {
                    self.files.acts.note = Some(format!("Renamed to “{name}”. To see it here, right-click the list and turn on “Show hidden files”."));
                }
            }
            // continua no campo, para corrigir
            Err(e) => self.files.acts.note = Some(e),
        }
        cx.notify();
    }

    /// Cria o arquivo e já o abre para escrever. Sem nome, desiste.
    fn finish_making(&mut self, dir: PathBuf, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if name.is_empty() {
            return self.stop_naming(window, cx);
        }
        match new_file(&dir, name) {
            Ok(path) => {
                self.stop_naming(window, cx);
                self.files.children.insert(dir.clone(), list(&dir, super::hidden()));
                self.files.watch = None;
                self.open_file(path.clone(), window, cx);
                if let Some(o) = self.files.get(&path) {
                    o.fresh = true;
                }
                if name.starts_with('.') && !super::hidden() {
                    self.files.acts.note = Some(format!("Created “{name}”. To see it here, right-click the list and turn on “Show hidden files”."));
                }
            }
            // continua no campo, para corrigir
            Err(e) => self.files.acts.note = Some(e),
        }
        cx.notify();
    }

    /// Algo mudou de nome no disco: as abas e a árvore acompanham.
    pub(crate) fn files_renamed(&mut self, old: &Path, new: &Path, window: &mut Window, cx: &mut Context<Self>) {
        for path in self.files.follow(old, new) {
            self.read_file(path, window, cx);
        }
        // uma leitura antiga das pastas traria o nome velho de volta
        self.files.watch = None;
    }

    /// Algo foi para a lixeira: fecha as abas e tira da árvore.
    pub(crate) fn files_gone(&mut self, path: &Path, cx: &mut Context<Self>) {
        let f = &mut self.files;
        for s in f.shelves.values_mut() {
            s.tabs.retain(|o| !o.path.starts_with(path));
            if s.shown.as_ref().is_some_and(|p| p.starts_with(path)) {
                s.shown = None;
            }
        }
        f.expanded.retain(|p| !p.starts_with(path));
        f.children.retain(|p, _| !p.starts_with(path));
        for l in f.children.values_mut() {
            l.retain(|e| e.path != path);
        }
        let open: Vec<_> = f.tabs.iter().map(|o| o.path.clone()).filter(|p| p.starts_with(path)).collect();
        for p in open {
            self.close_tab(&p, true, cx);
        }
        self.files.watch = None;
    }

    fn paste_into(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let Some(from) = self.files.acts.copied.clone().filter(|_| !self.files.acts.copying) else { return };
        self.files.acts.copying = true;
        self.files.acts.note = None;
        cx.spawn(async move |this, cx| {
            let to = dir.clone();
            let result = smol::unblock(move || paste(&from, &to)).await;
            let _ = this.update(cx, |this, cx| {
                this.files.acts.copying = false;
                match result {
                    Ok(_) => {
                        // a pasta abre, para o que foi colado aparecer
                        if dir != this.files.root && !this.files.roots.iter().any(|(r, _)| *r == dir) && this.files.holds(&dir) {
                            this.open_dir(dir, cx);
                        }
                        this.files.watch = None;
                    }
                    Err(e) => this.files.acts.note = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Confirmado: lixeira, e só depois as abas fecham (se falhar, nada se perde).
    pub(super) fn trash_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.files.acts.note = None;
        cx.spawn(async move |this, cx| {
            let gone = path.clone();
            let result = smol::unblock(move || trash(&gone)).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.files_gone(&path, cx),
                    Err(e) => this.files.acts.note = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Aviso embaixo da árvore.
    pub(super) fn render_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = ds(cx);
        let acts = &self.files.acts;
        let text = acts.note.clone().or_else(|| acts.copying.then(|| "Copying…".to_string()))?;
        Some(
            div()
                .h_flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .m(px(8.))
                .pl(px(10.))
                .pr(px(4.))
                .py(px(4.))
                .rounded(px(10.))
                .bg(d.surface_muted)
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(d.text_primary)
                .child(div().flex_1().min_w_0().py(px(4.)).child(text))
                .when(acts.note.is_some(), |s| {
                    s.child(icon_button("files-note-close", "close", true, &d).on_click(cx.listener(|this, _, _, cx| {
                        this.files.acts.note = None;
                        cx.notify();
                    })))
                })
                .into_any_element(),
        )
    }

    /// O campo no lugar do nome, na linha que está sendo renomeada.
    pub(crate) fn naming_field(input: &Entity<InputState>, cx: &App) -> AnyElement {
        let d = ds(cx);
        div()
            .flex_1()
            .min_w_0()
            .h(px(22.))
            .px(px(5.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .bg(d.surface)
            .shadow(crate::ds::field_ring(&d))
            .cursor_text()
            .child(Input::new(input).appearance(false).w_full().h(px(20.)).p_0().text_size(px(13.)))
            .into_any_element()
    }

    pub(crate) fn render_file_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let acts = &self.files.acts;
        if acts.menu.is_some() {
            *acts.last.borrow_mut() = acts.menu.clone();
        }
        let t = self.fx.show("file-menu", acts.menu.is_some(), 130)?;
        let menu = acts.last.borrow().clone()?;
        let d = ds(cx);
        let _shade = faded(t);
        type Act = fn(&mut MelvenApp, Menu, &mut Window, &mut Context<MelvenApp>);
        let mut items: Vec<(&'static str, &'static str, bool, Act)> = vec![];
        if !menu.file {
            items.push(("New file", "fileplus", true, |this, m, window, cx| this.start_making(m, window, cx)));
        }
        if menu.file {
            items.push(("Format file", "list", true, |this, m, window, cx| this.format_file(m.path, window, cx)));
        } else if !menu.dir {
            items.push(("Open", "file", true, |this, m, window, cx| this.open_file(m.path, window, cx)));
        }
        if !menu.root && !menu.file {
            items.push(("Rename", "edit", true, |this, m, window, cx| this.start_naming(m.path, m.dir, window, cx)));
            items.push(("Copy", "copy", true, |this, m, _, _| this.files.acts.copied = Some(m.path)));
        }
        if !menu.file {
            items.push(("Paste", "paste", acts.copied.is_some() && !acts.copying, |this, m, _, cx| {
                // num arquivo, cola ao lado dele
                let dir = if m.dir { Some(m.path) } else { m.path.parent().map(Into::into) };
                if let Some(dir) = dir {
                    this.paste_into(dir, cx)
                }
            }));
        }
        items.push(("Copy path", "path", true, |_, m, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(m.path.to_string_lossy().into_owned()))
        }));
        items.push(("Show in file manager", "folderopen", true, |_, m, _, cx| cx.reveal_path(&m.path)));
        if !menu.root && !menu.file {
            items.push(("Delete", "trash", true, |this, m, _, _| {
                this.files.ask = Some(Ask::Delete(m.path, m.dir));
                this.files.ask_error = false;
            }));
        }
        if !menu.file {
            items.push(("Show hidden files", "file", true, |this, _, _, cx| this.toggle_hidden(cx)));
        }
        let mut list = div()
            .w(px(WIDTH))
            .p(px(6.))
            .rounded(px(14.))
            .bg(d.surface)
            .shadow(d.shadow_menu())
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.files.acts.menu = None;
                cx.notify();
            }));
        for (label, glyph, on, act) in items {
            let danger = label == "Delete";
            let menu = menu.clone();
            let glyph = icon(glyph, 16., if danger { d.danger_text } else { d.icon_default });
            list = list.child(if on {
                crate::menu_item_tone(label, danger, &d).child(glyph).child(label).when(label == "Format file", |s| {
                    s.child(div().flex_1()).child(crate::kbd("Shift+Alt+F", &d))
                }).when(label == "Show hidden files" && super::hidden(), |s| {
                    s.child(div().flex_1()).child(icon("check", 16., d.icon_default))
                }).on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    // durante a saída do menu, o segundo clique não conta
                    if this.files.acts.menu.take().is_some() {
                        act(this, menu.clone(), window, cx);
                    }
                    cx.notify();
                }))
            } else {
                // apagado: o desenho do item, sem hover nem clique
                div()
                    .id(label)
                    .h_flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(32.))
                    .px(px(8.))
                    .text_size(px(14.))
                    .text_color(d.icon_active)
                    .opacity(0.4)
                    .child(glyph)
                    .child(label)
            });
        }
        let list = div().opacity(t).pt(px(4. * t)).child(list);
        Some(
            deferred(anchored().position(menu.at).snap_to_window_with_margin(px(8.)).child(list))
                .with_priority(1)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{moved, new_file, new_folder, paste, rename};
    use std::fs;
    use std::path::Path;

    #[test]
    fn renaming_never_replaces_a_file() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (tmp.path().join("a.txt"), tmp.path().join("b.txt"));
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        for bad in ["b.txt", "", ".", "..", "x/y", "../c"] {
            assert!(rename(&a, bad).is_err(), "{bad}");
        }
        assert_eq!((fs::read_to_string(&a).unwrap(), fs::read_to_string(&b).unwrap()), ("a".into(), "b".into()));
        assert_eq!(rename(&a, "ç d.md").unwrap(), tmp.path().join("ç d.md"));
        assert!(!a.exists());
        // um atalho quebrado também ocupa o nome
        std::os::unix::fs::symlink("nowhere", &a).unwrap();
        assert!(rename(&b, "a.txt").is_err());
    }

    #[test]
    fn a_new_file_never_replaces_another() {
        let tmp = tempfile::tempdir().unwrap();
        let made = new_file(tmp.path(), "ação.md").unwrap();
        assert!(made == tmp.path().join("ação.md") && fs::read(&made).unwrap().is_empty());
        fs::write(&made, "text").unwrap();
        for bad in ["ação.md", "", "..", "a/b", "\0"] {
            assert!(new_file(tmp.path(), bad).is_err(), "{bad}");
        }
        assert_eq!(fs::read_to_string(&made).unwrap(), "text");
        assert!(new_file(&tmp.path().join("gone"), "x").is_err());
    }

    #[test]
    fn a_new_folder_needs_a_free_name() {
        let tmp = tempfile::tempdir().unwrap();
        let made = new_folder(tmp.path(), "ação 1").unwrap();
        assert!(made.is_dir() && made == tmp.path().join("ação 1"));
        for bad in ["ação 1", "", "..", "a/b"] {
            assert!(new_folder(tmp.path(), bad).is_err(), "{bad}");
        }
        assert!(new_folder(&tmp.path().join("gone"), "x").is_err());
    }

    #[test]
    fn pasting_picks_a_free_name_and_stays_out_of_itself() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("v1.0");
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("sub/x"), "x").unwrap();
        std::os::unix::fs::symlink("sub", dir.join("link")).unwrap();
        let a = tmp.path().join("a.txt");
        fs::write(&a, "a").unwrap();
        assert_eq!(paste(&a, tmp.path()).unwrap(), tmp.path().join("a copy.txt"));
        assert_eq!(paste(&a, tmp.path()).unwrap(), tmp.path().join("a copy 2.txt"));
        assert_eq!(paste(&a, &dir).unwrap(), dir.join("a.txt"));
        let twin = paste(&dir, tmp.path()).unwrap();
        assert_eq!(twin, tmp.path().join("v1.0 copy"));
        assert_eq!(fs::read_to_string(twin.join("sub/x")).unwrap(), "x");
        assert!(twin.join("link").is_symlink());
        assert!(paste(&dir, &dir.join("sub")).is_err() && paste(&dir, &dir).is_err());
        assert!(paste(&tmp.path().join("gone"), tmp.path()).is_err());
    }

    #[test]
    fn what_was_inside_follows() {
        let at = |p: &str| moved(Path::new(p), Path::new("/a/b"), Path::new("/a/c"));
        assert_eq!(at("/a/b"), Some("/a/c".into()));
        assert_eq!(at("/a/b/x"), Some("/a/c/x".into()));
        assert_eq!(at("/a/bb"), None);
    }
}
