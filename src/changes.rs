//! O que mudou desde o último commit, e o commit dos arquivos marcados, pelo `git` da máquina.
use crate::ds::{Ds, Variant, button, ds, icon, icon_button};
use crate::empty::{Art, empty};
use crate::{filetype, MelvenApp, files};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::component::diff::{Diff, DiffChangeIndicator, DiffFile, DiffHunkSeparator, DiffMode, DiffState};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

mod sync;
pub use sync::{Menu, Question};

/// O nome no lugar do branch quando o repositório está parado num commit solto.
const NO_BRANCH: &str = "no branch";

/// A pasta não tem Git: em vez da frase solta, a tela vazia (`no_git`).
const NO_GIT: &str = "This folder is not in a Git repository";

/// Acima disso a comparação não é mostrada aqui.
const MAX: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    New,
    Modified,
    Deleted,
    Renamed,
    Conflict,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Change {
    /// a partir da raiz do repositório
    path: String,
    /// nome antigo, quando foi renomeado
    from: Option<String>,
    kind: Kind,
    /// o git ainda não conhece o arquivo
    untracked: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Status {
    top: PathBuf,
    branch: String,
    /// já existe algum commit para comparar
    commits: bool,
    changes: Arc<Vec<Change>>,
    /// a bolinha de cada arquivo e pasta da lista
    marks: HashMap<PathBuf, Kind>,
    sync: sync::Sync,
}

/// A pessoa prefere uma coluna só, em vez do antes e do depois lado a lado. Fica em `panel.json`.
pub static STACKED: AtomicBool = AtomicBool::new(false);

pub fn stacked() -> bool {
    STACKED.load(Ordering::Relaxed)
}

/// Com o painel mais estreito que isto, cada lado ficaria apertado: vira uma coluna.
const WIDE: f32 = 600.;
/// Imagem maior que isto não é aberta aqui.
const MAX_PICTURE: usize = 40 * 1024 * 1024;
/// O maior lado da cópia mostrada.
const SIDE: u32 = 1600;

/// Uma versão de uma imagem.
pub struct Picture {
    image: Arc<Image>,
    /// as medidas de verdade, mesmo quando a cópia mostrada é menor
    size: (u32, u32),
    bytes: usize,
    /// tem partes transparentes
    clear: bool,
}

/// O antes e o depois de uma imagem; falta um dos lados quando ela é nova ou foi apagada.
pub struct Pair {
    before: Option<Picture>,
    after: Option<Picture>,
}

fn is_picture(path: &str) -> bool {
    let ext = Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase());
    ext.is_some_and(|e| ["png", "jpg", "jpeg", "webp"].contains(&e.as_str()))
}

fn picture(bytes: Vec<u8>) -> Option<Picture> {
    let whole = crate::picture::decode(std::io::Cursor::new(&bytes)).ok()?;
    let size = (whole.width(), whole.height());
    let clear = whole.color().has_alpha() && whole.to_rgba8().pixels().any(|p| p[3] < 255);
    let small = if size.0.max(size.1) > SIDE { whole.resize(SIDE, SIDE, image::imageops::FilterType::Triangle) } else { whole };
    let png = crate::picture::png(&small).ok()?;
    Some(Picture { image: Arc::new(Image::from_bytes(ImageFormat::Png, png)), size, bytes: bytes.len(), clear })
}

/// A última imagem comparada: a lista é relida a cada 2 segundos, e abrir tudo de novo custa.
type Seen = Option<(String, Arc<Pair>)>;
static SEEN: Mutex<Seen> = Mutex::new(None);

/// As duas versões de uma imagem: a do último commit e a do disco. Só lê.
fn pair(status: &Status, change: &Change) -> Result<Arc<Pair>, &'static str> {
    let file = status.top.join(&change.path);
    let meta = file.metadata().ok().filter(|m| m.is_file());
    let old = format!("HEAD:{}", change.from.as_ref().unwrap_or(&change.path));
    let known = status.commits && !change.untracked;
    let blob = known
        .then(|| git(&status.top).args(["rev-parse", "--verify", "-q", &old]).output().ok())
        .flatten()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    let key = format!("{file:?} {blob:?} {:?}", meta.as_ref().map(|m| (m.len(), m.modified().ok())));
    if let Some((_, pair)) = SEEN.lock().ok().and_then(|s| s.as_ref().filter(|(k, _)| *k == key).cloned()) {
        return Ok(pair);
    }
    if meta.as_ref().is_some_and(|m| m.len() > MAX_PICTURE as u64) {
        return Err("Too large to compare here");
    }
    let before = blob.and_then(|b| git(&status.top).args(["cat-file", "blob", &b]).output().ok()).map(|o| o.stdout);
    if before.as_ref().is_some_and(|b| b.len() > MAX_PICTURE) {
        return Err("Too large to compare here");
    }
    let after = meta.and_then(|_| std::fs::read(&file).ok());
    let broken = "Could not open this image";
    let open = |bytes: Option<Vec<u8>>| bytes.map(|b| picture(b).ok_or(broken)).transpose();
    let pair = Arc::new(Pair { before: open(before)?, after: open(after)? });
    if pair.before.is_none() && pair.after.is_none() {
        return Err(broken);
    }
    if let Ok(mut s) = SEEN.lock() {
        *s = Some((key, pair.clone()));
    }
    Ok(pair)
}

/// A comparação de um arquivo, pronta ou o motivo de não aparecer.
type Patch = Result<String, &'static str>;
/// O arquivo aberto como foi lido: a comparação e, se for uma imagem, as duas versões dela.
type Read = (Change, Patch, Option<Arc<Pair>>);

pub struct Shown {
    change: Change,
    patch: Option<Patch>,
    pair: Option<Arc<Pair>>,
    view: Option<Entity<DiffState>>,
}

#[derive(Default)]
pub struct Changes {
    status: Option<Result<Status, &'static str>>,
    shown: Option<Shown>,
    /// arquivos marcados para o commit
    picked: Arc<BTreeSet<String>>,
    message: Option<Entity<TextareaState>>,
    typing: Option<Subscription>,
    busy: bool,
    /// o que o git respondeu: deu certo (`Ok`) ou o motivo de não ter dado
    answer: Option<Result<String, String>>,
    /// arquivos com edição não salva de que a pessoa já foi avisada
    warned: Vec<String>,
    /// push, pull ou troca de branch em andamento, como aparece no rodapé
    doing: Option<&'static str>,
    /// o Source Control já foi aberto aqui: o servidor é consultado de tempos em tempos
    follow: bool,
    checked: Option<std::time::Instant>,
}

fn git(dir: &Path) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir).args(["-c", "core.quotepath=off", "-c", "core.fsmonitor=false"]);
    // não disputa a trava do repositório com o agente
    c.env("GIT_OPTIONAL_LOCKS", "0").stdin(Stdio::null());
    c
}

/// O que a configuração que veio dentro da pasta define: (nome, valor). `None` se não deu para ler.
fn own_config(root: &Path) -> Option<Vec<(String, String)>> {
    let o = git(root).args(["config", "--includes", "--show-scope", "-z", "--list"]).output().ok().filter(|o| o.status.success())?;
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    let mut parts = text.split('\0');
    let mut all = vec![];
    while let (Some(scope), Some(entry)) = (parts.next(), parts.next()) {
        if scope == "local" || scope == "worktree" {
            let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
            all.push((key.into(), value.into()));
        }
    }
    // todo repositório tem alguma; sem nenhuma, a pasta não é um
    (!all.is_empty()).then_some(all)
}

/// O git só para olhar a pasta, sem rodar os programas (filtros) que a configuração dela mandar.
/// Uma pasta baixada pronta pode trazer isso, e basta abri-la para o app ler as mudanças.
fn look(root: &Path) -> Command {
    let mut c = git(root);
    let mut n = std::env::var("GIT_CONFIG_COUNT").ok().and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
    for (key, value) in own_config(root).unwrap_or_default() {
        let low = key.to_lowercase();
        let program = low.starts_with("filter.") && [".clean", ".smudge", ".process"].iter().any(|e| low.ends_with(e));
        // o Git LFS é o filtro de sempre, e é o programa da máquina
        let lfs = ["git-lfs clean -- %f", "git-lfs smudge -- %f", "git-lfs filter-process"].contains(&value.as_str());
        let must = low.starts_with("filter.") && low.ends_with(".required");
        if (program && !lfs) || must {
            // pelo ambiente, e não por `-c`: o nome do filtro pode ter um `=`
            c.env(format!("GIT_CONFIG_KEY_{n}"), &key).env(format!("GIT_CONFIG_VALUE_{n}"), if must { "false" } else { "" });
            n += 1;
        }
    }
    if n > 0 {
        c.env("GIT_CONFIG_COUNT", n.to_string());
    }
    c
}

fn parse(out: &str) -> Vec<Change> {
    let mut parts = out.split('\0');
    let mut changes = vec![];
    while let Some(part) = parts.next() {
        let (Some(code), Some(path)) = (part.get(..2), part.get(3..)) else { continue };
        let moved = code.contains(['R', 'C']);
        let from = if moved { parts.next().map(String::from) } else { None };
        let kind = match code {
            "??" => Kind::New,
            "DD" | "AA" => Kind::Conflict,
            c if c.contains('U') => Kind::Conflict,
            _ if moved => Kind::Renamed,
            c if c.contains('D') => Kind::Deleted,
            c if c.contains('A') => Kind::New,
            _ => Kind::Modified,
        };
        changes.push(Change { path: path.into(), from, kind, untracked: code == "??" });
    }
    changes.sort_by_cached_key(|c| c.path.to_lowercase());
    changes
}

fn status(root: &Path) -> Result<Status, &'static str> {
    let top = git(root).args(["rev-parse", "--show-toplevel"]).output().map_err(|_| "Git is not installed")?;
    if !top.status.success() {
        return Err(NO_GIT);
    }
    let top = PathBuf::from(String::from_utf8_lossy(&top.stdout).trim_end_matches('\n'));
    let commits = git(root).args(["rev-parse", "--verify", "-q", "HEAD"]).output().is_ok_and(|o| o.status.success());
    let branch = git(root).args(["symbolic-ref", "--short", "-q", "HEAD"]).output().ok();
    let branch = branch.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|b| !b.is_empty());
    let branch = branch.unwrap_or(NO_BRANCH.into());
    let out = look(root)
        // dentro de um submódulo valeria a configuração dele, que o `look` não alcança
        .args(["status", "--porcelain=v1", "-z", "--untracked-files=all", "--ignore-submodules=dirty", "--", "."])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .ok_or("Could not read the changes")?;
    let changes = parse(&String::from_utf8_lossy(&out.stdout));
    let marks = marks(root, &top, &changes);
    let sync = if commits { sync::read(root, &branch) } else { Default::default() };
    Ok(Status { top, branch, commits, changes: Arc::new(changes), marks, sync })
}

/// O que mais pede atenção vence, quando uma pasta tem mais de um tipo de mudança.
fn weight(kind: Kind) -> u8 {
    match kind {
        Kind::New => 0,
        Kind::Renamed => 1,
        Kind::Modified => 2,
        Kind::Deleted => 3,
        Kind::Conflict => 4,
    }
}

/// Os caminhos como a lista os conhece (a partir de `root`), com as pastas acima de cada mudança.
fn marks(root: &Path, top: &Path, changes: &[Change]) -> HashMap<PathBuf, Kind> {
    // o git responde sem atalhos (links) no caminho
    let real = root.canonicalize().unwrap_or(root.into());
    let mut all: HashMap<PathBuf, Kind> = HashMap::new();
    for c in changes {
        let full = top.join(&c.path);
        let Ok(inside) = full.strip_prefix(&real) else { continue };
        for part in inside.ancestors().filter(|p| !p.as_os_str().is_empty()) {
            let kind = all.entry(root.join(part)).or_insert(c.kind);
            if weight(c.kind) > weight(*kind) {
                *kind = c.kind;
            }
        }
    }
    all
}

fn patch(status: &Status, change: &Change) -> Patch {
    let mut c = look(&status.top);
    c.args(["diff", "--no-color", "--no-ext-diff", "--no-textconv", "--ignore-submodules=dirty"]);
    // fora do git (ou sem commit nenhum), o arquivo inteiro é novo
    if change.untracked || !status.commits {
        c.args(["--no-index", "--", "/dev/null"]).arg(&change.path);
    } else {
        c.args(["-M", "HEAD", "--"]).args(&change.from).arg(&change.path);
    }
    let out = c.output().map_err(|_| "Could not compare this file")?;
    if out.stdout.len() > MAX {
        return Err("Too large to compare here");
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    // sem isto apareceria a frase do git, como se fosse o conteúdo
    if text.lines().any(|l| l.starts_with("Binary files ")) && !text.contains("\n@@ ") {
        return Err("This is a binary file: there is no text to compare");
    }
    if text.trim().is_empty() { Err("Nothing to compare in this file") } else { Ok(text) }
}

/// Grava só os arquivos pedidos, como estão no disco; o que mais estiver preparado no git fica como está.
fn commit(status: &Status, picked: &BTreeSet<String>, message: &str) -> Result<String, String> {
    let run = |args: &[&str], paths: &[&str], input: &str| -> Result<String, String> {
        let mut child = git(&status.top)
            .arg("--literal-pathspecs")
            .args(args)
            .arg("--")
            .args(paths)
            // nada aqui pode parar para perguntar: não há terminal
            .envs([("GIT_EDITOR", "true"), ("GIT_TERMINAL_PROMPT", "0")])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = std::io::Write::write_all(&mut stdin, input.as_bytes());
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if out.status.success() {
            return Ok(String::from_utf8_lossy(&out.stdout).trim().to_string());
        }
        let text = if out.stderr.trim_ascii().is_empty() { &out.stdout } else { &out.stderr };
        let text = String::from_utf8_lossy(text).trim().to_string();
        // o fim é o que explica (um hook pode escrever muito antes)
        let skip = text.chars().count().saturating_sub(500);
        Err(if text.is_empty() { "Git refused the commit".into() } else { text.chars().skip(skip).collect() })
    };
    let chosen: Vec<&Change> = status.changes.iter().filter(|c| picked.contains(&c.path)).collect();
    if chosen.is_empty() {
        return Err("These files have no changes anymore".into());
    }
    let new: Vec<&str> = chosen.iter().filter(|c| c.untracked).map(|c| c.path.as_str()).collect();
    if !new.is_empty() {
        run(&["add"], &new, "")?;
    }
    let paths: Vec<&str> = chosen.iter().flat_map(|c| std::iter::once(&c.path).chain(&c.from)).map(String::as_str).collect();
    let done = run(&["commit", "-q", "--only", "-F", "-"], &paths, message);
    if done.is_err() && !new.is_empty() {
        // não deu: os novos voltam a ser desconhecidos do git, como antes
        let _ = run(&["rm", "--cached", "-q", "-f"], &new, "");
    }
    done?;
    let files = if chosen.len() == 1 { "1 file".to_string() } else { format!("{} files", chosen.len()) };
    Ok(format!("Committed {files} to {}", status.branch))
}

/// Lê a lista e, se houver um arquivo aberto, a comparação dele.
pub fn load(root: &Path, shown: Option<Change>) -> (Result<Status, &'static str>, Option<Read>) {
    let status = status(root);
    let shown = match (&status, shown) {
        (Ok(s), Some(old)) => {
            // o mesmo arquivo pode ter mudado de situação (novo → no git)
            let now = s.changes.iter().find(|c| c.path == old.path).cloned();
            let (patch, pair) = match &now {
                None => (Err("No changes in this file anymore"), None),
                Some(c) if is_picture(&c.path) => match pair(s, c) {
                    Ok(pair) => (Ok(String::new()), Some(pair)),
                    Err(why) => (Err(why), None),
                },
                Some(c) => (patch(s, c), None),
            };
            Some((now.unwrap_or(old), patch, pair))
        }
        _ => None,
    };
    (status, shown)
}

fn mark(kind: Kind, d: &Ds) -> (&'static str, Hsla) {
    let green: Hsla = if d.dark { rgb(0x4ade80) } else { rgb(0x15803d) }.into();
    match kind {
        Kind::New => ("A", green),
        Kind::Modified => ("M", d.warning),
        Kind::Deleted => ("D", d.danger_text),
        Kind::Renamed => ("R", d.text_secondary),
        Kind::Conflict => ("!", d.danger_text),
    }
}

/// Caixinha de seleção (`half` = só alguns).
fn check(id: impl Into<ElementId>, on: bool, half: bool, d: &Ds) -> Stateful<Div> {
    let line = d.icon_default;
    let filled = on || half;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        // área de clique maior que o desenho
        .size(px(24.))
        .cursor_pointer()
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(16.))
                .rounded(px(5.))
                .border_1()
                .border_color(if filled { d.action } else { line.opacity(0.5) })
                .when(filled, |s| s.bg(d.action))
                .when(!filled, |s| s.hover(move |s| s.border_color(line)))
                .when(on, |s| s.child(icon("check", 12., d.on_action)))
                .when(half && !on, |s| s.child(div().w(px(8.)).h(px(2.)).rounded(px(1.)).bg(d.on_action))),
        )
}

impl Changes {
    /// O cursor está na mensagem do commit.
    pub fn writing(&self, window: &Window, cx: &App) -> bool {
        self.message.as_ref().is_some_and(|m| m.focus_handle(cx).is_focused(window))
    }

    fn list(&self) -> &[Change] {
        match &self.status {
            Some(Ok(s)) => &s.changes,
            _ => &[],
        }
    }

    /// A cor da bolinha na lista de arquivos: as mesmas do Changes, com o renomeado como modificado.
    pub fn dot(&self, path: &Path, d: &Ds) -> Option<Hsla> {
        let Some(Ok(status)) = &self.status else { return None };
        let kind = *status.marks.get(path)?;
        Some(mark(if kind == Kind::Renamed { Kind::Modified } else { kind }, d).1)
    }

    /// A pasta não usa o Git.
    pub fn no_git(&self) -> bool {
        matches!(self.status, Some(Err(NO_GIT)))
    }

    pub fn asked(&self) -> Option<Change> {
        self.shown.as_ref().map(|s| s.change.clone())
    }

    /// Guarda o que foi lido; devolve se algo mudou na tela.
    pub fn apply(
        &mut self,
        (status, shown): (Result<Status, &'static str>, Option<Read>),
        cx: &mut Context<MelvenApp>,
    ) -> bool {
        let mut new = self.status.as_ref() != Some(&status);
        if new && !self.picked.is_empty() && let Ok(s) = &status {
            let paths: std::collections::HashSet<_> = s.changes.iter().map(|c| &c.path).collect();
            Arc::make_mut(&mut self.picked).retain(|p| paths.contains(p));
        }
        self.status = Some(status);
        if let (Some(at), Some((change, patch, pair))) = (&mut self.shown, shown)
            && at.change.path == change.path
        {
            at.change = change;
            let same = match (&at.pair, &pair) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (a, b) => a.is_none() && b.is_none(),
            };
            new |= !same;
            let text = pair.is_none();
            at.pair = pair;
            if at.patch.as_ref() != Some(&patch) {
                new = true;
                let files = patch.as_ref().ok().filter(|_| text).map(|p| DiffFile::parse(p));
                at.patch = Some(match files {
                    Some(Err(_)) => Err("Could not show this comparison"),
                    _ => patch,
                });
                match (files, &at.view) {
                    (Some(Ok(files)), Some(view)) => view.update(cx, |v, cx| v.set_files(files, cx)),
                    (Some(Ok(files)), None) => at.view = Some(cx.new(|cx| DiffState::new(files, cx))),
                    _ => at.view = None,
                }
            }
        }
        new
    }
}

/// O quadriculado que mostra onde a imagem é transparente.
fn checkers(d: &Ds) -> impl IntoElement + use<> {
    let (a, b) = if d.dark { (rgb(0x2a2a2a), rgb(0x1f1f1f)) } else { (rgb(0xffffff), rgb(0xe6e6e6)) };
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            window.paint_quad(fill(bounds, a));
            let side = 10.;
            let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            for j in 0..(h / side).ceil() as usize {
                for i in (j % 2..(w / side).ceil() as usize).step_by(2) {
                    let (x, y) = (i as f32 * side, j as f32 * side);
                    let part = size(px(side.min(w - x)), px(side.min(h - y)));
                    window.paint_quad(fill(Bounds::new(bounds.origin + point(px(x), px(y)), part), b));
                }
            }
        },
    )
    .absolute()
    .size_full()
}

fn weigh(bytes: usize) -> String {
    match bytes as f32 / 1024. {
        k if k < 1. => format!("{bytes} B"),
        k if k < 1024. => format!("{k:.0} KB"),
        k => format!("{:.1} MB", k / 1024.),
    }
}

/// O antes e o depois de uma imagem, na mesma escala: a maior das duas cabe no lugar dela.
fn pictures(pair: &Arc<Pair>, split: bool, d: &Ds) -> AnyElement {
    let sides = [("Before", &pair.before), ("After", &pair.after)];
    let most = sides.iter().filter_map(|(_, p)| p.as_ref()).fold((1, 1), |m, p| (m.0.max(p.size.0), m.1.max(p.size.1)));
    let mut all = div().flex_1().min_h_0().flex().gap(px(12.)).px(px(16.)).pb(px(16.)).pt(px(4.)).when(!split, |s| s.flex_col());
    for (name, p) in sides.into_iter().filter_map(|(n, p)| Some((n, p.as_ref()?))) {
        let (image, own, clear, back) = (p.image.clone(), p.size, p.clear, *d);
        let stage = div().relative().flex_1().min_h_0().w_full().child(
            // o tamanho depende do lugar que sobrou, que só se sabe na hora de desenhar
            canvas(
                move |bounds, window, cx| {
                    let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                    let k = (w / most.0 as f32).min(h / most.1 as f32).min(1.);
                    let (iw, ih) = ((own.0 as f32 * k).max(1.), (own.1 as f32 * k).max(1.));
                    let mut el = div()
                        .relative()
                        .w(px(iw))
                        .h(px(ih))
                        .when(clear, |s| s.child(checkers(&back)))
                        .child(img(image).absolute().size_full().object_fit(ObjectFit::Fill))
                        .into_any_element();
                    // à esquerda e no alto, logo abaixo do nome
                    let at = bounds.origin;
                    el.prepaint_as_root(at, size(AvailableSpace::Definite(px(iw)), AvailableSpace::Definite(px(ih))), window, cx);
                    el
                },
                |_, mut el, window, cx| el.paint(window, cx),
            )
            .absolute()
            .size_full(),
        );
        all = all.child(
            div()
                .v_flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .gap(px(8.))
                .child(
                    div()
                        .h_flex()
                        .flex_none()
                        .gap(px(8.))
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .child(div().text_color(d.text_primary).child(name))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(d.text_secondary)
                                .child(format!("{} × {} · {}", own.0, own.1, weigh(p.bytes))),
                        ),
                )
                .child(stage),
        );
    }
    all.into_any_element()
}

fn note(text: impl Into<SharedString>, d: &Ds) -> AnyElement {
    div()
        .px(px(16.))
        .py(px(8.))
        .text_size(px(13.))
        .line_height(px(18.))
        .text_color(d.text_secondary)
        .child(text.into())
        .into_any_element()
}

impl MelvenApp {
    /// Cria o campo da mensagem na primeira vez que a tela abre.
    pub(crate) fn prepare_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.changes.message.is_some() {
            return;
        }
        let message = cx.new(|cx| TextareaState::new(window, cx).placeholder("Commit message").auto_grow(1, 6));
        let typing = cx.subscribe_in(&message, window, |this, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::PressEnter { secondary: true, .. } => this.commit_picked(window, cx),
            InputEvent::Change => {
                this.files.changes.answer = None;
                cx.notify();
            }
            _ => {}
        });
        self.files.changes.message = Some(message);
        self.files.changes.typing = Some(typing);
    }

    fn commit_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let changes = &self.files.changes;
        let (Some(Ok(status)), Some(message)) = (&changes.status, &changes.message) else { return };
        let (status, picked, field) = (status.clone(), changes.picked.clone(), message.clone());
        let text = field.read(cx).value().to_string();
        if changes.busy || changes.doing.is_some() || picked.is_empty() || text.trim().is_empty() {
            return;
        }
        // o commit pega o que está no disco: avisa uma vez se há algo escrito e não salvo
        let unsaved: Vec<String> = picked.iter().filter(|p| self.files.is_dirty(&status.top.join(p))).cloned().collect();
        let changes = &mut self.files.changes;
        if !unsaved.is_empty() && changes.warned != unsaved {
            changes.answer = Some(Err(format!(
                "Not saved yet: {}. Save first, or press Commit again to use what is on disk.",
                unsaved.join(", ")
            )));
            changes.warned = unsaved;
            cx.notify();
            return;
        }
        changes.warned.clear();
        changes.answer = None;
        changes.busy = true;
        cx.notify();
        let root = self.files.root().to_path_buf();
        cx.spawn_in(window, async move |this, cx| {
            let job = (status, picked.clone(), text.clone());
            let done = smol::unblock(move || commit(&job.0, &job.1, &job.2)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                // o workspace pode ter sido trocado enquanto o git trabalhava
                let Some(changes) = this.files.changes_of(&root) else { return };
                changes.busy = false;
                if done.is_ok() {
                    Arc::make_mut(&mut changes.picked).retain(|p| !picked.contains(p));
                    if field.read(cx).value().as_ref() == text {
                        field.update(cx, |f, cx| f.set_value("", window, cx));
                    }
                }
                changes.answer = Some(done);
                if this.files.root() == root {
                    this.watch_files(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Mensagem e botão, embaixo da lista; o branch está no rodapé do painel.
    fn render_commit(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let d = ds(cx);
        let changes = &self.files.changes;
        let count = changes.picked.len();
        let text = changes.message.as_ref().is_some_and(|m| !m.read(cx).value().trim().is_empty());
        let ready = count > 0 && text && !changes.busy;
        let label = match (changes.busy, count) {
            (true, _) => "Committing…".to_string(),
            (_, 0) => "Commit".into(),
            (_, n) => format!("Commit {n}"),
        };
        let answer = changes.answer.as_ref().map(|a| {
            let (text, color) = match a {
                Ok(text) => (text, d.text_secondary),
                Err(text) => (text, d.danger_text),
            };
            div()
                .id("commit-answer")
                .max_h(px(120.))
                .overflow_y_scroll()
                .px(px(6.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(color)
                .child(text.clone())
        });
        let field = (!changes.list().is_empty()).then(|| {
            div()
                .v_flex()
                .p(px(8.))
                .rounded(px(14.))
                .bg(d.surface_raised)
                .shadow(d.shadow_surface())
                .children(changes.message.as_ref().map(|m| {
                    Textarea::new(m)
                        .appearance(false)
                        .with_size(gpui_kit::component::Size::XSmall)
                        .px(px(4.))
                        .text_size(px(13.))
                        .line_height(px(20.))
                }))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(6.))
                        .mt(px(8.))
                        .justify_end()
                        .child(
                            button("commit", label, None, if ready { Variant::Primary } else { Variant::Secondary }, &d)
                                .h(px(28.))
                                .rounded(px(8.))
                                .text_size(px(13.))
                                .when(!ready, |s| s.opacity(0.5).cursor_default())
                                .on_click(cx.listener(|this, _, window, cx| this.commit_picked(window, cx))),
                        ),
                )
        });
        div().v_flex().flex_none().gap(px(8.)).px(px(8.)).pt(px(8.)).pb(px(10.)).children(answer).children(field)
    }

    pub(crate) fn render_changes(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        let changes = &self.files.changes;
        if let Some(shown) = &changes.shown {
            let back = icon_button("change-back", "back", true, &d).on_click(cx.listener(|this, _, _, cx| {
                this.files.changes.shown = None;
                cx.notify();
            }));
            // novo ou apagado só tem um lado: não há o que pôr ao lado
            let two = match &shown.pair {
                Some(p) => p.before.is_some() && p.after.is_some(),
                None => shown.view.is_some() && !matches!(shown.change.kind, Kind::New | Kind::Deleted),
            };
            let split = two && !stacked() && width >= WIDE;
            let toggle = two.then(|| {
                let tip = match (stacked(), width >= WIDE) {
                    (false, false) => "Panel too narrow to split",
                    (false, true) => "Show in one column",
                    (true, _) => "Show side by side",
                };
                let el = icon_button("change-split", if stacked() { "columns" } else { "list" }, true, &d).on_click(cx.listener(
                    |this, _, _, cx| {
                        STACKED.fetch_xor(true, Ordering::Relaxed);
                        this.save_panel();
                        cx.notify();
                    },
                ));
                div().flex_none().child(self.tip(el, "change-split", tip, crate::ds::Side::Bottom, cx))
            });
            let head = files::file_head(&shown.change.path, &d)
                // antes da situação: encostada na borda da janela, a dica dele saía cortada
                .children(toggle)
                .child(div().flex_none().text_size(px(12.)).text_color(mark(shown.change.kind, &d).1).child(
                    match shown.change.kind {
                        Kind::New => "New",
                        Kind::Modified => "Modified",
                        Kind::Deleted => "Deleted",
                        Kind::Renamed => "Renamed",
                        Kind::Conflict => "Conflict",
                    },
                ));
            if let Some(view) = &shown.view {
                let mode = if split { DiffMode::Split } else { DiffMode::Unified };
                if view.read(cx).mode() != mode {
                    view.update(cx, |v, cx| v.set_mode(mode, cx));
                }
            }
            let body = match (&shown.patch, &shown.view) {
                _ if shown.pair.is_some() => shown.pair.as_ref().map_or(div().into_any_element(), |p| pictures(p, split, &d)),
                (Some(Ok(_)), Some(view)) => div()
                    .flex_1()
                    .min_h_0()
                    .child(
                        Diff::new(view)
                            .header_visible(false)
                            .hunk_separator(DiffHunkSeparator::Simple)
                            .change_indicator(DiffChangeIndicator::Signs)
                            .size_full()
                            .bg(d.surface_side)
                            .border_0()
                            .rounded(px(0.))
                            .text_size(px(12.)),
                    )
                    .into_any_element(),
                (Some(Err(why)), _) => note(*why, &d),
                _ => div().flex_1().into_any_element(),
            };
            return div()
                .v_flex()
                .flex_1()
                .min_h_0()
                .child(div().h_flex().flex_none().items_center().pl(px(8.)).child(back).child(head))
                .child(body)
                .into_any_element();
        }
        let status = match &changes.status {
            None => return div().flex_1().into_any_element(),
            Some(Err(why)) if *why == NO_GIT => {
                let text = "Once this folder uses Git, what you and your agents change shows up here.";
                let t = self.fx.show("no-git", true, 260).unwrap_or(1.);
                let start = self.files.changes.can_start(self.files.root()).then(|| {
                    let label = if changes.doing.is_some() { "Starting…" } else { "Start Git" };
                    div().flex_none().mt(px(16.)).child(
                        button("git-start", label, None, Variant::Primary, &d)
                            .on_click(cx.listener(|this, _, window, cx| this.start_git(window, cx))),
                    )
                });
                return empty(Art::Git, "No Git repository yet", text, false, &d).children(start).opacity(t).into_any_element();
            }
            Some(Err(why)) => return note(*why, &d),
            Some(Ok(s)) if s.changes.is_empty() && !s.sync.log.is_empty() => {
                let log = self.render_log(&s.sync.log, &d);
                return div().v_flex().flex_1().min_h_0().child(log).child(self.render_commit(cx)).into_any_element();
            }
            Some(Ok(s)) if s.changes.is_empty() => {
                let text = "What you and your agents change after the last commit shows up here.";
                let t = self.fx.show("no-changes", true, 260).unwrap_or(1.);
                return div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(empty(Art::Nap, "Everything is committed", text, false, &d).opacity(t))
                    .child(self.render_commit(cx))
                    .into_any_element();
            }
            Some(Ok(s)) => s,
        };
        let rows = status.changes.clone();
        let picked = changes.picked.clone();
        let all = picked.len() == rows.len();
        let every = check("check-all", all, !picked.is_empty(), &d).on_click(cx.listener(move |this, _, _, cx| {
            let changes = &mut this.files.changes;
            changes.picked = Arc::new(if all { BTreeSet::new() } else { changes.list().iter().map(|c| c.path.clone()).collect() });
            changes.answer = None;
            cx.notify();
        }));
        let me = cx.weak_entity();
        let count = match rows.len() {
            1 => "1 changed file".to_string(),
            n => format!("{n} changed files"),
        };
        let count = if status.commits { count } else { format!("{count} (no commits yet)") };
        let head = div()
            .h_flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(36.))
            .pl(px(12.))
            .child(every)
            .child(div().text_size(px(13.)).line_height(px(18.)).text_color(d.text_secondary).child(count));
        let (raised, ink, ring) = (d.surface_raised, d.text_primary, d.shadow_selected());
        let list = uniform_list("changes-list", rows.len(), move |range, _, _| {
            range
                .map(|i| {
                    let change = rows[i].clone();
                    let (dir, name) = change.path.rsplit_once('/').unwrap_or(("", &change.path));
                    let (dir, name) = (dir.to_string(), name.to_string());
                    let (letter, color) = mark(change.kind, &d);
                    let (me, hover) = (me.clone(), d.hover);
                    let (undo_me, undo) = (me.clone(), change.clone());
                    let row = SharedString::from(format!("change-row-{i}"));
                    let (mark_me, path, on) = (me.clone(), change.path.clone(), picked.contains(&change.path));
                    div().w_full().px(px(8.)).child(
                        div()
                            .id(("change", i))
                            .group(row.clone())
                            .h_flex()
                            .items_center()
                            .gap(px(8.))
                            .h(px(28.))
                            .pl(px(4.))
                            .pr(px(8.))
                            .rounded(px(8.))
                            .text_size(px(13.))
                            .line_height(px(20.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .child(check(("check", i), on, false, &d).on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let _ = mark_me.update(cx, |this, cx| {
                                    let changes = &mut this.files.changes;
                                    let picked = Arc::make_mut(&mut changes.picked);
                                    if !picked.remove(&path) {
                                        picked.insert(path.clone());
                                    }
                                    changes.answer = None;
                                    cx.notify();
                                });
                            }))
                            .child(filetype::icon(&change.path, false, false, d.dark))
                            .child(
                                div()
                                    .flex_none()
                                    .max_w(relative(0.6))
                                    .truncate()
                                    .text_color(d.text_primary)
                                    .when(change.kind == Kind::Deleted, |s| s.line_through())
                                    .child(name),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(d.text_secondary)
                                    .child(dir),
                            )
                            .child(
                                div()
                                    .id(("change-undo", i))
                                    .flex_none()
                                    .px(px(8.))
                                    .rounded(px(6.))
                                    .bg(raised)
                                    .shadow(ring.clone())
                                    .text_size(px(12.))
                                    .text_color(ink)
                                    // só com o mouse na linha
                                    .invisible()
                                    .group_hover(row, |s| s.visible())
                                    .child("Discard")
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        let _ = undo_me.update(cx, |this, cx| {
                                            this.files.ask_git(Question::Discard(undo.clone()));
                                            cx.notify();
                                        });
                                    }),
                            )
                            .child(div().flex_none().text_size(px(12.)).text_color(color).child(letter))
                            .on_click(move |_, window, cx| {
                                let change = change.clone();
                                let _ = me.update(cx, |this, cx| {
                                    this.files.changes.shown = Some(Shown { change, patch: None, pair: None, view: None });
                                    this.watch_files(window, cx);
                                    cx.notify();
                                });
                            }),
                    )
                })
                .collect()
        })
        .flex_1()
        .min_h_0()
        .pb(px(12.));
        div().v_flex().flex_1().min_h_0().child(head).child(list).child(self.render_commit(cx)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, commit, git, load};
    use gpui_kit::component::diff::DiffFile;
    use std::fs;

    #[test]
    #[ignore = "mede o custo de 10 mil linhas de alterações"]
    fn measure_changes() {
        use std::sync::Arc;
        use std::time::Instant;
        let raw = (0..10000).map(|i| format!(" M src/{i}.rs\0")).collect::<String>();
        let rows = Arc::new(super::parse(&raw));
        let picked = Arc::new(rows.iter().map(|c| c.path.clone()).collect::<std::collections::BTreeSet<_>>());
        let start = Instant::now();
        for _ in 0..50 {
            std::hint::black_box((rows.as_ref().clone(), picked.as_ref().clone()));
        }
        let copied = start.elapsed();
        let start = Instant::now();
        for _ in 0..50 { std::hint::black_box((rows.clone(), picked.clone())); }
        eprintln!("10000 changes and selections x 50: copied {copied:?}, shared {:?}", start.elapsed());
        assert_eq!(rows.len(), 10000);
    }

    #[test]
    fn looking_at_a_folder_runs_none_of_its_programs() {
        let tmp = tempfile::tempdir().unwrap();
        let (top, ran) = (tmp.path().join("r"), tmp.path().join("ran"));
        let run = |dir: &std::path::Path, args: &[&str]| {
            assert!(super::git(dir).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "protocol.file.allow=always"]).args(args).status().unwrap().success());
        };
        let (one, sub) = (top.display().to_string(), tmp.path().join("s"));
        for dir in [&top, &sub] {
            run(tmp.path(), &["init", "-q", &dir.display().to_string()]);
            std::fs::write(dir.join("a.txt"), "a\n").unwrap();
            std::fs::write(dir.join(".gitattributes"), "*.txt filter=a=b\n").unwrap();
            run(dir, &["add", "."]);
            run(dir, &["commit", "-qm", "x"]);
        }
        run(&top, &["submodule", "--quiet", "add", &sub.display().to_string(), "s"]);
        run(&top, &["commit", "-qm", "s"]);
        let touch = format!("touch '{}'; cat", ran.display());
        for dir in [top.clone(), top.join("s")] {
            let extra = tmp.path().join("extra");
            std::fs::write(&extra, format!("[filter \"a=b\"]\n\tclean = \"{touch}\"\n\trequired = true\n")).unwrap();
            run(&dir, &["config", "include.path", &extra.display().to_string()]);
            std::fs::write(dir.join("a.txt"), "b\n").unwrap();
        }
        let (status, _) = super::load(std::path::Path::new(&one), None);
        let status = status.unwrap();
        let names: Vec<_> = status.changes.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(names, ["a.txt"]);
        assert!(super::patch(&status, &status.changes[0]).unwrap().contains("+b"));
        assert!(!ran.exists());
        // o exemplo é de verdade: o git comum roda o programa
        run(&top, &["status", "--porcelain"]);
        assert!(ran.exists());
    }

    #[test]
    fn folders_show_what_changed_inside() {
        let tmp = tempfile::tempdir().unwrap();
        let top = tmp.path();
        let run = |args: &[&str]| {
            assert!(git(top).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).status().unwrap().success());
        };
        run(&["init", "-q"]);
        fs::create_dir_all(top.join("app/a/b")).unwrap();
        fs::create_dir(top.join("app/quieta")).unwrap();
        for name in ["fora.rs", "app/a/b/muda.rs", "app/a/some.rs", "app/quieta/igual.rs"] {
            fs::write(top.join(name), name).unwrap();
        }
        run(&["add", "."]);
        run(&["commit", "-qm", "um"]);
        fs::write(top.join("fora.rs"), "x").unwrap();
        fs::write(top.join("app/a/b/muda.rs"), "x").unwrap();
        fs::write(top.join("app/a/b/novo.rs"), "x").unwrap();
        // o workspace pode ser uma pasta do repositório, aberta por um atalho
        let link = tmp.path().join(".git/atalho");
        std::os::unix::fs::symlink(top.join("app"), &link).unwrap();
        for root in [top.join("app"), link] {
            let marks = load(&root, None).0.unwrap().marks;
            assert_eq!(marks.get(&root.join("a/b/novo.rs")), Some(&Kind::New));
            assert_eq!(marks.get(&root.join("a/b")), Some(&Kind::Modified));
            assert_eq!(marks.get(&root.join("a")), Some(&Kind::Modified));
            assert_eq!(marks.len(), 4, "{marks:?}");
        }
        fs::remove_file(top.join("app/a/some.rs")).unwrap();
        let root = top.join("app");
        let marks = load(&root, None).0.unwrap().marks;
        assert_eq!(marks.get(&root.join("a")), Some(&Kind::Deleted));
        assert_eq!(marks.get(&root.join("a/b")), Some(&Kind::Modified));
    }

    #[test]
    fn lists_and_compares_every_kind_of_change() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        assert!(load(root, None).0.is_err());
        let run = |args: &[&str]| {
            let out = git(root).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap();
            assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        run(&["init", "-q"]);
        fs::create_dir(root.join("pasta é")).unwrap();
        for name in ["muda.rs", "some.rs", "pasta é/move.rs"] {
            fs::write(root.join(name), format!("// {name}\nfn a() {{}}\nfn b() {{}}\nfn c() {{}}\n")).unwrap();
        }
        // sem nenhum commit, tudo é novo
        let (status, _) = load(root, None);
        let status = status.unwrap();
        assert!(!status.commits && status.changes.len() == 3);
        run(&["add", "."]);
        let first = load(root, None).0.unwrap().changes[0].clone();
        assert!(load(root, Some(first)).1.unwrap().1.unwrap().contains("+fn a()"));
        run(&["commit", "-qm", "um"]);
        assert!(load(root, None).0.unwrap().changes.is_empty());

        fs::write(root.join("muda.rs"), "// muda.rs\nfn a() {}\nfn x() {}\nfn c() {}\n").unwrap();
        fs::remove_file(root.join("some.rs")).unwrap();
        fs::write(root.join("novo arquivo.rs"), "fn n() {}\n").unwrap();
        run(&["mv", "pasta é/move.rs", "moveu.rs"]);
        let changes = load(root, None).0.unwrap().changes;
        let marks = load(root, None).0.unwrap().marks;
        assert_eq!(marks.get(&root.join("muda.rs")), Some(&Kind::Modified));
        assert_eq!(marks.get(&root.join("novo arquivo.rs")), Some(&Kind::New));
        let kinds: Vec<_> = changes.iter().map(|c| (c.path.as_str(), c.kind)).collect();
        assert_eq!(kinds, [
            ("moveu.rs", Kind::Renamed),
            ("muda.rs", Kind::Modified),
            ("novo arquivo.rs", Kind::New),
            ("some.rs", Kind::Deleted),
        ]);
        let count = |i: usize| {
            let text = load(root, Some(changes[i].clone())).1.unwrap().1.unwrap();
            let files = DiffFile::parse(&text).unwrap();
            assert_eq!(files.len(), 1);
            (files[0].additions(), files[0].deletions())
        };
        assert_eq!([count(0), count(1), count(2), count(3)], [(0, 0), (1, 1), (1, 0), (0, 4)]);
        // voltou a ser igual: avisa em vez de sumir
        run(&["checkout", "-q", "--", "muda.rs"]);
        assert!(load(root, Some(changes[1].clone())).1.unwrap().1.is_err());
    }

    #[test]
    fn a_picture_shows_both_versions() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let run = |args: &[&str]| {
            let ok = std::process::Command::new("git").arg("-C").arg(root).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output();
            assert!(ok.unwrap().status.success(), "{args:?}");
        };
        let draw = |name: &str, w: u32, a: u8| image::RgbaImage::from_pixel(w, 4, image::Rgba([9, 9, 9, a])).save(root.join(name)).unwrap();
        run(&["init", "-q"]);
        draw("a.png", 6, 255);
        draw("sai.png", 5, 255);
        fs::write(root.join("x.bin"), [0u8, 1, 2]).unwrap();
        run(&["add", "."]);
        run(&["commit", "-qm", "um"]);
        draw("a.png", 8, 100);
        draw("b.png", 3, 255);
        fs::remove_file(root.join("sai.png")).unwrap();
        fs::write(root.join("x.bin"), [0u8, 3, 2]).unwrap();
        let of = |name: &str| {
            let change = load(root, None).0.unwrap().changes.iter().find(|c| c.path == name).cloned();
            load(root, change).1.unwrap()
        };
        let wide = |p: &Option<super::Picture>| p.as_ref().map(|p| (p.size.0, p.clear));
        let sizes = |name: &str| of(name).2.map(|p| (wide(&p.before), wide(&p.after))).unwrap();
        assert_eq!(sizes("a.png"), (Some((6, false)), Some((8, true))));
        assert_eq!(sizes("b.png"), (None, Some((3, false))));
        assert_eq!(sizes("sai.png"), (Some((5, false)), None));
        // sem mudar nada, a mesma leitura serve
        assert!(std::sync::Arc::ptr_eq(&of("a.png").2.unwrap(), &of("a.png").2.unwrap()));
        assert!(of("x.bin").1.unwrap_err().contains("binary"));
        fs::write(root.join("a.png"), "não é imagem").unwrap();
        assert!(of("a.png").1.is_err());
    }

    #[test]
    fn commits_only_what_was_picked() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let out = |args: &[&str]| {
            let out = git(root).args(args).output().unwrap();
            assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8(out.stdout).unwrap()
        };
        out(&["init", "-q", "-b", "main"]);
        out(&["config", "user.name", "t"]);
        out(&["config", "user.email", "t@t"]);
        out(&["config", "commit.gpgsign", "false"]);
        out(&["config", "core.hooksPath", ".git/hooks"]);
        let write = |name: &str, text: &str| fs::write(root.join(name), text).unwrap();
        let save = |names: &[&str], message: &str| {
            commit(&load(root, None).0.unwrap(), &names.iter().map(|n| n.to_string()).collect(), message)
        };
        let left = || load(root, None).0.unwrap().changes.iter().map(|c| c.path.clone()).collect::<Vec<_>>();
        for name in ["a.rs", "b.rs", "some.rs", "velho.rs", "[x]*.rs"] {
            write(name, &format!("{name}\num\ndois\ntres\n"));
        }
        // o primeiro commit do repositório, com nome que pareceria um padrão
        assert_eq!(save(&["a.rs", "[x]*.rs"], "um").unwrap(), "Committed 2 files to main");
        assert_eq!(left(), ["b.rs", "some.rs", "velho.rs"]);
        save(&["b.rs", "some.rs", "velho.rs"], "dois").unwrap();
        // o agente já tinha preparado b.rs: não entra, e continua preparado
        write("a.rs", "mudou\n");
        write("b.rs", "do agente\n");
        out(&["add", "b.rs"]);
        write("novo.rs", "novo\n");
        fs::remove_file(root.join("some.rs")).unwrap();
        out(&["mv", "velho.rs", "renomeado.rs"]);
        save(&["a.rs", "novo.rs", "some.rs", "renomeado.rs"], "# título\n\ncorpo é").unwrap();
        assert_eq!(left(), ["b.rs"]);
        assert_eq!(out(&["diff", "--cached", "--name-only"]).trim(), "b.rs");
        assert_eq!(out(&["log", "-1", "--format=%B"]).trim(), "# título\n\ncorpo é");
        let names = out(&["show", "--no-renames", "--name-status", "--format="]);
        assert_eq!(names.trim(), "M\ta.rs\nA\tnovo.rs\nA\trenomeado.rs\nD\tsome.rs\nD\tvelho.rs");
        // o git recusa: mostra o motivo e o arquivo novo volta a ser desconhecido
        write(".git/hooks/pre-commit", "#!/bin/sh\necho faltou formatar >&2\nexit 1\n");
        let hook = root.join(".git/hooks/pre-commit");
        fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        write("outro.rs", "x\n");
        assert_eq!(save(&["outro.rs"], "nao").unwrap_err(), "faltou formatar");
        assert!(load(root, None).0.unwrap().changes.iter().any(|c| c.path == "outro.rs" && c.untracked));
        assert!(save(&["sumiu.rs"], "nada").is_err());
    }
}
