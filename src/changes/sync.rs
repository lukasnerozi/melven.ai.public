//! O que liga o repositório ao servidor e aos outros branches: push, pull, trocar de branch,
//! os últimos commits e descartar uma mudança. Tudo pelo `git` da máquina, com o login dela.
use super::{Change, Kind, NO_BRANCH, git, own_config};
use crate::ds::{self, Ds, ds, icon};
use crate::{MelvenApp, files, run, toast};
use gpui_kit::component::StyledExt;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Quantos commits a lista mostra.
const LOG: &str = "30";
/// De quanto em quanto tempo o servidor é consultado, com o painel aberto.
const CHECK: Duration = Duration::from_secs(300);
/// Abrir o Source Control de novo consulta já, a não ser que tenha acabado de consultar.
const AGAIN: Duration = Duration::from_secs(30);
/// Um push pode levar muitos arquivos ou esperar os testes de um hook.
const LONG: Duration = Duration::from_secs(600);
const SHORT: Duration = Duration::from_secs(60);
const NEWER: &str = "There are newer commits online. Pull them first.";

#[derive(Clone, PartialEq, Debug)]
pub struct Commit {
    title: String,
    at: f64,
    /// ainda não está no servidor
    unsent: bool,
}

/// Como este branch está em relação ao servidor.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Sync {
    /// o servidor para onde ele vai; sem nenhum, não há push
    remote: Option<String>,
    /// já existe lá, com o mesmo nome
    there: bool,
    ahead: usize,
    behind: usize,
    pub(super) log: Vec<Commit>,
}

fn out(dir: &Path, args: &[&str]) -> Option<String> {
    let o = git(dir).args(args).output().ok().filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&o.stdout).trim_end().to_string())
}

pub(super) fn read(root: &Path, branch: &str) -> Sync {
    let mut s = Sync::default();
    let rev = format!("refs/heads/{branch}");
    let format = "--format=%(upstream:remotename)%00%(upstream:remoteref)%00%(upstream:track)";
    let up = out(root, &["for-each-ref", format, &rev]).unwrap_or_default();
    let up: Vec<&str> = up.split('\0').collect();
    // um branch criado a partir de `origin/main` acompanha a main: o push dele não pode ir para lá
    if let [name, there, track] = up[..]
        && !name.is_empty()
        && name != "."
    {
        s.remote = Some(name.into());
        s.there = there == rev && track != "[gone]";
    }
    if s.remote.is_none() {
        let all = out(root, &["remote"]).unwrap_or_default();
        s.remote = all.lines().find(|r| *r == "origin").or(all.lines().next()).map(String::from);
    }
    if branch == NO_BRANCH {
        s.remote = None;
    }
    let not: &[&str] = if s.there { &["^@{upstream}"] } else { &["--not", "--remotes"] };
    let mut unsent = HashSet::new();
    if s.there {
        let both = out(root, &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"]).unwrap_or_default();
        let mut both = both.split_whitespace().map(|n| n.parse().unwrap_or(0));
        (s.ahead, s.behind) = (both.next().unwrap_or(0), both.next().unwrap_or(0));
    } else if s.remote.is_some() {
        s.ahead = out(root, &[&["rev-list", "--count", "HEAD"], not].concat()).and_then(|n| n.parse().ok()).unwrap_or(0);
    }
    if s.ahead > 0 {
        let ids = out(root, &[&["rev-list", "-n", LOG, "HEAD"], not].concat()).unwrap_or_default();
        unsent = ids.lines().map(String::from).collect();
    }
    let log = out(root, &["log", "-z", "--no-show-signature", "--no-color", "-n", LOG, "--format=%H%x1f%ct%x1f%s"]).unwrap_or_default();
    s.log = log
        .split('\0')
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\x1f');
            let (id, at, title) = (parts.next()?, parts.next()?, parts.next()?);
            Some(Commit { title: title.into(), at: at.parse().ok()?, unsent: unsent.contains(id) })
        })
        .collect();
    s
}

/// O que o git disse, em palavras de gente quando dá.
fn explain(text: &str) -> String {
    let has = |all: &[&str]| all.iter().any(|w| text.contains(w));
    if has(&["fetch first", "non-fast-forward"]) {
        return NEWER.into();
    }
    if has(&["could not read Username", "Authentication failed", "Permission denied (publickey", "Host key verification failed"]) {
        return "Git could not sign in. Run “git push” once in the terminal to sign in, then try again.".into();
    }
    if has(&["Could not resolve host", "Network is unreachable"]) {
        return "Could not reach the server. Check your connection.".into();
    }
    if text.contains("would be overwritten by") {
        let names: Vec<&str> = text.lines().filter(|l| l.starts_with('\t')).map(str::trim).collect();
        let more = names.len().saturating_sub(3);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        let some = names[..names.len().min(3)].join(", ");
        return format!("Nothing was changed: {some}{more} would be overwritten. Commit or discard first.");
    }
    let lines: Vec<&str> = text
        .lines()
        .map(|l| l.trim().trim_start_matches("error: ").trim_start_matches("fatal: "))
        .filter(|l| !l.is_empty() && !l.starts_with("hint:"))
        .collect();
    let text = lines.join("\n");
    if text.is_empty() { "Git did not say why.".into() } else { crate::backend::short(&text, 300) }
}

/// Um comando que pode falar com o servidor. Nada aqui pode parar para perguntar: não há terminal.
fn talk(dir: &Path, args: &[&str], limit: Duration, asked: bool) -> Result<String, String> {
    let mut c = git(dir);
    c.args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"]);
    if !asked {
        // ninguém pediu: nenhum programa do repositório roda
        c.args(["-c", "core.hooksPath=/dev/null"]).envs([("GIT_ALLOW_PROTOCOL", "https:http:ssh:git:file"), ("GIT_ASKPASS", "true"), ("GCM_INTERACTIVE", "never")]);
    }
    c.args(args).envs([("GIT_EDITOR", "true"), ("GIT_TERMINAL_PROMPT", "0"), ("LC_ALL", "C.UTF-8")]);
    let own = std::env::var_os("GIT_SSH_COMMAND").is_some() || std::env::var_os("GIT_SSH").is_some();
    if !own && out(dir, &["config", "core.sshCommand"]).is_none() {
        if asked && std::env::var_os("SSH_ASKPASS").is_some() {
            // a janela de senha do sistema
            c.env("SSH_ASKPASS_REQUIRE", "force");
        } else {
            c.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
        }
    }
    let done = run::finish(&mut c, "", limit)?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
    if done.status.success() {
        return Ok(text(&done.stdout));
    }
    let (said, why) = (text(&done.stdout), text(&done.stderr));
    Err(explain(if why.is_empty() { &said } else { &why }))
}

/// A configuração que veio dentro da pasta manda rodar algum programa ao falar com o servidor?
/// Uma pasta baixada pronta pode trazer isso; sem a pessoa pedir, não se consulta o servidor dela.
fn trusted(root: &Path) -> bool {
    let Some(all) = own_config(root) else { return false };
    !all.iter().map(|(key, _)| key.to_lowercase()).any(|k| {
        ["core.sshcommand", "core.askpass", "core.gitproxy"].contains(&k.as_str())
            || k.starts_with("credential.")
            || (k.starts_with("remote.") && [".uploadpack", ".vcs"].iter().any(|e| k.ends_with(e)))
    })
}

fn fetch(root: &Path, asked: bool) -> Result<(), String> {
    talk(root, &["fetch", "--quiet", "--no-recurse-submodules"], SHORT, asked).map(|_| ())
}

fn commits(n: usize) -> String {
    if n == 1 { "1 commit".into() } else { format!("{n} commits") }
}

/// Envia só este branch, para um de mesmo nome. Nunca força.
fn push(root: &Path, branch: &str, s: &Sync) -> Result<String, String> {
    let remote = s.remote.as_deref().ok_or("This repository has no server to push to.")?;
    let spec = format!("refs/heads/{branch}:refs/heads/{branch}");
    let mut args = vec!["push", "--quiet"];
    if !s.there {
        args.push("--set-upstream");
    }
    if let Err(why) = talk(root, &[&args[..], &["--", remote, &spec]].concat(), LONG, true) {
        // recusado por haver novidade lá: já a busca, para o botão virar o pull
        if why == NEWER {
            let _ = fetch(root, true);
        }
        return Err(why);
    }
    Ok(match s.ahead {
        0 => format!("“{branch}” is now on {remote}"),
        n => format!("Pushed {} to {remote}/{branch}", commits(n)),
    })
}

/// Traz os commits do servidor, só se eles se juntam sem conflito.
fn pull(root: &Path, branch: &str) -> Result<String, String> {
    fetch(root, true)?;
    let held = |name: &str| out(root, &["rev-parse", "--verify", "-q", name]).is_some();
    if held("MERGE_HEAD") {
        return Err("Finish the merge in progress first.".into());
    }
    if out(root, &["symbolic-ref", "--short", "-q", "HEAD"]).as_deref() != Some(branch) {
        return Err("The branch changed. Try again.".into());
    }
    let new = out(root, &["rev-list", "--count", "HEAD..@{upstream}"]).and_then(|n| n.parse().ok()).unwrap_or(0);
    if new == 0 {
        return Ok("Already up to date".into());
    }
    if out(root, &["merge-base", "--is-ancestor", "HEAD", "@{upstream}"]).is_none() {
        // os dois lados andaram: ensaia a junção sem tocar em nada
        let test = git(root).args(["merge-tree", "--write-tree", "HEAD", "@{upstream}"]).output().map_err(|e| e.to_string())?;
        if test.status.code() == Some(1) {
            return Err("The new commits conflict with yours, so nothing was changed. Ask an agent to merge them, or do it in the terminal.".into());
        }
        if !test.status.success() {
            return Err(explain(&String::from_utf8_lossy(&test.stderr)));
        }
    }
    let merged = talk(root, &["-c", "merge.autoStash=false", "merge", "--quiet", "--ff", "--no-edit", "@{upstream}"], LONG, true);
    if let Err(why) = merged {
        // este merge começou aqui: volta ao que era
        if held("MERGE_HEAD") {
            let _ = talk(root, &["merge", "--abort"], SHORT, true);
        }
        return Err(why);
    }
    Ok(format!("Pulled {}", commits(new)))
}

#[derive(Clone, PartialEq, Debug)]
pub struct Branch {
    name: String,
    /// só existe neste servidor
    remote: Option<String>,
    at: f64,
}

/// Os branches daqui e os que só estão no servidor, dos mais recentes para os mais antigos.
fn branches(root: &Path) -> Vec<Branch> {
    let all = out(root, &["for-each-ref", "--sort=-committerdate", "--format=%(refname)%00%(committerdate:unix)", "refs/heads", "refs/remotes"]);
    let all = all.unwrap_or_default();
    let remotes = out(root, &["remote"]).unwrap_or_default();
    let mut list: Vec<Branch> = all
        .lines()
        .filter_map(|line| {
            let (name, at) = line.split_once('\0')?;
            let at = at.parse().unwrap_or(0.);
            if let Some(name) = name.strip_prefix("refs/heads/") {
                return Some(Branch { name: name.into(), remote: None, at });
            }
            let full = name.strip_prefix("refs/remotes/")?;
            let (remote, name) = remotes.lines().find_map(|r| Some((r, full.strip_prefix(r)?.strip_prefix('/')?)))?;
            (name != "HEAD").then(|| Branch { name: name.into(), remote: Some(remote.into()), at })
        })
        .collect();
    let here: HashSet<String> = list.iter().filter(|b| b.remote.is_none()).map(|b| b.name.clone()).collect();
    list.retain(|b| b.remote.is_none() || !here.contains(&b.name));
    list
}

/// O nome digitado como o git aceita: espaço vira traço.
fn tidy(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join("-")
}

/// O que muda os arquivos da pasta inteira, e por isso mexe com todos os agentes dela.
#[derive(Clone, PartialEq, Debug)]
pub enum Move {
    Pull,
    To(Branch),
    Create(String),
}

fn go(root: &Path, to: &Move, branch: &str) -> Result<String, String> {
    match to {
        Move::Pull => pull(root, branch),
        Move::To(b) => {
            let there;
            let args = match &b.remote {
                Some(r) => {
                    there = format!("refs/remotes/{r}/{}", b.name);
                    vec!["switch", "--quiet", "--track", "-c", &b.name, &there]
                }
                None => vec!["switch", "--quiet", "--no-guess", &b.name],
            };
            talk(root, &args, LONG, true)?;
            Ok(format!("Now on “{}”", b.name))
        }
        Move::Create(name) => {
            if name.starts_with('-') || out(root, &["check-ref-format", "--branch", name]).is_none() {
                return Err(format!("“{name}” can’t be used as a branch name."));
            }
            talk(root, &["switch", "--quiet", "--no-track", "-c", name], LONG, true)?;
            Ok(format!("Created “{name}”"))
        }
    }
}

/// Desfaz a mudança de um arquivo. O que é novo vai para a lixeira; o resto volta ao último commit.
fn discard(top: &Path, change: &Change) -> Result<String, String> {
    let name = files::name_of(Path::new(&change.path));
    let made = matches!(change.kind, Kind::New | Kind::Renamed);
    if made && top.join(&change.path).symlink_metadata().is_ok() {
        files::trash(&top.join(&change.path))?;
    }
    if change.kind == Kind::New {
        if !change.untracked {
            talk(top, &["--literal-pathspecs", "rm", "--cached", "-q", "-f", "--", &change.path], SHORT, true)?;
        }
        return Ok(format!("“{name}” is in the trash"));
    }
    let mut args = vec!["--literal-pathspecs", "restore", "--source=HEAD", "--staged", "--worktree", "--"];
    args.extend(change.from.as_deref());
    args.push(&change.path);
    talk(top, &args, SHORT, true)?;
    Ok(format!("“{name}” is back to the last commit"))
}

/// Começa um repositório na pasta, sem commit e sem mexer nos arquivos.
fn start(root: &Path) -> Result<String, String> {
    let mut args = vec!["init", "--quiet"];
    // quem escolheu um nome para o primeiro branch fica com ele
    if out(root, &["config", "init.defaultBranch"]).is_none() {
        args.extend(["-b", "main"]);
    }
    talk(root, &args, SHORT, true)?;
    Ok("Git is on in this folder".into())
}

/// A pasta pessoal, ou uma que a contém, poria tudo o que é da pessoa no Git.
fn too_wide(root: &Path, home: Option<&Path>) -> bool {
    home.is_none_or(|h| h.starts_with(root))
}

/// O que se pergunta antes de fazer.
#[derive(Clone, PartialEq, Debug)]
pub enum Question {
    Discard(Change),
    /// há agentes trabalhando na pasta
    Agents(Move, usize),
}

impl Question {
    /// (título, texto, botão)
    pub fn words(&self) -> (&'static str, String, &'static str) {
        match self {
            Self::Discard(c) => {
                let name = files::name_of(Path::new(&c.path));
                match c.kind {
                    Kind::New => ("Discard this file?", format!("“{name}” is new. It will go to the system trash."), "Move to trash"),
                    Kind::Deleted => ("Bring this file back?", format!("“{name}” will be back as it was in the last commit."), "Bring it back"),
                    _ => (
                        "Discard these changes?",
                        format!("“{name}” will go back to the last commit. What changed since then is lost, and this can’t be undone."),
                        "Discard changes",
                    ),
                }
            }
            Self::Agents(to, n) => {
                let who = if *n == 1 { "1 agent is".to_string() } else { format!("{n} agents are") };
                let text = format!("{who} working in this folder. This changes the files under them, and what they are doing may go to the wrong place.");
                match to {
                    Move::Pull => ("Pull now?", text, "Pull anyway"),
                    Move::To(_) => ("Switch branch now?", text, "Switch anyway"),
                    Move::Create(_) => ("Create a branch now?", text, "Create anyway"),
                }
            }
        }
    }
}

/// O menu de branches, em cima do nome no rodapé.
pub struct Menu {
    open: bool,
    root: PathBuf,
    input: Entity<InputState>,
    list: Option<Vec<Branch>>,
    scroll: ScrollHandle,
    /// o clique que fecha por estar fora do menu pode ser no próprio botão
    closed: Option<Instant>,
    _typing: Subscription,
}

impl Menu {
    pub fn writing(&self, window: &Window, cx: &App) -> bool {
        self.open && self.input.read(cx).focus_handle(cx).is_focused(window)
    }

    /// Fecha; devolve se estava aberto.
    pub fn close(&mut self) -> bool {
        self.closed = Some(Instant::now());
        std::mem::replace(&mut self.open, false)
    }

    /// O que combina com o que foi digitado, e o nome a criar, se ele ainda não existe.
    fn found(&self, cx: &App) -> (Vec<Branch>, Option<String>) {
        let typed = tidy(self.input.read(cx).value().as_ref());
        let all = self.list.as_deref().unwrap_or_default();
        let low = typed.to_lowercase();
        let some = all.iter().filter(|b| b.name.to_lowercase().contains(&low)).cloned().collect();
        let new = self.list.is_some() && !typed.is_empty() && !all.iter().any(|b| b.name == typed);
        (some, new.then_some(typed))
    }
}

impl super::Changes {
    pub(super) fn can_start(&self, root: &Path) -> bool {
        !too_wide(root, std::env::home_dir().as_deref())
    }
}

impl MelvenApp {
    pub(super) fn start_git(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.git_task("Starting…", start, window, cx);
    }

    fn branch(&self) -> Option<(String, Sync, usize)> {
        let s = self.files.changes.status.as_ref()?.as_ref().ok()?;
        Some((s.branch.clone(), s.sync.clone(), s.changes.len()))
    }

    /// O Source Control abriu: consulta o servidor já.
    pub(crate) fn follow_remote(&mut self) {
        let c = &mut self.files.changes;
        c.follow = true;
        if c.checked.is_some_and(|at| at.elapsed() > AGAIN) {
            c.checked = None;
        }
    }

    /// Chamado a cada volta do painel: vê se há novidade no servidor, sem mexer em nada daqui.
    pub(crate) fn check_remote(&mut self, cx: &mut Context<Self>) {
        let root = self.files.root().to_path_buf();
        let there = self.branch().is_some_and(|(_, s, _)| s.there);
        let c = &mut self.files.changes;
        if !c.follow || !there || c.doing.is_some() || c.checked.is_some_and(|at| at.elapsed() < CHECK) {
            return;
        }
        c.checked = Some(Instant::now());
        cx.background_spawn(async move {
            smol::unblock(move || {
                // sem internet ou sem login, fica o que já se sabia
                if trusted(&root) {
                    let _ = fetch(&root, false);
                }
            })
            .await
        })
        .detach();
    }

    /// Roda uma tarefa do git fora da tela e conta o que deu.
    fn git_task(&mut self, doing: &'static str, job: impl FnOnce(&Path) -> Result<String, String> + Send + 'static, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.files.root().to_path_buf();
        let c = &mut self.files.changes;
        if c.doing.is_some() || c.busy {
            return;
        }
        c.doing = Some(doing);
        c.answer = None;
        self.toasts.retry();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let at = root.clone();
            // lê de novo antes de soltar o botão, para ele já voltar com o número certo
            let (done, now) = smol::unblock(move || (job(&at), super::load(&at, None))).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(c) = this.files.changes_of(&root) {
                    c.doing = None;
                    c.apply(now, cx);
                }
                match done {
                    Ok(text) => this.toast(toast::Kind::Success, text, None, cx),
                    Err(why) => this.toasts.slip(why),
                }
                if this.files.root() == root {
                    this.watch_files(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn push(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((branch, sync, _)) = self.branch() else { return };
        self.git_task("Pushing…", move |root| push(root, &branch, &sync), window, cx);
    }

    /// Pede para mudar os arquivos da pasta; com agentes trabalhando nela, pergunta antes.
    fn ask_move(&mut self, to: Move, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = &mut self.files.branches {
            m.close();
        }
        let Some(Ok(status)) = &self.files.changes.status else { return };
        let top = status.top.clone();
        let inside = |cwd: &str| Path::new(cwd).canonicalize().is_ok_and(|p| p.starts_with(&top));
        let n = self.running.keys().filter(|id| self.store.get(id).is_some_and(|c| inside(&c.cwd))).count();
        if n > 0 {
            self.files.ask_git(Question::Agents(to, n));
            return cx.notify();
        }
        self.start_move(to, window, cx);
    }

    fn start_move(&mut self, to: Move, window: &mut Window, cx: &mut Context<Self>) {
        let Some((branch, ..)) = self.branch() else { return };
        let doing = match to {
            Move::Pull => "Pulling…",
            Move::To(_) => "Switching…",
            Move::Create(_) => "Creating…",
        };
        self.git_task(doing, move |root| go(root, &to, &branch), window, cx);
    }

    /// A pessoa confirmou.
    pub(crate) fn answer_git(&mut self, asked: Question, window: &mut Window, cx: &mut Context<Self>) {
        match asked {
            Question::Agents(to, _) => self.start_move(to, window, cx),
            Question::Discard(change) => {
                let Some(Ok(status)) = &self.files.changes.status else { return };
                let top = status.top.clone();
                self.git_task("Discarding…", move |_| discard(&top, &change), window, cx);
            }
        }
    }

    fn open_branches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if let Some(m) = &mut self.files.branches {
            let just = !m.open && m.closed.is_some_and(|at| at.elapsed() < Duration::from_millis(300));
            if m.close() || just {
                return;
            }
        }
        let root = self.files.root().to_path_buf();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find or create a branch"));
        input.update(cx, |s, cx| s.focus(window, cx));
        let _typing = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, window, cx| match e {
            InputEvent::Change => {
                if let Some(m) = &this.files.branches {
                    m.scroll.set_offset(Point::default());
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                let Some(m) = this.files.branches.as_ref().filter(|m| m.open) else { return };
                if m.input.read(cx).value().trim().is_empty() {
                    return;
                }
                let (some, new) = m.found(cx);
                // o nome exato, ou o único que combina; senão, um novo
                let typed = tidy(m.input.read(cx).value().as_ref());
                let one = some.iter().find(|b| b.name == typed).or(some.first().filter(|_| some.len() == 1)).cloned();
                match (one, new) {
                    (Some(b), _) => this.pick_branch(b, window, cx),
                    (None, Some(name)) => this.ask_move(Move::Create(name), window, cx),
                    _ => {}
                }
            }
            _ => {}
        });
        self.files.branches = Some(Menu { open: true, root: root.clone(), input, list: None, scroll: ScrollHandle::new(), closed: None, _typing });
        cx.spawn(async move |this, cx| {
            let at = root.clone();
            let list = smol::unblock(move || branches(&at)).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(m) = this.files.branches.as_mut().filter(|m| m.root == root) {
                    m.list = Some(list);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn pick_branch(&mut self, b: Branch, window: &mut Window, cx: &mut Context<Self>) {
        if self.branch().is_some_and(|(now, ..)| b.remote.is_none() && now == b.name) {
            if let Some(m) = &mut self.files.branches {
                m.close();
            }
            return cx.notify();
        }
        self.ask_move(Move::To(b), window, cx);
    }

    /// O conteúdo do rodapé do painel: o branch, o que mudou e o push ou o pull.
    pub(crate) fn render_branch(&self, project: Option<String>, cx: &mut Context<Self>) -> Option<Div> {
        let d = ds(cx);
        let (branch, sync, count) = self.branch()?;
        let open = self.files.branches.as_ref().is_some_and(|m| m.open);
        let hover = d.hover;
        let chip = |id: &'static str| {
            div().id(id).h_flex().items_center().gap(px(6.)).h(px(24.)).px(px(6.)).rounded(px(8.)).cursor_pointer().hover(move |s| s.bg(hover))
        };
        let count = match count {
            0 => "No changes".to_string(),
            1 => "1 change".into(),
            n => format!("{n} changes"),
        };
        let name = chip("git-branch")
            .min_w_0()
            .when(open, |s| s.bg(hover))
            .child(icon("branch", 14., d.icon_active))
            .child(div().min_w_0().truncate().text_color(d.text_primary).child(if branch == NO_BRANCH { "Not on a branch".into() } else { branch }))
            .child(icon("chevron", 11., d.text_secondary))
            .on_click(cx.listener(|this, _, window, cx| this.open_branches(window, cx)));
        let what = match project {
            Some(p) => format!("{count} in {p}"),
            None => count.clone(),
        };
        let what = chip("git-count")
            .min_w_0()
            .child(div().min_w_0().truncate().child(what))
            .on_click(cx.listener(|this, _, window, cx| this.open_git(window, cx)));
        Some(
            div()
                .h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .child(self.tip(name, "git-branch", "Switch branch", ds::Side::Top, cx))
                .child(self.tip(what, "git-count", "Source Control", ds::Side::Top, cx))
                .child(div().flex_1())
                .children(self.render_sync(&sync, count != "No changes", &d, cx))
                .children(self.render_branches(&d, cx)),
        )
    }

    /// O botão da direita: pull se há novidade, push se há o que enviar.
    fn render_sync(&self, sync: &Sync, changed: bool, d: &Ds, cx: &mut Context<Self>) -> Option<AnyElement> {
        let quiet = |text: &'static str| div().flex_none().px(px(6.)).child(text);
        if let Some(doing) = self.files.changes.doing {
            return Some(quiet(doing).into_any_element());
        }
        sync.remote.as_ref()?;
        let pull = sync.behind > 0;
        if !pull && sync.there && sync.ahead == 0 {
            return self.files.on_git().then(|| quiet("Up to date").into_any_element());
        }
        // com algo por commitar, o botão forte é o do commit
        let strong = !pull && !changed;
        let (word, n) = if pull { ("Pull", sync.behind) } else { ("Push", sync.ahead) };
        let (back, over, ink) = if strong { (d.action, d.action_hover, d.on_action) } else { (d.hover, d.surface_muted, d.text_primary) };
        let turn = std::f32::consts::FRAC_PI_2 * if pull { 1. } else { -1. };
        let el = div()
            .id("git-sync")
            .h_flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(24.))
            .px(px(8.))
            .rounded(px(8.))
            .bg(back)
            .hover(move |s| s.bg(over))
            .cursor_pointer()
            .text_color(ink)
            .font_weight(FontWeight::MEDIUM)
            .child(icon("arrow", 12., ink).with_transformation(Transformation::rotate(radians(turn))))
            .child(if n > 0 { format!("{word} {n}") } else { word.into() })
            .on_click(cx.listener(move |this, _, window, cx| if pull { this.ask_move(Move::Pull, window, cx) } else { this.push(window, cx) }));
        // sem dica: o texto já diz, e na borda da janela ela sairia cortada
        Some(el.into_any_element())
    }

    fn render_branches(&self, d: &Ds, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.files.branches.as_ref()?;
        let t = self.fx.show("git-branches", m.open, 130)?;
        let _shade = ds::faded(t);
        let now = self.branch().map(|(b, ..)| b).unwrap_or_default();
        let (some, new) = m.found(cx);
        let mut list = div().id("branch-list").v_flex().max_h(px(288.)).overflow_y_scroll().track_scroll(&m.scroll);
        let none = some.is_empty() && new.is_none() && m.list.is_some();
        for (i, b) in some.into_iter().enumerate() {
            let on = b.remote.is_none() && b.name == now;
            let note = b.remote.clone().map_or_else(|| crate::workspaces::ago(b.at, crate::store::now()), |r| format!("on {r}"));
            list = list.child(
                crate::menu_item(("branch", i), d)
                    .flex_none()
                    .text_size(px(13.))
                    .child(icon("branch", 14., d.icon_default))
                    .child(div().flex_1().min_w_0().truncate().child(b.name.clone()))
                    .child(if on {
                        icon("check", 14., d.icon_active).into_any_element()
                    } else {
                        div().flex_none().text_size(px(12.)).text_color(d.text_secondary).child(note).into_any_element()
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        // durante a saída do menu, o segundo clique não conta
                        if this.files.branches.as_ref().is_some_and(|m| m.open) {
                            this.pick_branch(b.clone(), window, cx)
                        }
                    })),
            );
        }
        if let Some(name) = new {
            list = list.child(
                crate::menu_item("branch-new", d)
                    .flex_none()
                    .text_size(px(13.))
                    .child(icon("plus", 14., d.icon_default))
                    .child(div().flex_1().min_w_0().truncate().child(format!("Create “{name}”")))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.files.branches.as_ref().is_some_and(|m| m.open) {
                            this.ask_move(Move::Create(name.clone()), window, cx)
                        }
                    })),
            );
        }
        let find = div()
            .h_flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .px(px(8.))
            .mb(px(4.))
            .child(icon("search", 14., d.icon_default))
            .child(Input::new(&m.input).appearance(false).w_full().h(px(28.)).p_0().text_size(px(13.)));
        let card = div()
            .absolute()
            .left_0()
            .bottom(px(32. - 4. * (1. - t)))
            .w(px(280.))
            .p(px(6.))
            .rounded(px(14.))
            .bg(d.surface)
            .shadow(d.shadow_menu())
            .opacity(t)
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if let Some(m) = &mut this.files.branches {
                    m.close();
                }
                cx.notify();
            }))
            .child(find)
            .child(list)
            .when(none, |s| s.child(div().px(px(8.)).py(px(6.)).child("No branches yet")));
        Some(deferred(card).with_priority(1).into_any_element())
    }

    /// Com tudo commitado: os últimos commits, e quais ainda não foram enviados.
    pub(super) fn render_log(&self, log: &[Commit], d: &Ds) -> AnyElement {
        let t = self.fx.show("git-log", true, 260).unwrap_or(1.);
        let rows = log.iter().enumerate().map(|(i, c)| {
            let dot = div().flex_none().size(px(7.)).rounded_full();
            let dot = if c.unsent { dot.bg(d.text_primary) } else { dot.border_1().border_color(d.icon_default) };
            let when = crate::workspaces::ago(c.at, crate::store::now());
            div()
                .id(("commit", i))
                .h_flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .h(px(30.))
                .px(px(18.))
                .text_size(px(13.))
                .line_height(px(20.))
                .child(dot)
                .child(div().flex_1().min_w_0().truncate().text_color(d.text_primary).child(c.title.clone()))
                .child(div().flex_none().text_size(px(12.)).text_color(d.text_secondary).child(if c.unsent {
                    format!("not pushed · {when}")
                } else {
                    when
                }))
        });
        div()
            .v_flex()
            .flex_1()
            .min_h_0()
            .opacity(t)
            .child(div().h_flex().flex_none().items_center().h(px(36.)).px(px(18.)).text_size(px(13.)).text_color(d.text_secondary).child("Recent commits"))
            .child(div().id("git-log").v_flex().flex_1().min_h_0().overflow_y_scroll().pb(px(12.)).children(rows))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{git, load};
    use super::{Branch, Move, branches, discard, explain, fetch, go, push, too_wide, trusted};
    use std::fs;
    use std::path::Path;

    fn run(dir: &Path, args: &[&str]) -> String {
        let out = git(dir).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn own(dir: &Path) {
        for (k, v) in [("user.name", "t"), ("user.email", "t@t"), ("commit.gpgsign", "false"), ("core.hooksPath", ".git/hooks")] {
            run(dir, &["config", k, v]);
        }
    }

    fn save(dir: &Path, name: &str, text: &str) {
        fs::write(dir.join(name), text).unwrap();
        run(dir, &["add", "-A"]);
        run(dir, &["commit", "-qm", &format!("muda {name}")]);
    }

    /// Um servidor e duas cópias dele, a primeira já com um commit enviado.
    fn pair(tmp: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
        let (hub, a, b) = (tmp.join("hub"), tmp.join("a"), tmp.join("b"));
        fs::create_dir(&hub).unwrap();
        run(&hub, &["init", "-q", "--bare", "-b", "main"]);
        run(tmp, &["clone", "-q", "hub", "a"]);
        own(&a);
        run(&a, &["switch", "-q", "-c", "main"]);
        save(&a, "um.txt", "um\n");
        let s = load(&a, None).0.unwrap();
        assert!(!s.sync.there && s.sync.ahead == 1 && s.sync.log[0].unsent);
        assert!(push(&a, "main", &s.sync).is_ok());
        run(tmp, &["clone", "-q", "hub", "b"]);
        own(&b);
        (a, b)
    }

    #[test]
    fn push_and_pull_between_two_copies() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = pair(tmp.path());
        let sync = |d: &Path| load(d, None).0.unwrap().sync;
        let s = sync(&a);
        assert!(s.there && (s.ahead, s.behind) == (0, 0) && !s.log[0].unsent);
        save(&a, "dois.txt", "dois\n");
        assert_eq!(push(&a, "main", &sync(&a)).unwrap(), "Pushed 1 commit to origin/main");
        // a outra cópia só sabe depois de consultar
        assert_eq!(sync(&b).behind, 0);
        fetch(&b, false).unwrap();
        assert_eq!(sync(&b).behind, 1);
        // atrasada, ela não consegue enviar, e nada é forçado
        save(&b, "tres.txt", "tres\n");
        run(&b, &["update-ref", "refs/remotes/origin/main", "main~1"]);
        assert_eq!(sync(&b).behind, 0);
        assert!(push(&b, "main", &sync(&b)).unwrap_err().contains("Pull them first"));
        assert_eq!(sync(&b).behind, 1);
        // os dois lados andaram, sem conflito
        assert_eq!(go(&b, &Move::Pull, "main").unwrap(), "Pulled 1 commit");
        assert!(b.join("dois.txt").exists() && b.join("tres.txt").exists());
        push(&b, "main", &sync(&b)).unwrap();
        assert_eq!(sync(&b).ahead, 0);
    }

    #[test]
    fn a_pull_that_conflicts_changes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = pair(tmp.path());
        save(&a, "um.txt", "de a\n");
        push(&a, "main", &load(&a, None).0.unwrap().sync).unwrap();
        save(&b, "um.txt", "de b\n");
        let was = run(&b, &["rev-parse", "HEAD"]);
        assert!(go(&b, &Move::Pull, "main").unwrap_err().contains("conflict"));
        assert_eq!((run(&b, &["rev-parse", "HEAD"]), fs::read_to_string(b.join("um.txt")).unwrap()), (was, "de b\n".into()));
        assert!(load(&b, None).0.unwrap().changes.is_empty());
        // um arquivo por salvar no git também não é passado por cima
        run(&b, &["reset", "-q", "--hard", "HEAD~1"]);
        fs::write(b.join("um.txt"), "por commitar\n").unwrap();
        assert!(go(&b, &Move::Pull, "main").is_err());
        assert_eq!(fs::read_to_string(b.join("um.txt")).unwrap(), "por commitar\n");
    }

    #[test]
    fn a_branch_made_from_the_server_one_never_goes_to_it() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = pair(tmp.path());
        run(&a, &["switch", "-q", "-c", "nova", "--track", "origin/main"]);
        save(&a, "novo.txt", "x\n");
        let s = load(&a, None).0.unwrap();
        assert!(!s.sync.there && s.sync.ahead == 1);
        push(&a, "nova", &s.sync).unwrap();
        assert!(load(&a, None).0.unwrap().sync.there);
        fetch(&b, true).unwrap();
        assert_eq!(run(&b, &["rev-parse", "main"]), run(&b, &["rev-parse", "origin/main"]));
        // na outra cópia, ela aparece só no servidor, e abrir a traz
        let list = branches(&b);
        let nova = list.iter().find(|x| x.name == "nova").unwrap().clone();
        assert_eq!(nova.remote.as_deref(), Some("origin"));
        assert_eq!(list.iter().filter(|x| x.name == "main").count(), 1);
        go(&b, &Move::To(nova), "main").unwrap();
        assert!(b.join("novo.txt").exists() && load(&b, None).0.unwrap().sync.there);
    }

    #[test]
    fn switching_keeps_what_was_not_committed() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, _) = pair(tmp.path());
        go(&a, &Move::Create("outra".into()), "main").unwrap();
        save(&a, "um.txt", "na outra\n");
        fs::write(a.join("um.txt"), "por commitar\n").unwrap();
        let main = Branch { name: "main".into(), remote: None, at: 0. };
        assert!(go(&a, &Move::To(main.clone()), "outra").is_err());
        assert_eq!(fs::read_to_string(a.join("um.txt")).unwrap(), "por commitar\n");
        assert_eq!(load(&a, None).0.unwrap().branch, "outra");
        run(&a, &["restore", "um.txt"]);
        go(&a, &Move::To(main), "outra").unwrap();
        assert_eq!(load(&a, None).0.unwrap().branch, "main");
        for bad in ["-f", "a..b", "x~1", "main"] {
            assert!(go(&a, &Move::Create(bad.into()), "main").is_err(), "{bad}");
        }
    }

    #[test]
    fn discarding_touches_only_that_file() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, _) = pair(tmp.path());
        save(&a, "[x]*.txt", "antes\n");
        save(&a, "sai.txt", "sai\n");
        fs::write(a.join("[x]*.txt"), "depois\n").unwrap();
        fs::write(a.join("um.txt"), "fica\n").unwrap();
        fs::remove_file(a.join("sai.txt")).unwrap();
        run(&a, &["add", "-A"]);
        let all = load(&a, None).0.unwrap();
        for name in ["[x]*.txt", "sai.txt"] {
            discard(&all.top, all.changes.iter().find(|c| c.path == name).unwrap()).unwrap();
        }
        assert_eq!(fs::read_to_string(a.join("[x]*.txt")).unwrap(), "antes\n");
        assert_eq!(fs::read_to_string(a.join("sai.txt")).unwrap(), "sai\n");
        let left: Vec<_> = load(&a, None).0.unwrap().changes.iter().map(|c| c.path.clone()).collect();
        assert_eq!(left, ["um.txt"]);
    }

    #[test]
    fn a_folder_that_brings_programs_is_not_checked_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, _) = pair(tmp.path());
        assert!(trusted(&a));
        run(&a, &["config", "core.sshCommand", "touch x"]);
        assert!(!trusted(&a));
        run(&a, &["config", "--unset", "core.sshCommand"]);
        fs::write(a.join(".git/extra"), "[remote \"origin\"]\n\tuploadpack = touch x\n").unwrap();
        run(&a, &["config", "include.path", "extra"]);
        assert!(!trusted(&a));
        assert!(!trusted(tmp.path()));
    }

    #[test]
    fn starting_git_touches_nothing_else() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("novo");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("a.txt"), "a\n").unwrap();
        assert!(load(&dir, None).0.is_err());
        super::start(&dir).unwrap();
        let s = load(&dir, None).0.unwrap();
        assert!(!s.commits && s.sync.remote.is_none() && s.changes.len() == 1);
        assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "a\n");
        let home = Path::new("/home/eu");
        assert!(too_wide(home, Some(home)) && too_wide(Path::new("/"), Some(home)) && too_wide(home, None));
        assert!(!too_wide(Path::new("/home/eu/site"), Some(home)));
    }

    #[test]
    fn errors_say_what_to_do() {
        assert!(explain("fatal: could not read Username for 'https://github.com': terminal prompts disabled").contains("sign in"));
        assert_eq!(explain("error: algo\nhint: nada\n"), "algo");
        assert!(!explain("").is_empty());
        let files = "error: Your local changes to the following files would be overwritten by checkout:\n\ta.md\n\tb c.rs\nPlease commit";
        assert_eq!(explain(files), "Nothing was changed: a.md, b c.rs would be overwritten. Commit or discard first.");
    }
}
