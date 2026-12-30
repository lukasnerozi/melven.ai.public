//! Painel à direita do chat: arquivos, git, páginas e terminal, uma ferramenta por vez.
use crate::ds::{self, WindowCorners, Variant, button, ds, icon, icon_button};
use crate::{MelvenApp, changes, filetype, media, pets::{self, orbs}, preview};
use gpui_kit::component::StyledExt;
use gpui_kit::component::input::{Editor, EditorState, InputEvent, TabSize};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

mod format;
mod menu;
mod page;
mod terminal;
pub(crate) use menu::{moved, name_of, new_folder, rename, trash};

const ROW: f32 = 28.;
/// Larguras: a de início, a menor do painel e a menor que sobra para o chat.
const WIDTH: f32 = 360.;
const MIN: f32 = 240.;
const CHAT: f32 = 400.;
/// A parte do arquivo: quanto da altura no início, e o mínimo.
const SPLIT: f32 = 0.6;
const FILE_MIN: f32 = 140.;
/// Alturas fixas em volta da ferramenta aberta: barra do app, linha das ferramentas e rodapé.
const TITLE: f32 = 32.;
const HEAD: f32 = 48.;
const FOOT: f32 = 32.;
/// Duração do zoom das abas.
const TAB_MS: u64 = 340;
/// Acima disso o arquivo não é aberto aqui (e o Markdown aparece como texto).
const MAX_TEXT: u64 = 1024 * 1024;
const MAX_MARKDOWN: usize = 200 * 1024;

#[derive(Clone, PartialEq, Debug)]
struct Entry {
    path: PathBuf,
    name: String,
    dir: bool,
}

/// Uma linha da árvore: onde fica, quanto dela aparece e o giro da seta.
struct Row {
    entry: Entry,
    /// o nome de um dos projetos da árvore, e não uma pasta dentro dele
    head: bool,
    level: usize,
    turn: f32,
    y: f32,
    h: f32,
    alpha: f32,
}

enum View {
    Loading,
    Text(Entity<EditorState>),
    Picture(Arc<Image>, (f32, f32)),
    /// tipo que não dá para mostrar aqui, com o motivo
    Other(&'static str),
    /// um endereço desta máquina, sem arquivo
    Site,
}

/// As ferramentas do painel, na ordem do alto dele.
#[derive(Clone, Copy, Default, PartialEq)]
enum Tool {
    #[default]
    Files,
    Git,
    Web,
    Shell,
}

/// (ferramenta, nome, ícone)
const TOOLS: [(Tool, &str, &str); 4] = [
    (Tool::Files, "Files", "folder"),
    (Tool::Git, "Source Control", "branch"),
    (Tool::Web, "Browser", "globe"),
    (Tool::Shell, "Terminal", "terminal"),
];

/// Um arquivo ou uma página, numa aba.
struct Opened {
    path: PathBuf,
    changed: Option<SystemTime>,
    view: View,
    focus: FocusHandle,
    markdown: bool,
    /// criado agora aqui: abre já com o cursor, para escrever
    fresh: bool,
    mode: Mode,
    /// HTML, SVG ou um endereço: o Preview é a página viva
    page: bool,
    web: Option<Box<page::Page>>,
    /// o texto como está no disco
    saved: String,
    /// há algo escrito aqui que não foi salvo
    dirty: bool,
    /// o disco mudou com algo não salvo aqui: o texto de lá (`None` = o arquivo sumiu)
    outside: Option<Option<String>>,
    error: Option<String>,
    /// quem sabe formatar este arquivo, se há alguém
    format: Option<format::Tool>,
    formatting: bool,
    /// uma nova a cada leitura pedida, para ignorar respostas atrasadas
    turn: usize,
    typing: Option<Subscription>,
}

/// O que foi lido do disco, antes de virar tela.
enum Content {
    Text(String),
    Picture(Arc<Image>, (f32, f32)),
    Other(&'static str),
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Read,
    Edit,
    Preview,
}

/// O que está sendo arrastado: a borda do painel ou a divisória entre a lista e o arquivo.
#[derive(Clone, Copy, PartialEq)]
enum Grip {
    Side,
    Split,
}

/// Uma aba que está saindo: o lugar dela, o nome e se era a que estava à vista.
struct Gone {
    at: usize,
    path: PathBuf,
    name: String,
    on: bool,
    site: bool,
}

/// As abas de um workspace, guardadas enquanto outro está aberto.
#[derive(Default)]
struct Shelf {
    tool: Tool,
    /// o arquivo à vista, embaixo da lista
    shown: Option<PathBuf>,
    /// a página à vista no Browser
    site: Option<PathBuf>,
    tabs: Vec<Opened>,
    changes: changes::Changes,
}

/// Pergunta antes de perder algo não salvo.
#[derive(Clone, PartialEq)]
enum Ask {
    Close(PathBuf),
    Quit,
    /// fechar o app com isto rodando nos terminais
    Running(Vec<String>),
    /// fechar a aba deste terminal com isto rodando nela
    Stop(u64, Vec<String>),
    /// para a lixeira; se é uma pasta
    Delete(PathBuf, bool),
    /// do Source Control
    Git(changes::Question),
}

pub struct Files {
    open: bool,
    width: f32,
    /// quanto da altura é do arquivo (1 = até o topo)
    split: f32,
    dragging: Option<Grip>,
    /// os terminais, por pasta
    shells: HashMap<PathBuf, terminal::Slot>,
    /// número do próximo terminal
    shell_next: u64,
    /// alguém já está olhando o que roda neles, para o nome das abas
    shell_watch: std::cell::Cell<bool>,
    /// a pasta da conversa: abas, git e terminal são dela
    root: PathBuf,
    /// as pastas da árvore, com o nome do projeto; mais de uma quando há projetos lado a lado
    roots: Vec<(PathBuf, String)>,
    /// as recolhidas entre elas
    shut: HashSet<PathBuf>,
    children: HashMap<PathBuf, Vec<Entry>>,
    expanded: HashSet<PathBuf>,
    tool: Tool,
    /// o arquivo à vista, embaixo da lista
    shown: Option<PathBuf>,
    /// a página à vista no Browser
    site: Option<PathBuf>,
    tabs: Vec<Opened>,
    tabs_scroll: ScrollHandle,
    tree_scroll: ScrollHandle,
    tree_glide: ds::Glide,
    /// a rodinha dentro do arquivo aberto e no Changes
    file_wheel: crate::wheel::Wheel,
    git_wheel: crate::wheel::Wheel,
    /// abas que acabaram de fechar e ainda estão encolhendo
    leaving: Vec<Gone>,
    /// largura medida de cada aba, para crescer e encolher
    tabs_wide: std::rc::Rc<std::cell::RefCell<HashMap<PathBuf, f32>>>,
    shelves: HashMap<PathBuf, Shelf>,
    ask: Option<Ask>,
    ask_last: std::cell::RefCell<Option<Ask>>,
    ask_error: bool,
    /// o menu do botão direito
    acts: menu::Acts,
    pub(crate) changes: changes::Changes,
    /// o menu de branches do rodapé
    pub(crate) branches: Option<changes::Menu>,
    /// largura medida do nome de cada ferramenta, para crescer e encolher
    tools_wide: std::rc::Rc<std::cell::RefCell<HashMap<&'static str, f32>>>,
    /// a volta que relê as pastas enquanto o painel está aberto
    watch: Option<Task<()>>,
}

impl Default for Files {
    fn default() -> Self {
        let all = std::fs::read(prefs()).ok().and_then(|t| serde_json::from_slice::<serde_json::Value>(&t).ok());
        if let Some(name) = all.as_ref().and_then(|all| all["icons"].as_str()) {
            filetype::choose_named(name);
        }
        pets::choose_named(all.as_ref().and_then(|all| all["companions"].as_str()).unwrap_or_default());
        if let Some(name) = all.as_ref().and_then(|all| all["orb"].as_str()) {
            orbs::choose_named(name);
        }
        if let Some(on) = all.as_ref().and_then(|all| all["stacked"].as_bool()) {
            changes::STACKED.store(on, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(on) = all.as_ref().and_then(|all| all["hidden_files"].as_bool()) {
            HIDDEN.store(on, std::sync::atomic::Ordering::Relaxed);
        }
        Self {
            open: false,
            width: saved("width").map_or(WIDTH, |w| w.clamp(MIN, 4000.)),
            split: saved("split").map_or(SPLIT, |s| s.clamp(0., 1.)),
            dragging: None,
            shells: HashMap::new(),
            shell_next: 0,
            shell_watch: Default::default(),
            root: PathBuf::new(),
            roots: vec![],
            shut: HashSet::new(),
            children: HashMap::new(),
            expanded: HashSet::new(),
            tool: Tool::Files,
            shown: None,
            site: None,
            tabs: vec![],
            tabs_scroll: ScrollHandle::new(),
            tree_scroll: ScrollHandle::new(),
            tree_glide: Default::default(),
            file_wheel: Default::default(),
            git_wheel: Default::default(),
            leaving: vec![],
            tabs_wide: Default::default(),
            shelves: HashMap::new(),
            ask: None,
            ask_last: Default::default(),
            ask_error: false,
            acts: Default::default(),
            changes: Default::default(),
            branches: None,
            tools_wide: Default::default(),
            watch: None,
        }
    }
}

fn prefs() -> PathBuf {
    crate::store::data_dir().join("panel.json")
}

fn saved(name: &str) -> Option<f32> {
    let all = serde_json::from_slice::<serde_json::Value>(&std::fs::read(prefs()).ok()?).ok()?;
    all[name].as_f64().map(|n| n as f32)
}

/// Altura da lista e do arquivo juntos.
fn files_area(window: &Window) -> f32 {
    (f32::from(window.viewport_size().height) - TITLE - HEAD - FOOT).max(1.)
}

/// Altura do arquivo: nunca menor que o cabeçalho dele, e até o topo se quase não sobra lista.
fn file_height(split: f32, area: f32) -> f32 {
    let tall = (area * split).max(FILE_MIN);
    if area - tall < 1.5 * ROW { area } else { tall }
}

/// A largura pedida, sem espremer o chat nem sumir com o painel.
fn fit(width: f32, room: f32) -> f32 {
    width.min(room - CHAT).max(MIN)
}

/// A árvore mostra os arquivos que começam com ponto? Vale para todos os projetos.
static HIDDEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn hidden() -> bool {
    HIDDEN.load(std::sync::atomic::Ordering::Relaxed)
}

/// Pastas primeiro, depois arquivos; os ocultos só com `all`. A `.git` nunca aparece: mexer nela à mão
/// estraga o repositório. Pasta ilegível fica vazia.
fn list(dir: &Path, all: bool) -> Vec<Entry> {
    let mut out: Vec<Entry> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            (name != ".git" && (all || !name.starts_with('.'))).then(|| {
                let dir = match e.file_type() {
                    Ok(kind) if !kind.is_symlink() => kind.is_dir(),
                    _ => path.is_dir(),
                };
                Entry { dir, path, name }
            })
        })
        .collect();
    out.sort_by_cached_key(|e| (!e.dir, e.name.to_lowercase()));
    out
}

fn changed(path: &Path) -> Option<SystemTime> {
    path.metadata().and_then(|m| m.modified()).ok()
}

fn read(path: &Path) -> Content {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let Ok(meta) = path.metadata() else { return Content::Other("This file is no longer here") };
    // canos e dispositivos travariam a leitura
    if !meta.is_file() {
        return Content::Other("No preview for this kind of file");
    }
    if ["png", "jpg", "jpeg", "webp", "gif", "bmp", "ico"].contains(&ext.as_str()) {
        return match media::load(path) {
            Some((picture, size)) => Content::Picture(picture, size),
            None => Content::Other("Could not read this image"),
        };
    }
    if meta.len() > MAX_TEXT {
        return Content::Other("Too large to preview here");
    }
    match std::fs::read(path).map(String::from_utf8) {
        Ok(Ok(text)) if !text.contains('\0') => Content::Text(text),
        Ok(_) => Content::Other("No preview for this kind of file"),
        Err(_) => Content::Other("Could not read this file"),
    }
}

/// Troca o arquivo de uma vez (cópia ao lado e renomeia), para uma falha no meio não o cortar.
fn write(path: &Path, text: &str) -> std::io::Result<()> {
    let Ok(real) = path.canonicalize() else { return std::fs::write(path, text) };
    let mode = real.metadata()?.permissions();
    if mode.readonly() {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(real.parent().unwrap_or(Path::new("/")))?;
    std::io::Write::write_all(&mut tmp, text.as_bytes())?;
    tmp.as_file().set_permissions(mode)?;
    tmp.persist(&real)?;
    Ok(())
}

/// Linguagem das cores, pela extensão.
fn language(path: &Path) -> String {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "lock" => "toml",
        "sh" | "zsh" | "fish" => "bash",
        "mjs" | "cjs" | "jsx" => "javascript",
        "htm" | "svg" | "xml" => "html",
        "jsonl" | "jsonc" => "json",
        "markdown" => "markdown",
        "rs" => "rust",
        "py" => "python",
        "js" => "javascript",
        "ts" => "typescript",
        "md" => "markdown",
        "yml" => "yaml",
        other => other,
    }
    .into()
}

/// O recuo que o arquivo já usa: tab, ou o menor número de espaços no começo das linhas.
fn indent(text: &str) -> TabSize {
    let lines = text.lines().take(2000);
    if lines.clone().any(|l| l.starts_with('\t')) {
        return TabSize { tab_size: 4, hard_tabs: true };
    }
    let spaces = lines.map(|l| l.len() - l.trim_start_matches(' ').len()).filter(|n| *n >= 2).min();
    TabSize { tab_size: if spaces == Some(2) { 2 } else { 4 }, hard_tabs: false }
}

fn tab_key(path: &Path) -> String {
    format!("file-tab-{}", path.display())
}

/// Uma aba: de arquivo ou de terminal.
fn pill(id: ElementId, on: bool, d: &ds::Ds) -> Stateful<Div> {
    let hover = d.hover;
    div()
        .id(id)
        .h_flex()
        .flex_none()
        .items_center()
        .h(px(28.))
        .rounded(px(8.))
        .text_size(px(13.))
        .line_height(px(20.))
        .text_color(if on { d.text_primary } else { d.text_secondary })
        .cursor_pointer()
        .when(on, |s| s.bg(hover))
        .hover(move |s| s.bg(hover))
}

/// O x de uma aba; com `hidden`, só aparece com o mouse em cima dela (`group`).
fn tab_cross(id: &str, group: &SharedString, hidden: bool, d: &ds::Ds) -> Stateful<Div> {
    div()
        .id(ElementId::Name(id.to_string().into()))
        .group("tab-x")
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(20.))
        .rounded(px(6.))
        .cursor_pointer()
        // a aba já tem o fundo de hover: o x precisa de um mais forte
        .hover({
            let bg = d.text_primary.opacity(0.16);
            move |s| s.bg(bg)
        })
        .active({
            let bg = d.text_primary.opacity(0.28);
            move |s| s.bg(bg)
        })
        .child(icon("close", 14., d.text_secondary))
        // o mesmo x, mais claro, por cima
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .opacity(0.)
                .group_hover("tab-x", |s| s.opacity(1.))
                .child(icon("close", 14., d.text_primary)),
        )
        .when(hidden, |s| s.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)))
}

/// Aba crescendo ou encolhendo (`t` de 0 a 1): largura, altura e transparência juntas, como um zoom.
fn zoom(pill: Stateful<Div>, path: &Path, t: f32, wide: &std::rc::Rc<std::cell::RefCell<HashMap<PathBuf, f32>>>) -> AnyElement {
    let width = wide.borrow().get(path).copied().unwrap_or(0.);
    let (wide, path) = (wide.clone(), path.to_path_buf());
    let measure = canvas(
        move |bounds, _, _| {
            wide.borrow_mut().insert(path, f32::from(bounds.size.width));
        },
        |_, _, _, _| {},
    );
    div()
        .flex()
        .flex_none()
        .items_center()
        .overflow_hidden()
        .opacity(t)
        .when(t < 1., |s| s.w(px(width * t)))
        .child(pill.relative().h(px(18. + 10. * t)).child(measure.absolute().inset_0()))
        .into_any_element()
}

impl Opened {
    fn new(path: PathBuf, cx: &mut App) -> Self {
        Opened {
            path,
            changed: None,
            view: View::Loading,
            focus: cx.focus_handle(),
            markdown: false,
            fresh: false,
            mode: Mode::Read,
            page: false,
            web: None,
            saved: String::new(),
            dirty: false,
            outside: None,
            error: None,
            format: None,
            formatting: false,
            turn: 0,
            typing: None,
        }
    }

    /// Uma página do Browser, e não um arquivo.
    fn site(&self) -> bool {
        matches!(self.view, View::Site)
    }

    fn name(&self) -> String {
        // a aba do Browser leva o nome do servidor que está nela
        if self.site() {
            return self.web.as_ref().and_then(|p| p.server()).unwrap_or("New page".into());
        }
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

/// O ícone da aba: o do tipo do arquivo, ou o globo num endereço.
fn tab_icon(path: &Path, site: bool, d: &ds::Ds) -> AnyElement {
    if site {
        return icon("globe", 16., d.icon_default).into_any_element();
    }
    filetype::icon(&path.to_string_lossy(), false, false, d.dark).into_any_element()
}

/// Linha com o caminho do arquivo aberto; quem chama põe os botões à direita.
pub(crate) fn file_head(path: &str, d: &ds::Ds) -> Div {
    div()
        .h_flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(8.))
        .h(px(36.))
        .pl(px(8.))
        .pr(px(16.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_start()
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(d.text_secondary)
                .child(path.to_string()),
        )
}

impl Files {
    fn current(&self) -> Option<&Opened> {
        let path = match self.tool {
            Tool::Files => self.shown.as_ref()?,
            Tool::Web => self.site.as_ref()?,
            Tool::Git | Tool::Shell => return None,
        };
        self.tabs.iter().find(|o| &o.path == path)
    }

    fn get(&mut self, path: &Path) -> Option<&mut Opened> {
        self.tabs.iter_mut().find(|o| o.path == path)
    }

    /// A pasta do projeto que tem este arquivo.
    fn root_of(&self, path: &Path) -> PathBuf {
        let found = self.roots.iter().map(|(r, _)| r).filter(|r| path.starts_with(r)).max_by_key(|r| r.as_os_str().len());
        found.unwrap_or(&self.root).clone()
    }

    pub(crate) fn ask_git(&mut self, what: changes::Question) {
        self.ask = Some(Ask::Git(what));
        self.ask_error = false;
    }

    pub(crate) fn on_git(&self) -> bool {
        self.tool == Tool::Git
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// As mudanças de um workspace, aberto ou guardado.
    pub(crate) fn changes_of(&mut self, root: &Path) -> Option<&mut changes::Changes> {
        if self.root == root { Some(&mut self.changes) } else { self.shelves.get_mut(root).map(|s| &mut s.changes) }
    }

    /// O que mudou no git neste caminho, no repositório do projeto dele.
    fn dot(&self, path: &Path, d: &ds::Ds) -> Option<Hsla> {
        let others = self.roots.iter().filter(|(r, _)| *r != self.root).filter_map(|(r, _)| self.shelves.get(r));
        self.changes.dot(path, d).or_else(|| others.into_iter().find_map(|s| s.changes.dot(path, d)))
    }

    /// Está dentro de uma das pastas da árvore?
    fn holds(&self, path: &Path) -> bool {
        path.starts_with(&self.root) || self.roots.iter().any(|(r, _)| path.starts_with(r))
    }

    pub(crate) fn is_dirty(&self, path: &Path) -> bool {
        self.tabs.iter().any(|o| o.dirty && o.path == path)
    }

    /// Quantos arquivos não salvos, contando os outros workspaces.
    fn unsaved(&self) -> usize {
        self.tabs.iter().chain(self.shelves.values().flat_map(|s| &s.tabs)).filter(|o| o.dirty).count()
    }

    /// As linhas da árvore e a altura total. Pasta abrindo ou fechando mostra só parte do que tem dentro.
    fn rows(&self, fx: &ds::Fx) -> (Vec<Row>, f32) {
        fn walk(files: &Files, fx: &ds::Fx, dir: &Path, level: usize, top: f32, out: &mut Vec<Row>) -> f32 {
            let mut y = top;
            // o arquivo que está sendo criado: no alto da pasta, ou logo abaixo do que recebeu o clique
            let new = files.acts.naming.as_ref().and_then(|n| n.making.as_ref().map(|after| (&n.path, after)));
            let new = new.filter(|(path, _)| path.parent() == Some(dir));
            let blank = |y: f32, out: &mut Vec<Row>| {
                let Some((path, _)) = new else { return 0. };
                let entry = Entry { path: path.clone(), name: String::new(), dir: false };
                out.push(Row { entry, head: false, level, turn: 0., y, h: ROW, alpha: 1. });
                ROW
            };
            if new.is_some_and(|(_, after)| after.is_none()) {
                y += blank(y, out);
            }
            for e in files.children.get(dir).into_iter().flatten() {
                let at = out.len();
                out.push(Row { entry: e.clone(), head: false, level, turn: 0., y, h: ROW, alpha: 1. });
                y += ROW;
                if !e.dir {
                    if new.is_some_and(|(_, after)| after.as_ref() == Some(&e.path)) {
                        y += blank(y, out);
                    }
                    continue;
                }
                // a mesma animação dos grupos de chats da sidebar
                let open = files.expanded.contains(&e.path);
                // antes do slide, para a primeira abertura já ter fade
                let fade = fx.show(&format!("dir-fade-{}", e.path.display()), open, if open { 260 } else { 130 }).unwrap_or(0.);
                let Some(t) = fx.slide(&format!("dir-{}", e.path.display()), open) else { continue };
                out[at].turn = t;
                let tall = walk(files, fx, &e.path, level + 1, y, out) * t;
                if t < 1. || fade < 1. {
                    for row in &mut out[at + 1..] {
                        row.h = row.h.min(y + tall - row.y);
                        row.alpha *= fade;
                    }
                    out.retain(|row| row.h > 0.);
                }
                y += tall;
            }
            y - top
        }
        let mut out = vec![];
        if self.roots.len() < 2 {
            let tall = walk(self, fx, &self.root, 0, 0., &mut out);
            return (out, tall);
        }
        let mut y = 0.;
        for (i, (path, name)) in self.roots.iter().enumerate() {
            y += if i > 0 { 8. } else { 0. };
            let at = out.len();
            let open = !self.shut.contains(path);
            let t = fx.slide(&format!("root-{}", path.display()), open).unwrap_or(0.);
            let entry = Entry { path: path.clone(), name: name.clone(), dir: true };
            out.push(Row { entry, head: true, level: 0, turn: t, y, h: ROW, alpha: 1. });
            y += ROW;
            if t == 0. {
                continue;
            }
            let tall = walk(self, fx, path, 0, y, &mut out) * t;
            if t < 1. {
                for row in &mut out[at + 1..] {
                    row.h = row.h.min(y + tall - row.y);
                    row.alpha *= t;
                }
                out.retain(|row| row.h > 0.);
            }
            y += tall;
        }
        (out, y)
    }
}

impl MelvenApp {
    /// Mantém o painel na pasta do workspace aberto; chamado a cada desenho.
    pub(crate) fn sync_files(&mut self, root: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.tend_pages(window, cx);
        let Some(root) = root.filter(|_| self.files.open).map(Path::new) else { return };
        let mut roots: Vec<_> = self.side_projects().into_iter().map(|p| (PathBuf::from(&p.path), p.name.clone())).collect();
        // numa sala, a conversa pode ser de um projeto que não está na sidebar: os arquivos são os dele
        if !roots.iter().any(|(r, _)| r == root) {
            let name = root.to_str().and_then(|p| self.store.project(p)).map_or(String::new(), |p| p.name.clone());
            roots = vec![(root.into(), name)];
        }
        if self.files.roots != roots {
            self.files.roots = roots;
            self.files.watch = None;
        }
        if self.files.root != root {
            let f = &mut self.files;
            let old = std::mem::replace(&mut f.root, root.into());
            let next = f.shelves.remove(root).unwrap_or_default();
            let shelf = Shelf {
                tool: std::mem::replace(&mut f.tool, next.tool),
                shown: std::mem::replace(&mut f.shown, next.shown),
                site: std::mem::replace(&mut f.site, next.site),
                tabs: std::mem::replace(&mut f.tabs, next.tabs),
                changes: std::mem::replace(&mut f.changes, next.changes),
            };
            f.shelves.insert(old, shelf);
            let keep = |p: &PathBuf| f.roots.iter().any(|(r, _)| p.starts_with(r));
            let same = f.roots.iter().any(|(r, _)| f.children.contains_key(r));
            f.children.retain(|p, _| keep(p));
            f.leaving.clear();
            f.branches = None;
            f.acts.menu = None;
            f.acts.naming = None;
            // projetos lado a lado: a lista é a mesma, só a conversa mudou
            if !same {
                f.tree_glide.jump(0.);
                f.tree_scroll.set_offset(point(px(0.), px(0.)));
            }
            f.watch = None;
        }
        if self.files.watch.is_none() {
            self.watch_files(window, cx);
        }
    }

    /// Relê as pastas abertas, os arquivos das abas e o git (na aba dele) a cada 2 segundos.
    pub(crate) fn watch_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.files.watch = Some(cx.spawn_in(window, async move |this, cx| {
            let mut git_at = Instant::now();
            loop {
                let Ok((root, dirs, open, page)) = this.read_with(cx, |this, _| {
                    let f = &this.files;
                    let dirs: Vec<PathBuf> = std::iter::once(&f.root).chain(f.roots.iter().map(|(r, _)| r)).chain(f.expanded.iter().filter(|p| f.holds(p))).cloned().collect();
                    let open: Vec<PathBuf> = f.tabs.iter().map(|o| o.path.clone()).collect();
                    (f.root.clone(), dirs, open, {
                        f.current().filter(|o| o.page && o.mode == Mode::Preview && !matches!(o.view, View::Site)).map(|o| o.path.clone())
                    })
                }) else {
                    return;
                };
                let (lists, seen, page) = smol::unblock(move || {
                    let lists: Vec<_> = dirs.into_iter().map(|d| (d.clone(), list(&d, hidden()))).collect();
                    let seen: Vec<_> = open.into_iter().map(|f| (changed(&f), f)).collect();
                    (lists, seen, page.map(|p| (preview::stamp(&p), p)))
                })
                .await;
                let alive = this.update_in(cx, |this, window, cx| {
                    let mut new = false;
                    for (dir, list) in lists {
                        if this.files.children.get(&dir) != Some(&list) {
                            this.files.children.insert(dir, list);
                            new = true;
                        }
                    }
                    for (at, path) in seen {
                        if this.files.get(&path).is_some_and(|o| o.changed != at) {
                            this.read_file(path, window, cx);
                        }
                    }
                    // a página ou um CSS dela mudou
                    if let Some((stamp, path)) = page {
                        this.page_changed(&path, stamp);
                    }
                    if new {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
                // o git vem depois, para um repositório grande não atrasar a lista
                let Ok((on, shown)) = this.read_with(cx, |this, _| (this.files.tool == Tool::Git, this.files.changes.asked())) else { return };
                if on || Instant::now() >= git_at {
                    let begun = Instant::now();
                    let git = smol::unblock(move || changes::load(&root, shown.filter(|_| on))).await;
                    // demorou: com o Changes fechado, descansa mais antes de ler de novo
                    let alive = this.update(cx, |this, cx| {
                        if this.files.changes.apply(git, cx) {
                            cx.notify();
                        }
                        this.check_remote(cx);
                        let f = &this.files;
                        f.roots.iter().map(|(r, _)| r.clone()).filter(|r| *r != f.root).collect::<Vec<_>>()
                    });
                    let Ok(others) = alive else { return };
                    // os projetos ao lado, só para as bolinhas da lista
                    for root in others {
                        let from = root.clone();
                        let git = smol::unblock(move || changes::load(&from, None)).await;
                        let alive = this.update(cx, |this, cx| {
                            if this.files.root != root && this.files.shelves.entry(root).or_default().changes.apply(git, cx) {
                                cx.notify();
                            }
                        });
                        if alive.is_err() {
                            return;
                        }
                    }
                    git_at = Instant::now() + begun.elapsed() * 10;
                }
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        }));
    }

    fn toggle_files(&mut self, cx: &mut Context<Self>) {
        self.files.open = !self.files.open;
        self.files.dragging = None;
        self.files.watch = None;
        self.tip_over = None;
        cx.notify();
    }

    fn toggle_dir(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if self.files.roots.len() > 1 && self.files.roots.iter().any(|(r, _)| *r == dir) {
            if !self.files.shut.remove(&dir) {
                self.files.shut.insert(dir);
            }
            return cx.notify();
        }
        if self.files.expanded.remove(&dir) {
            cx.notify();
            return;
        }
        self.open_dir(dir, cx);
    }

    /// Lê a pasta e só então abre, para a animação já saber a altura do que tem dentro.
    fn open_dir(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let from = dir.clone();
            let entries = smol::unblock(move || list(&from, hidden())).await;
            let _ = this.update(cx, |this, cx| {
                // o workspace pode ter mudado enquanto lia
                if this.files.holds(&dir) {
                    this.files.children.insert(dir.clone(), entries);
                    this.files.expanded.insert(dir);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn wheel_tree(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let f = &self.files;
        let max = f32::from(f.tree_scroll.max_offset().y).abs();
        let delta = f32::from(event.delta.pixel_delta(px(ds::WHEEL_LINE)).y);
        cx.stop_propagation();
        if delta == 0. {
            return;
        }
        let to = (f.tree_glide.to.get().min(max) - delta).clamp(0., max);
        if event.delta.precise() {
            // touchpad: já vem contínuo, acompanha o dedo
            f.tree_glide.jump(to);
            f.tree_scroll.set_offset(point(px(0.), px(-to)));
        }
        f.tree_glide.to.set(to);
        cx.notify();
    }

    pub(crate) fn open_git(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_tool(Tool::Git, window, cx);
    }

    /// Abre uma ferramenta do alto do painel.
    fn pick_tool(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let again = self.files.tool == tool;
        match tool {
            Tool::Files => {
                // de novo em Files: a lista volta, se o arquivo está esticado por cima dela
                if again && self.files.shown.is_some() && self.top_height(window) < 3. * ROW {
                    self.files.split = SPLIT;
                    self.save_panel();
                }
            }
            Tool::Git => {
                self.prepare_changes(window, cx);
                self.follow_remote();
                // lê já, sem esperar a próxima volta
                self.files.watch = None;
            }
            // sem nenhuma página, já abre uma para digitar o endereço
            Tool::Web if self.files.site.is_none() => return self.open_site(None, window, cx),
            Tool::Web => {}
            Tool::Shell => return self.open_shell(window, cx),
        }
        self.files.tool = tool;
        if self.files.watch.is_none() {
            self.watch_files(window, cx);
        }
    }

    fn show_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let site = self.files.get(&path).is_some_and(|o| o.site());
        if let Some(i) = self.files.tabs.iter().filter(|o| o.site() == site).position(|o| o.path == path) {
            self.files.tabs_scroll.scroll_to_item(i);
        }
        self.files.tool = if site { Tool::Web } else { Tool::Files };
        if site {
            self.files.site = Some(path);
            return cx.notify();
        }
        self.files.shown = Some(path.clone());
        // o arquivo não pode ficar por cima da própria linha na lista
        let (room, glide) = (self.top_height(window), &self.files.tree_glide);
        if let Some(row) = self.files.rows(&self.fx).0.iter().find(|r| r.entry.path == path)
            && room >= 2. * ROW
        {
            let at = glide.to.get();
            glide.to.set(if row.y < at { row.y } else { at.max(row.y + 1.5 * ROW - room) });
        }
        if self.files.watch.is_none() {
            self.watch_files(window, cx);
        }
        cx.notify();
    }

    fn open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.get(&path).is_none() {
            let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            // começa fechada, para o próximo desenho já crescer
            self.files.leaving.retain(|g| g.path != path);
            self.fx.smooth(&tab_key(&path), false, TAB_MS);
            let mut opened = Opened::new(path.clone(), cx);
            opened.markdown = ["md", "markdown"].contains(&ext.as_str());
            // o Markdown já abre formatado
            if opened.markdown {
                opened.mode = Mode::Preview;
            }
            opened.page = preview::is_page(&path);
            self.files.tabs.push(opened);
            self.read_file(path.clone(), window, cx);
        }
        self.show_file(path, window, cx);
    }

    fn read_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(o) = self.files.get(&path) else { return };
        o.turn += 1;
        let turn = o.turn;
        let root = self.files.root_of(&path);
        cx.spawn_in(window, async move |this, cx| {
            let from = path.clone();
            let (at, content, tool) = smol::unblock(move || (changed(&from), read(&from), format::find(&from, &root))).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(o) = this.files.get(&path).filter(|o| o.turn == turn) else { return };
                o.changed = at;
                o.format = tool;
                if o.dirty {
                    // nunca passa por cima do que foi escrito aqui: pergunta
                    let disk = if let Content::Text(text) = content { Some(text) } else { None };
                    o.outside = (disk.as_ref() != Some(&o.saved)).then_some(disk);
                    cx.notify();
                    return;
                }
                match content {
                    Content::Text(text) => {
                        o.saved = text.clone();
                        if let View::Text(state) = &o.view {
                            // o mesmo arquivo mudou: troca só o texto
                            if state.read(cx).value().as_ref() != text {
                                state.update(cx, |s, cx| s.set_value(text, window, cx));
                            }
                        } else {
                            let prose = o.markdown || path.extension().is_none() || path.extension().is_some_and(|e| e == "txt");
                            let state = cx.new(|cx| {
                                EditorState::new(window, cx)
                                    .language(language(&path))
                                    .tab_size(indent(&text))
                                    // código não quebra a linha, para o recuo ficar à vista
                                    .soft_wrap(prose)
                                    .default_value(text)
                            });
                            let typing = cx.subscribe(&state, move |this, state, ev: &InputEvent, cx| {
                                if !matches!(ev, InputEvent::Change) {
                                    return;
                                }
                                let text = state.read(cx).value();
                                // a aba pode estar guardada com outro workspace
                                let f = &mut this.files;
                                let all = f.tabs.iter_mut().chain(f.shelves.values_mut().flat_map(|s| &mut s.tabs));
                                // pelo texto, e não pelo caminho, que pode ser renomeado
                                for o in all.filter(|o| matches!(&o.view, View::Text(s) if *s == state)) {
                                    o.dirty = text.as_ref() != o.saved;
                                    o.error = None;
                                }
                                cx.notify();
                            });
                            let Some(o) = this.files.get(&path) else { return };
                            o.typing = Some(typing);
                            // acabou de ser criado: já dá para escrever
                            if std::mem::take(&mut o.fresh) {
                                o.mode = Mode::Edit;
                                state.update(cx, |s, cx| s.focus(window, cx));
                            }
                            o.view = View::Text(state);
                        }
                    }
                    Content::Picture(picture, size) => o.view = View::Picture(picture, size),
                    Content::Other(why) => {
                        o.view = View::Other(why);
                        o.mode = Mode::Read;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// O arquivo aberto (ou a mensagem do commit) está com o cursor dentro: o teclado é dele, não do chat.
    pub(crate) fn in_file(&self, window: &Window, cx: &App) -> bool {
        if self.in_shell(window, cx) {
            return true;
        }
        let writing = self.files.tool == Tool::Git && self.files.changes.writing(window, cx);
        let naming = self.files.acts.naming.as_ref().is_some_and(|n| n.input.read(cx).focus_handle(cx).is_focused(window));
        let page = self.files.page().is_some_and(|p| p.focus.is_focused(window) || p.address.read(cx).focus_handle(cx).is_focused(window));
        let branch = self.files.branches.as_ref().is_some_and(|m| m.writing(window, cx));
        self.files.open && (writing || naming || branch || page || self.files.current().is_some_and(|o| o.focus.contains_focused(window, cx)))
    }

    /// Teclas do painel; devolve se a tecla foi usada.
    pub(crate) fn files_key(&mut self, stroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.files.ask.is_some() {
            if stroke.key == "escape" {
                self.files.ask = None;
                cx.notify();
            }
            return true;
        }
        if self.page_key(stroke, window, cx) {
            return true;
        }
        if stroke.key == "escape" && self.files.open {
            if self.files.branches.as_mut().is_some_and(|m| m.close()) {
                self.focus.focus(window, cx);
                cx.notify();
                return true;
            }
            if self.files.acts.menu.take().is_some() {
                cx.notify();
                return true;
            }
            if self.files.acts.naming.is_some() {
                self.stop_naming(window, cx);
                return true;
            }
        }
        if stroke.key == "s" && stroke.modifiers.control && self.files.open
            && let Some(path) = self.files.current().map(|o| o.path.clone())
        {
            self.save_file(&path, window, cx);
            return true;
        }
        let m = &stroke.modifiers;
        if stroke.key == "f" && m.shift && m.alt && !m.control && !m.platform && self.files.open
            && let Some(path) = self.files.current().filter(|o| o.format.is_some()).map(|o| o.path.clone())
        {
            self.format_file(path, window, cx);
            return true;
        }
        false
    }

    /// Salva uma aba; se o disco mudou nesse meio-tempo, pergunta em vez de sobrescrever.
    fn save_file(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let f = &mut self.files;
        let mut all = f.tabs.iter_mut().chain(f.shelves.values_mut().flat_map(|s| &mut s.tabs));
        let Some(o) = all.find(|o| o.path == path) else { return true };
        let View::Text(state) = &o.view else { return true };
        if !o.dirty {
            return true;
        }
        cx.notify();
        if o.outside.is_some() {
            return false;
        }
        if changed(path) != o.changed {
            let path = path.to_path_buf();
            self.read_file(path, window, cx);
            return false;
        }
        let text = state.read(cx).value().to_string();
        match write(path, &text) {
            Ok(()) => {
                o.changed = changed(path);
                o.saved = text;
                o.dirty = false;
                o.error = None;
                true
            }
            Err(e) => {
                o.error = Some(match e.kind() {
                    std::io::ErrorKind::PermissionDenied => "Could not save: this file is read-only".into(),
                    std::io::ErrorKind::StorageFull => "Could not save: the disk is full".into(),
                    _ => format!("Could not save: {e}"),
                });
                false
            }
        }
    }

    /// Escolha quando o disco mudou: ficar com o texto daqui ou com o de lá.
    fn settle_file(&mut self, path: &Path, mine: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(o) = self.files.get(path) else { return };
        let Some(disk) = o.outside.take() else { return };
        if mine {
            // continua não salvo; o próximo Ctrl+S grava por cima do que está lá
            if let (Some(disk), View::Text(state)) = (&disk, &o.view) {
                o.dirty = state.read(cx).value().as_ref() != disk;
            }
            o.saved = disk.unwrap_or_default();
            if let View::Text(state) = &o.view {
                state.clone().update(cx, |s, cx| s.focus(window, cx));
            }
        } else {
            o.dirty = false;
            self.read_file(path.into(), window, cx);
        }
        cx.notify();
    }

    fn close_tab(&mut self, path: &Path, force: bool, cx: &mut Context<Self>) {
        let Some(i) = self.files.tabs.iter().position(|o| o.path == path) else { return };
        if self.files.tabs[i].dirty && !force {
            self.files.ask = Some(Ask::Close(path.into()));
            self.files.ask_error = false;
            cx.notify();
            return;
        }
        let gone = self.files.tabs.remove(i);
        let site = gone.site();
        // o lugar entre as abas da mesma ferramenta
        let at = self.files.tabs[..i].iter().filter(|o| o.site() == site).count();
        self.files.leaving.retain(|g| self.fx.smooth(&tab_key(&g.path), false, TAB_MS).is_some());
        let f = &mut self.files;
        let shown = if site { &mut f.site } else { &mut f.shown };
        let on = shown.as_deref() == Some(path);
        if on {
            let kin: Vec<_> = f.tabs.iter().filter(|o| o.site() == site).map(|o| &o.path).collect();
            *shown = kin.get(at.min(kin.len().saturating_sub(1))).map(|p| p.to_path_buf());
            // fechada a última página, o Browser não tem o que mostrar
            if site && shown.is_none() && f.tool == Tool::Web {
                f.tool = Tool::Files;
            }
        }
        f.leaving.push(Gone { at, path: path.into(), name: gone.name(), on, site });
        cx.notify();
    }

    /// Fechar o app: com algo não salvo, pergunta antes. Devolve se pode fechar já.
    pub(crate) fn may_quit(&mut self, cx: &mut Context<Self>) -> bool {
        self.no_restart();
        self.files.ask = Some(match self.files.unsaved() {
            0 => match self.shells_busy(cx) {
                busy if busy.is_empty() => return true,
                busy => Ask::Running(busy),
            },
            _ => Ask::Quit,
        });
        self.files.ask_error = false;
        cx.notify();
        false
    }

    fn answer(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.files.ask.clone() else { return };
        if let Ask::Delete(path, _) = ask {
            self.files.ask = None;
            self.trash_file(path, cx);
            cx.notify();
            return;
        }
        if let Ask::Git(what) = ask {
            self.files.ask = None;
            self.answer_git(what, window, cx);
            return cx.notify();
        }
        if let Ask::Running(_) = ask {
            cx.quit();
            return;
        }
        if let Ask::Stop(id, _) = ask {
            self.files.ask = None;
            self.close_shell(id, true, window, cx);
            // a pergunta tirou o cursor do terminal
            self.focus_shell(window, cx);
            return;
        }
        if save {
            let f = &self.files;
            let paths: Vec<PathBuf> = match &ask {
                Ask::Close(path) => vec![path.clone()],
                Ask::Quit => {
                    let all = f.tabs.iter().chain(f.shelves.values().flat_map(|s| &s.tabs));
                    all.filter(|o| o.dirty).map(|o| o.path.clone()).collect()
                }
                Ask::Delete(..) | Ask::Running(_) | Ask::Stop(..) | Ask::Git(_) => vec![],
            };
            let mut ok = true;
            for path in paths {
                ok &= self.save_file(&path, window, cx);
            }
            if !ok {
                self.files.ask_error = true;
                cx.notify();
                return;
            }
        }
        self.files.ask = None;
        match ask {
            Ask::Close(path) => self.close_tab(&path, true, cx),
            Ask::Quit => match self.shells_busy(cx) {
                busy if busy.is_empty() => cx.quit(),
                busy => self.files.ask = Some(Ask::Running(busy)),
            },
            Ask::Delete(..) | Ask::Running(_) | Ask::Stop(..) | Ask::Git(_) => {}
        }
        cx.notify();
    }

    pub(crate) fn render_files_ask(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.files.ask.is_some();
        if open {
            *self.files.ask_last.borrow_mut() = self.files.ask.clone();
        }
        let fade = self.fx.show("files-ask", open, 130);
        let lift = self.fx.show("files-ask-card", open, 200).unwrap_or(0.);
        let (fade, ask) = (fade?, self.files.ask_last.borrow().clone()?);
        let d = ds(cx);
        let _shade = ds::faded(fade);
        let (message, no, yes) = match &ask {
            Ask::Close(path) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                (format!("“{name}” has changes that were not saved."), "Don’t save", "Save")
            }
            Ask::Quit => {
                let n = match self.files.unsaved() {
                    1 => "1 file has".to_string(),
                    n => format!("{n} files have"),
                };
                (format!("{n} changes that were not saved."), "Close without saving", "Save and close")
            }
            Ask::Running(all) | Ask::Stop(_, all) => {
                let (what, it) = match all.as_slice() {
                    [one] => (format!("“{one}” is"), "it"),
                    all => (format!("{} programs are", all.len()), "them"),
                };
                let closing = if matches!(ask, Ask::Stop(..)) { "the tab" } else { "Melven" };
                (format!("{what} still running in the terminal. Closing {closing} stops {it}."), "", "Close anyway")
            }
            Ask::Delete(path, dir) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let inside = if *dir { " and everything inside it" } else { "" };
                let lost = match (self.files.unsaved_in(path), dir) {
                    (0, _) => String::new(),
                    (_, false) => " It has changes that were not saved, and they will be lost.".into(),
                    (n, true) => format!(" Open files with unsaved changes: {n}. Those changes will be lost."),
                };
                (format!("“{name}”{inside} will go to the system trash.{lost}"), "", "Move to trash")
            }
            Ask::Git(what) => {
                let (_, text, yes) = what.words();
                (text, "", yes)
            }
        };
        let (title, delete) = match &ask {
            Ask::Delete(_, true) => ("Delete this folder?", true),
            Ask::Delete(..) => ("Delete this file?", true),
            Ask::Running(_) => ("Close Melven?", true),
            Ask::Stop(..) => ("Close this terminal?", true),
            Ask::Git(what) => (what.words().0, true),
            _ => ("Save changes?", false),
        };
        let message = if self.files.ask_error {
            "Could not save. The file is read-only or was changed outside Melven. Go back to it to choose what to keep.".into()
        } else {
            message
        };
        let cancel = |this: &mut Self, cx: &mut Context<Self>| {
            this.files.ask = None;
            cx.notify();
        };
        Some(crate::dialog(
            title,
            div()
                .v_flex()
                .child(
                    div()
                        .mt(px(-20.))
                        .mb(px(24.))
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .text_color(d.text_on_muted)
                        .child(message),
                )
                .child(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            button("ask-cancel", "Cancel", None, Variant::Secondary, &d)
                                .on_click(cx.listener(move |this, _, _, cx| cancel(this, cx))),
                        )
                        .when(!delete, |s| {
                            s.child(
                                button("ask-no", no, None, Variant::Secondary, &d)
                                    .on_click(cx.listener(|this, _, window, cx| this.answer(false, window, cx))),
                            )
                        })
                        .child(
                            button("ask-yes", yes, None, if delete { Variant::Danger } else { Variant::Primary }, &d)
                                .on_click(cx.listener(|this, _, window, cx| this.answer(true, window, cx))),
                        ),
                ),
            cx.listener(move |this, _, _, cx| cancel(this, cx)),
            (fade, lift),
            &d,
        ))
    }

    /// Formata o texto que está na aba. Fica como edição não salva, que Ctrl+Z desfaz.
    fn format_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.files.root_of(&path);
        let Some(o) = self.files.get(&path).filter(|o| !o.formatting && o.outside.is_none()) else { return };
        let (Some(tool), View::Text(state)) = (o.format.clone(), &o.view) else { return };
        let (state, old) = (state.clone(), state.read(cx).value().to_string());
        o.formatting = true;
        o.error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let (from, text) = (path.clone(), old.clone());
            let new = smol::unblock(move || format::run(&tool, &from, &root, &text)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                cx.notify();
                // a aba pode ter mudado de nome ou estar guardada com outro projeto
                let f = &mut this.files;
                let mut all = f.tabs.iter_mut().chain(f.shelves.values_mut().flat_map(|s| &mut s.tabs));
                let Some(o) = all.find(|o| matches!(&o.view, View::Text(s) if *s == state)) else { return };
                o.formatting = false;
                let new = match new {
                    Ok(new) => new,
                    Err(why) => {
                        o.error = Some(format!("Could not format: {why}"));
                        return;
                    }
                };
                // escreveram enquanto ele trabalhava: vale o que está escrito
                if state.read(cx).value().as_ref() != old {
                    o.error = Some("The text changed while it was being formatted. Try again.".into());
                    return;
                }
                if new == old {
                    return;
                }
                o.mode = Mode::Edit;
                let (at, with) = format::difference(&old, &new);
                state.update(cx, |s, cx| {
                    let was = s.cursor();
                    s.set_readonly(false, cx);
                    s.set_selected_range(at.clone(), cx);
                    s.replace(with.to_string(), window, cx);
                    // o cursor continua onde estava, ou no começo do que mudou
                    let mut to = match was {
                        w if w <= at.start => w,
                        w if w >= at.end => w - at.len() + with.len(),
                        _ => at.start,
                    };
                    while !new.is_char_boundary(to) {
                        to -= 1;
                    }
                    s.set_selected_range(to..to, cx);
                    s.focus(window, cx);
                });
            });
        })
        .detach();
    }

    /// Arrastar a divisória; ao soltar, guarda a largura.
    pub(crate) fn drag_files(&mut self, event: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) {
        let Some(grip) = self.files.dragging else { return };
        if event.pressed_button != Some(MouseButton::Left) {
            self.drop_files(cx);
            return;
        }
        let size = window.viewport_size();
        match grip {
            Grip::Side => {
                let right = f32::from(size.width);
                self.files.width = fit(right - f32::from(event.position.x), self.files_room(window));
            }
            Grip::Split => {
                let area = files_area(window);
                let tall = f32::from(size.height) - FOOT - f32::from(event.position.y);
                self.files.split = (file_height(tall / area, area) / area).clamp(0., 1.);
            }
        }
        cx.notify();
    }

    pub(crate) fn drop_files(&mut self, cx: &mut Context<Self>) {
        if self.files.dragging.take().is_some() {
            self.save_panel();
            cx.notify();
        }
    }

    /// Mostra ou esconde os arquivos que começam com ponto, e relê as pastas abertas.
    fn toggle_hidden(&mut self, cx: &mut Context<Self>) {
        HIDDEN.fetch_xor(true, std::sync::atomic::Ordering::Relaxed);
        self.files.watch = None;
        self.save_panel();
        cx.notify();
    }

    pub(crate) fn save_panel(&self) {
        let f = &self.files;
        let all = serde_json::json!({ "width": f.width.round(), "split": f.split, "icons": filetype::pack().name(), "stacked": changes::stacked(), "hidden_files": hidden(), "companions": pets::kind().name(), "orb": orbs::names()[orbs::chosen()] });
        let _ = crate::store::replace(&prefs(), all.to_string().as_bytes());
    }

    /// Altura que sobra para a lista com um arquivo aberto.
    fn top_height(&self, window: &Window) -> f32 {
        let area = files_area(window);
        area - file_height(self.files.split, area)
    }

    /// Espaço para o chat e o painel juntos.
    fn files_room(&self, window: &Window) -> f32 {
        f32::from(window.viewport_size().width) - if self.side_shut { 64. } else { 264. }
    }

    /// Botão flutuante no canto do chat; com o painel aberto, o de esconder fica no mesmo lugar.
    pub(crate) fn render_files_button(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        // ao esconder, espera o painel sair e só então aparece aos poucos
        let t = self.fx.show_after("files-show-button", !self.files.open, 240, 400).unwrap_or(0.);
        (!self.files.open && t > 0.)
            .then(|| div().absolute().top(px((HEAD - 28.) / 2.)).right(px(12.)).opacity(t).child(self.files_toggle(false, cx)))
    }

    fn files_toggle(&self, open: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let d = ds(cx);
        let id = if open { "files-hide" } else { "files-show" };
        let hover = d.hover;
        let glyph = icon("sidebar", 16., d.text_subtle)
            // o ícone da sidebar, virado para a direita
            .with_transformation(Transformation::rotate(radians(std::f32::consts::PI)));
        let el = div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .size(px(28.))
            .rounded(px(8.))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(glyph)
            .on_click(cx.listener(|this, _, _, cx| this.toggle_files(cx)));
        div().flex_none().child(self.tip(el, id, if open { "Hide" } else { "Show" }, ds::Side::Bottom, cx))
    }

    pub(crate) fn render_files(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.fx.show("files", self.files.open, 260)?;
        let d = ds(cx);
        let width = fit(self.files.width, self.files_room(window));
        let body = match self.files.tool {
            Tool::Files => self.render_files_tool(window, cx),
            Tool::Git => {
                let wheel = self.files.git_wheel.layer();
                div().relative().v_flex().flex_1().min_h_0().child(wheel).child(self.render_changes(width, cx)).into_any_element()
            }
            Tool::Web => {
                let page = self.files.current().map(|o| self.render_file(o, window, cx));
                div().v_flex().flex_1().min_h_0().child(self.render_tabs(true, cx)).children(page).into_any_element()
            }
            Tool::Shell => self.render_shell(cx),
        };
        let line = d.ring_hover.opacity(0.5);
        let panel = div()
            .v_flex()
            .w(px(width))
            .h_full()
            .bg(d.surface_side)
            .window_bottom_right()
            // o mesmo contorno da sidebar e do header
            .shadow(d.shadow_surface())
            .child(self.render_panel_head(cx))
            .child(body)
            .child(self.render_foot(cx));
        let grip = div()
            .id("files-grip")
            .absolute()
            .left(px(-4.))
            .top_0()
            .bottom_0()
            .w(px(8.))
            .cursor_col_resize()
            .occlude()
            .group("files-grip")
            // clareia o contorno no hover e enquanto arrasta
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(2.5))
                    .w(px(1.5))
                    .when(self.files.dragging == Some(Grip::Side), |s| s.bg(line))
                    .group_hover("files-grip", move |s| s.bg(line)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.files.dragging = Some(Grip::Side);
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        Some(
            div()
                .relative()
                .flex_none()
                .h_full()
                .w(px(width * t))
                // o conteúdo não encolhe na animação: sai pela borda da janela
                .child(div().absolute().top_0().bottom_0().left_0().w(px(width)).child(panel))
                .child(grip)
                .into_any_element(),
        )
    }

    /// A lista e, embaixo, o arquivo aberto.
    fn render_files_tool(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        let line = d.ring_hover.opacity(0.5);
        let area = files_area(window);
        let tall = file_height(self.files.split, area);
        // o arquivo sobe ao abrir o primeiro e desce ao fechar o último
        let file = self.fx.slide("file-split", self.files.shown.is_some()).map(|t| {
            let part = div()
                .relative()
                .flex_none()
                .h(px(tall * t))
                .overflow_hidden()
                .bg(d.surface_side)
                .child(
                    div()
                        .v_flex()
                        .h(px(tall))
                        .child(self.render_tabs(false, cx))
                        .children(self.files.current().map(|o| self.render_file(o, window, cx))),
                )
                .child(d.top_line());
            let grip = div()
                .id("files-split")
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(tall * t - 4.))
                .h(px(8.))
                .cursor_row_resize()
                .occlude()
                .group("files-split")
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(3.))
                        .h(px(1.5))
                        .when(self.files.dragging == Some(Grip::Split), |s| s.bg(line))
                        .group_hover("files-split", move |s| s.bg(line)),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.files.dragging = Some(Grip::Split);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                );
            (part, grip)
        });
        let (part, grip) = file.unzip();
        div()
            .relative()
            .v_flex()
            .flex_1()
            .min_h_0()
            .child(div().v_flex().flex_1().min_h_0().overflow_hidden().child(self.render_file_tree(window, cx)))
            .children(part)
            .children(grip)
            .into_any_element()
    }

    fn render_file_tree(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let d = ds(cx);
        let (rows, tall) = self.files.rows(&self.fx);
        // o espaço vazio também tem menu: o da pasta do workspace
        let space = div().v_flex().flex_1().min_h_0().on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| this.open_menu(None, true, ev.position, cx)),
        );
        let note = self.render_note(cx);
        if rows.is_empty() {
            // enquanto a pasta é lida, nada
            let text = if self.files.children.contains_key(&self.files.root) {
                let text = "Files that you and your agents create show up here.";
                crate::empty::empty(crate::empty::Art::Files, "Nothing here yet", text, false, &d)
            } else {
                div().flex_1()
            };
            return space.child(text).children(note).into_any_element();
        }
        let me = cx.weak_entity();
        let acts = &self.files.acts;
        let naming = acts.naming.as_ref().map(|n| (n.path.clone(), n.input.clone()));
        let target = acts.menu.as_ref().map(|m| m.path.clone());
        let shown = self.files.shown.clone();
        self.files.tree_glide.follow(&self.files.tree_scroll, &self.fx);
        // só as linhas à vista são desenhadas, com uma folga
        let from = -f32::from(self.files.tree_scroll.offset().y) - 4. * ROW;
        let to = from + f32::from(window.viewport_size().height) + 8. * ROW;
        let lines: Vec<_> = rows
                .into_iter()
                .filter(|row| row.y + row.h > from && row.y < to)
                .map(|Row { entry, head, level, turn, y, h, alpha }| {
                    let open = self.files.expanded.contains(&entry.path);
                    let (me, hover) = (me.clone(), d.hover);
                    let field = naming.as_ref().filter(|(p, _)| *p == entry.path).map(|(_, input)| input);
                    let (editing, picked) = (field.is_some(), [&target, &shown].contains(&&Some(entry.path.clone())));
                    let (us, this) = (me.clone(), entry.clone());
                    let turn = std::f32::consts::FRAC_PI_2 * turn;
                    let id = ElementId::Name(format!("file-row-{}", entry.path.display()).into());
                    div().absolute().left_0().right_0().top(px(y)).h(px(h)).overflow_hidden().opacity(alpha).px(px(8.)).child(
                        div()
                            .id(id)
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .h(px(ROW))
                            .pl(px(6. + 14. * level as f32))
                            .pr(px(8.))
                            .rounded(px(8.))
                            .text_size(px(13.))
                            .line_height(px(20.))
                            .text_color(if entry.dir { d.text_primary } else { d.text_on_muted })
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .when(picked, |s| s.bg(hover))
                            .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                                cx.stop_propagation();
                                if !editing {
                                    let _ = us.update(cx, |app, cx| app.open_menu(Some(this.clone()), head, ev.position, cx));
                                }
                            })
                            .child(div().flex().flex_none().w(px(12.)).when(entry.dir, |s| {
                                s.child(
                                    icon("caret", 12., d.icon_default)
                                        .with_transformation(Transformation::rotate(radians(turn))),
                                )
                            }))
                            .when(!head, |s| s.child(filetype::icon(&entry.path.to_string_lossy(), entry.dir, open, d.dark)))
                            .when(head, |s| s.font_weight(FontWeight::MEDIUM))
                            .child(match field {
                                Some(input) => MelvenApp::naming_field(input, cx),
                                // o projeto, com a pasta dele em cinza
                                None if head => div()
                                    .h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(8.))
                                    .child(div().flex_none().max_w(relative(0.6)).truncate().child(entry.name.clone()))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .font_weight(FontWeight::NORMAL)
                                            .text_size(px(12.))
                                            .text_color(d.text_secondary)
                                            .child(crate::workspaces::short_path(&entry.path.to_string_lossy())),
                                    )
                                    .into_any_element(),
                                None => div().flex_1().min_w_0().truncate().child(entry.name.clone()).into_any_element(),
                            })
                            // o que mudou no git, no arquivo ou dentro da pasta
                            .children(self.files.dot(&entry.path, &d).filter(|_| !editing && !head).map(|color| {
                                div().flex_none().mx(px(4.)).size(px(6.)).rounded_full().bg(color)
                            }))
                            // solta no chat, vira anexo
                            .when(!editing, |s| {
                                s.on_drag(crate::attach::Dragged(entry.path.clone()), |file, at, _, cx| file.ghost(at, cx))
                            })
                            .on_click(move |_, window, cx| {
                                if editing {
                                    return;
                                }
                                let entry = entry.clone();
                                let _ = me.update(cx, |this, cx| {
                                    if entry.dir {
                                        this.toggle_dir(entry.path, cx)
                                    } else {
                                        this.open_file(entry.path, window, cx)
                                    }
                                });
                            }),
                    )
                })
                .collect();
        let tree = div()
            .id("files-tree")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.files.tree_scroll)
            // a rodinha é tratada no conteúdo, antes da rolagem seca do GPUI
            .child(div().id("files-tree-in").on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| this.wheel_tree(event, cx))).relative().w_full().flex_none().h(px(tall + 8.)).children(lines));
        space.child(tree).children(note).into_any_element()
    }

    /// Rodapé, igual em todas as ferramentas: o branch e quantos arquivos mudaram. Abre o Source Control.
    fn render_foot(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let d = ds(cx);
        // com projetos lado a lado, de qual deles
        let several = self.files.roots.len() > 1;
        let name = self.files.roots.iter().find(|(r, _)| several && *r == self.files.root).map(|(_, n)| n.clone());
        let el = self.render_branch(name, cx);
        div()
            .h_flex()
            .flex_none()
            .items_center()
            .h(px(FOOT))
            .px(px(10.))
            .bg(d.surface_side)
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(d.text_secondary)
            // só a linha de cima, que o painel já tem contorno
            .relative()
            .child(d.top_line())
            .children(el)
            .when(self.files.changes.no_git(), |s| s.child(div().px(px(6.)).child("No Git repository")))
    }

    /// Linha de cima: as ferramentas e, no canto, esconder. Só a aberta tem o nome escrito.
    fn render_panel_head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let d = ds(cx);
        let tools: Vec<_> = TOOLS
            .into_iter()
            .map(|(tool, name, glyph)| {
                let on = self.files.tool == tool;
                let hover = d.hover;
                let id = SharedString::from(format!("tool-{name}"));
                // o nome cresce e some no lugar, e os vizinhos deslizam junto
                let t = self.fx.slide(&id, on).unwrap_or(0.);
                let wide = self.files.tools_wide.borrow().get(name).copied();
                let sizes = self.files.tools_wide.clone();
                let measure = canvas(
                    move |bounds, _, _| {
                        sizes.borrow_mut().insert(name, f32::from(bounds.size.width));
                    },
                    |_, _, _, _| {},
                );
                let label = div()
                    .flex()
                    .min_w_0()
                    .overflow_hidden()
                    .opacity(t)
                    .when(t < 1. || wide.is_some(), |s| s.w(px(wide.unwrap_or(0.) * t)))
                    .child(div().relative().flex_none().pl(px(6.)).whitespace_nowrap().child(name).child(measure.absolute().inset_0()));
                let el = div()
                    .id(ElementId::Name(id.clone()))
                    .relative()
                    .h_flex()
                    .min_w_0()
                    .items_center()
                    .justify_center()
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(8.))
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(d.text_primary)
                    .cursor_pointer()
                    .bg(hover.opacity(t))
                    .hover(move |s| s.bg(hover))
                    .child(icon(glyph, 15., if on { d.icon_active } else { d.text_secondary }))
                    .child(label)
                    .on_click(cx.listener(move |this, _, window, cx| this.pick_tool(tool, window, cx)));
                if on { el.into_any_element() } else { self.tip(el, &id, name, ds::Side::Bottom, cx).into_any_element() }
            })
            .collect();
        div().h_flex().flex_none().items_center().gap(px(4.)).h(px(HEAD)).pl(px(10.)).pr(px(12.)).child(
            // o de esconder fica longe das ferramentas, no canto onde aparece o de mostrar
            div().h_flex().flex_1().min_w_0().items_center().gap(px(4.)).children(tools),
        ).child(self.files_toggle(true, cx))
    }

    /// Os arquivos ou as páginas (`site`) abertos, em cima do que está à vista; rolam para o lado.
    fn render_tabs(&self, site: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let d = ds(cx);
        let pill = |id: ElementId, on: bool| pill(id, on, &d);
        let mut growing = None;
        let tabs = self.files.tabs.iter().filter(|o| o.site() == site).enumerate().map(|(i, o)| {
            let on = [&self.files.shown, &self.files.site][site as usize].as_ref() == Some(&o.path);
            let show = o.path.clone();
            let key = o.path.display().to_string();
            let (path, middle) = (o.path.clone(), o.path.clone());
            let group = SharedString::from(format!("tab-{key}"));
            // a bolinha de não salvo dá lugar ao x quando o mouse passa
            let close = div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(20.))
                .when(o.dirty, |s| {
                    s.child(
                        div()
                            .absolute()
                            .size(px(7.))
                            .rounded_full()
                            .bg(d.text_primary)
                            .group_hover(group.clone(), |s| s.opacity(0.)),
                    )
                })
                .child(tab_cross(&format!("tab-x-{key}"), &group, o.dirty || !on, &d).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_tab(&path, false, cx);
                })));
            let t = self.fx.smooth(&tab_key(&o.path), true, TAB_MS).unwrap_or(1.);
            if on && t < 1. {
                growing = Some(i);
            }
            let el = pill(ElementId::Name(format!("tab-{key}").into()), on)
                .group(group)
                .pl(px(8.))
                .pr(px(4.))
                .gap(px(4.))
                .child(tab_icon(&o.path, site, &d))
                .child(div().max_w(px(160.)).truncate().child(o.name()))
                .child(close)
                .on_click(cx.listener(move |this, _, window, cx| this.show_file(show.clone(), window, cx)))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, _, cx| this.close_tab(&middle, false, cx)),
                );
            zoom(el, &o.path, t, &self.files.tabs_wide)
        });
        let mut tabs: Vec<_> = tabs.collect();
        for Gone { at, path, name, on, .. } in self.files.leaving.iter().filter(|g| g.site == site) {
            if let Some(t) = self.fx.smooth(&tab_key(path), false, TAB_MS) {
                let ghost = pill(ElementId::Name(format!("tab-out-{}", path.display()).into()), *on)
                    .pl(px(8.))
                    .pr(px(4.))
                    .gap(px(4.))
                    .child(tab_icon(path, site, &d))
                    .child(div().max_w(px(160.)).truncate().child(name.clone()))
                    // o x fica até o fim, para a aba não mudar ao começar a sair
                    .child(div().flex().flex_none().items_center().justify_center().size(px(20.)).child(icon("close", 14., d.text_secondary)));
                tabs.insert((*at).min(tabs.len()), zoom(ghost, path, t, &self.files.tabs_wide));
            }
        }
        // a aba nova cresce à vista, mesmo com a linha cheia
        if let Some(i) = growing {
            self.files.tabs_scroll.scroll_to_item(i);
        }
        let more = site.then(|| {
            let more = icon_button("site-new", "plus", true, &d).on_click(cx.listener(|this, _, window, cx| this.open_site(None, window, cx)));
            div().flex_none().child(self.tip(more, "site-new", "New page", ds::Side::Bottom, cx))
        });
        let row = div()
            .id(if site { "site-tabs" } else { "file-tabs" })
            .h_flex()
            .min_w_0()
            .items_center()
            .gap(px(4.))
            .overflow_x_scroll()
            .track_scroll(&self.files.tabs_scroll)
            .children(tabs);
        div().h_flex().flex_none().w_full().items_center().gap(px(4.)).h(px(44.)).px(px(8.)).child(row).children(more)
    }

    /// Botões do arquivo: Save, quando há o que salvar, e a troca entre leitura e edição.
    fn render_file(&self, opened: &Opened, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let d = ds(cx);
        let inside = opened.path.strip_prefix(&self.files.root).unwrap_or(&opened.path).display().to_string();
        let mode = |id: &'static str, label: &'static str, mode: Mode| {
            let on = opened.mode == mode;
            let path = opened.path.clone();
            div()
                .id(id)
                .flex()
                .items_center()
                .h(px(20.))
                .px(px(8.))
                .rounded(px(6.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(if on { d.text_primary } else { d.text_secondary })
                .when(on, |s| s.bg(if d.dark { rgb(0x2e2e2e).into() } else { d.surface }).shadow(d.shadow_selected()))
                .cursor_pointer()
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let Some(o) = this.files.get(&path) else { return };
                    o.mode = mode;
                    if let (Mode::Edit, View::Text(state)) = (mode, &o.view) {
                        state.clone().update(cx, |s, cx| s.focus(window, cx));
                    }
                    cx.notify();
                }))
        };
        let save = opened.path.clone();
        let head = file_head(&inside, &d).flex_none().w_full().pl(px(16.))
            // a aba e o campo já dizem o endereço
            .when(opened.site(), |s| s.h(px(4.)).invisible())
            .when(matches!(opened.view, View::Text(_)), |s| {
            s.when(opened.dirty, |s| {
                s.child(
                    div()
                        .id("file-save")
                        .flex()
                        .flex_none()
                        .items_center()
                        .h(px(24.))
                        .px(px(8.))
                        .rounded(px(8.))
                        .bg(d.action)
                        .hover(|s| s.bg(d.action_hover))
                        .text_size(px(12.))
                        .text_color(d.on_action)
                        .cursor_pointer()
                        .child("Save")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.save_file(&save, window, cx);
                        })),
                )
            })
            .child(
                div()
                    .h_flex()
                    .flex_none()
                    .p(px(2.))
                    .rounded(px(8.))
                    .bg(d.surface_muted)
                    .child(mode("file-read", "Read", Mode::Read))
                    .child(mode("file-edit", "Edit", Mode::Edit))
                    .when(opened.page || opened.markdown, |s| s.child(mode("file-preview", "Preview", Mode::Preview))),
            )
            .children(opened.format.is_some().then(|| {
                let path = opened.path.clone();
                let more = icon_button("file-more", "dots", true, &d).when(opened.formatting, |s| s.opacity(0.5));
                more.mr(px(-6.)).on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| this.open_file_menu(path.clone(), ev.position(), cx)))
            }))
        });
        let strip = |text: String| {
            div()
                .h_flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .mx(px(8.))
                .mb(px(8.))
                .px(px(10.))
                .py(px(8.))
                .rounded(px(10.))
                .bg(d.surface_muted)
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(d.text_primary)
                .child(div().flex_1().min_w(px(140.)).child(text))
        };
        let (mine, theirs) = (opened.path.clone(), opened.path.clone());
        let warning = match (&opened.outside, &opened.error) {
            (Some(disk), _) => Some(
                strip(
                    if disk.is_some() { "This file changed on disk while you were editing." } else { "This file was removed while you were editing." }
                        .into(),
                )
                .child(
                    button("keep-theirs", if disk.is_some() { "Use the new one" } else { "Discard mine" }, None, Variant::Secondary, &d)
                        .on_click(cx.listener(move |this, _, window, cx| this.settle_file(&theirs, false, window, cx))),
                )
                .child(
                    button("keep-mine", "Keep mine", None, Variant::Secondary, &d)
                        .on_click(cx.listener(move |this, _, window, cx| this.settle_file(&mine, true, window, cx))),
                ),
            ),
            (_, Some(error)) => Some(strip(error.clone()).text_color(d.danger_text)),
            _ => None,
        };
        let key = SharedString::from(opened.path.display().to_string());
        let scroll = |inner: AnyElement| {
            div()
                .id(ElementId::Name(format!("file-scroll-{key}").into()))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(16.))
                .pb(px(24.))
                .child(inner)
                .into_any_element()
        };
        let body = match &opened.view {
            View::Loading => div().flex_1().into_any_element(),
            View::Site => self.render_page(opened, window, cx),
            View::Text(_) if opened.page && opened.mode == Mode::Preview => self.render_page(opened, window, cx),
            View::Text(state) if opened.markdown && opened.mode == Mode::Preview && opened.saved.len() <= MAX_MARKDOWN => {
                let text = state.read(cx).value();
                scroll(
                    div()
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .text_color(d.text_primary)
                        .child(media::markdown(ElementId::Name(format!("file-md-{key}").into()), text, cx))
                        .into_any_element(),
                )
            }
            View::Text(state) => div()
                .flex_1()
                .min_h_0()
                .track_focus(&opened.focus)
                .child(
                    Editor::new(state)
                        .readonly(opened.mode != Mode::Edit)
                        .appearance(false)
                        .bordered(false)
                        .h(relative(1.))
                        .text_size(px(12.)),
                )
                .into_any_element(),
            View::Picture(picture, (w, h)) => scroll(
                div()
                    .w_full()
                    .max_w(px(*w))
                    .aspect_ratio(w / h)
                    .child(img(picture.clone()).size_full().rounded(px(8.)).object_fit(ObjectFit::Contain))
                    .into_any_element(),
            ),
            View::Other(why) => {
                let path = opened.path.clone();
                div()
                    .v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .px(px(16.))
                    .text_size(px(13.))
                    .text_color(d.text_secondary)
                    .child(*why)
                    .child(
                        button("file-open", "Open", None, Variant::Secondary, &d)
                            .on_click(move |_, _, cx| cx.open_with_system(&path)),
                    )
                    .into_any_element()
            }
        };
        // a página desliza no ritmo dela (`live::Roll`)
        let live = matches!(opened.view, View::Site) || (opened.page && opened.mode == Mode::Preview);
        let glide = (!live).then(|| self.files.file_wheel.layer());
        div().relative().v_flex().flex_1().min_h_0().children(glide).child(head).children(warning).child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{CHAT, Content, FILE_MIN, Files, MIN, file_height, fit, indent, list, read, write};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn directory_links_are_followed_and_broken_links_are_files() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        fs::create_dir(base.join("src")).unwrap();
        std::os::unix::fs::symlink("src", base.join("link")).unwrap();
        std::os::unix::fs::symlink("missing", base.join("broken")).unwrap();
        let entries = list(base, false);
        assert_eq!(entries.iter().map(|e| (e.name.as_str(), e.dir)).collect::<Vec<_>>(),
            [("link", true), ("src", true), ("broken", false)]);
    }

    #[test]
    #[ignore = "cria 10 mil arquivos temporários para medir a listagem"]
    fn measure_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        for n in 0..10000 { fs::File::create(dir.join(format!("{n}.txt"))).unwrap(); }
        std::os::unix::fs::symlink(".", dir.join("link")).unwrap();
        let start = std::time::Instant::now();
        let entries = list(dir, true);
        assert_eq!(entries.len(), 10001);
        assert!(entries[0].dir);
        eprintln!("list 10000 files + symlink {:?}", start.elapsed());
    }

    #[test]
    fn folders_come_first_and_hidden_files_stay_out() {
        let tmp = tempfile::tempdir().unwrap();
        for name in ["b.txt", "A.txt", ".env"] {
            fs::write(tmp.path().join(name), "").unwrap();
        }
        fs::create_dir_all(tmp.path().join("src/sub")).unwrap();
        fs::write(tmp.path().join("src/main.rs"), "").unwrap();
        let mut files = Files { root: tmp.path().into(), ..Default::default() };
        files.children.insert(tmp.path().into(), list(tmp.path(), false));
        let fx = crate::ds::Fx::default();
        let names = |f: &Files| f.rows(&fx).0.iter().map(|r| format!("{}{}", r.level, r.entry.name)).collect::<Vec<_>>();
        assert_eq!(names(&files), ["0src", "0A.txt", "0b.txt"]);
        let src = tmp.path().join("src");
        files.children.insert(src.clone(), list(&src, false));
        files.expanded.insert(src);
        // no começo da animação ainda não aparece nada de dentro
        assert_eq!(names(&files), ["0src", "0A.txt", "0b.txt"]);
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(names(&files), ["0src", "1sub", "1main.rs", "0A.txt", "0b.txt"]);
        assert_eq!(files.rows(&fx).1, 5. * super::ROW);
    }

    #[test]
    fn hidden_files_show_when_asked_except_git() {
        let tmp = tempfile::tempdir().unwrap();
        for name in ["a.txt", ".env", ".git"] {
            fs::write(tmp.path().join(name), "").unwrap();
        }
        fs::create_dir(tmp.path().join(".github")).unwrap();
        let names = |all| list(tmp.path(), all).into_iter().map(|e| e.name).collect::<Vec<_>>();
        assert_eq!(names(false), ["a.txt"]);
        assert_eq!(names(true), [".github", ".env", "a.txt"]);
    }

    #[test]
    fn each_kind_of_file_has_its_view() {
        let tmp = tempfile::tempdir().unwrap();
        let make = |name: &str, data: &[u8]| {
            let path = tmp.path().join(name);
            fs::write(&path, data).unwrap();
            read(&path)
        };
        assert!(matches!(make("a.rs", "fn é() {}".as_bytes()), Content::Text(_)));
        assert!(matches!(make("a.md", b"# t"), Content::Text(_)));
        assert!(matches!(make("a.bin", &[0, 159, 1]), Content::Other(_)));
        assert!(matches!(make("a.png", b"nada"), Content::Other(_)));
        assert!(matches!(make("a.log", &vec![b'a'; 1024 * 1024 + 1]), Content::Other(_)));
        assert!(matches!(read(&tmp.path().join("sumiu")), Content::Other(_)));
    }

    #[test]
    fn saving_keeps_permissions_links_and_read_only_files() {
        let tmp = tempfile::tempdir().unwrap();
        let (file, link) = (tmp.path().join("a.sh"), tmp.path().join("atalho.sh"));
        fs::write(&file, "um\r\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        write(&link, "dois\r\n").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "dois\r\n");
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o755);
        assert!(link.is_symlink());
        fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
        assert!(write(&file, "tres").is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "dois\r\n");
        // apagado por fora: volta a existir
        write(&tmp.path().join("novo.txt"), "x").unwrap();
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 3);
    }

    #[test]
    fn typing_follows_the_indent_of_the_file() {
        let of = |t: &str| (indent(t).tab_size, indent(t).hard_tabs);
        assert_eq!(of("a:\n  b:\n    c"), (2, false));
        assert_eq!(of("fn a() {\n    b\n}"), (4, false));
        assert_eq!(of("a:\n\tb"), (4, true));
    }

    #[test]
    fn the_file_goes_up_to_the_top() {
        assert_eq!(file_height(0.5, 700.), 350.);
        assert_eq!(file_height(1., 700.), 700.);
        assert_eq!(file_height(0.96, 700.), 700.);
        assert_eq!(file_height(0., 700.), FILE_MIN);
    }

    #[test]
    fn the_chat_keeps_its_room() {
        assert_eq!(fit(360., 1000.), 360.);
        assert_eq!(fit(900., 1000.), 1000. - CHAT);
        assert_eq!(fit(100., 1000.), MIN);
        assert_eq!(fit(500., 300.), MIN);
    }
}
