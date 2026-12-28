//! Um terminal de verdade por chat: o `claude`, o `codex` ou o `agy` roda dentro de um tmux
//! só do app, com a configuração normal da pessoa. O que ela escreve vai para esse terminal;
//! a conversa vem do arquivo que o próprio agente grava, e os menus vêm da tela.
use crate::services::{End, Task};
use crate::backend::{Ev, short};
use serde_json::Value;
use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime};

const COLS: &str = "80";
const ROWS: &str = "50";

/// Conversas já ligadas a um chat, para dois chats na mesma pasta não pegarem a mesma.
static TAKEN: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

/// O que o terminal pede para escolher: o texto da tela e as linhas clicáveis.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Menu {
    pub lines: Vec<String>,
    /// linhas de `lines` que são opções
    pub options: Vec<usize>,
    /// posição da opção marcada em `options`
    pub selected: usize,
}

impl Menu {
    /// O endereço que a tela mostra, inteiro mesmo quando quebrado em várias linhas, e onde ele está.
    pub fn link(&self) -> Option<(std::ops::Range<usize>, String)> {
        let from = self.lines.iter().position(|l| l.trim().starts_with("https://"))?;
        let part = |l: &&String| !l.trim().is_empty() && !l.trim().contains(char::is_whitespace);
        let parts: Vec<&str> = self.lines[from..].iter().take_while(part).map(|l| l.trim()).collect();
        (!parts.is_empty()).then(|| (from..from + parts.len(), parts.concat()))
    }
}

pub enum Cmd {
    /// mensagem ou comando "/", como se fosse digitado
    Send(String),
    /// uma mensagem com imagens (os caminhos)
    SendWith(String, Vec<PathBuf>),
    /// texto colado numa tela do agente, sem dar Enter
    Paste(String),
    /// tecla com o nome do tmux (Up, Enter, Escape…) ou um caractere
    Key(String),
    /// escolhe a opção: anda até ela e confirma
    Pick(usize),
    /// abre (ligando antes, se preciso) ou fecha o microfone da ligação
    Mic(bool),
    /// fecha ou abre o microfone da ligação que já existe; mudo, ela não desliga sozinha
    Mute(bool),
    /// desliga a ligação
    HangUp,
    /// guarda a voz dele enquanto outro fala, ou toca o que ficou guardado
    Hold(bool),
}

/// Uma ligação com o agente, como a tela dele mostra.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Call {
    /// ainda abrindo: ninguém ouve e as teclas não valem
    pub connecting: bool,
    pub mic: bool,
    pub thinking: bool,
    pub speaking: bool,
    /// a fala dele está guardada, esperando a vez
    pub waiting: bool,
}

/// Ligação esquecida, com o microfone fechado e ninguém falando, desliga depois deste tempo.
const CALL_IDLE: Duration = Duration::from_secs(180);

fn read_call(agent: &str, line: &str) -> Option<Call> {
    let l = line.trim();
    let on = match agent {
        "claude" => l.contains("ctrl+x h to hang up"),
        "gemini" => agy_call(l),
        _ => l.starts_with("voice ●") || l.starts_with("voice ◌"),
    };
    let connecting = l.contains("connecting");
    on.then(|| Call { connecting, mic: !connecting && !l.contains("muted"), thinking: l.contains("thinking"), speaking: l.contains("speaking"), waiting: false })
}

/// O programa que toca a voz do Antigravity (`pw-cat --playback`, filho dele). Com o microfone
/// fechado a tela dele diz só "muted", mesmo falando; mas o tocador lê o som no ritmo em que toca,
/// então basta ver se a contagem de bytes lidos anda. Nenhum áudio é lido aqui.
struct Player {
    pid: Option<u32>,
    read: u64,
    /// última vez que andou
    moved: Option<Instant>,
    looked: Option<Instant>,
}

impl Player {
    /// Falhas curtas entre uma frase e outra não contam como silêncio.
    const GAP: Duration = Duration::from_millis(300);

    fn new() -> Self {
        Self { pid: None, read: 0, moved: None, looked: None }
    }

    /// Está tocando? `None`: não achou o tocador, vale o que a tela diz.
    fn playing(&mut self, root: u32) -> Option<bool> {
        if self.looked.is_none_or(|t| t.elapsed().as_millis() > 300) {
            self.looked = Some(Instant::now());
            let pid = find_player(root, 0);
            if pid != self.pid {
                self.pid = pid;
                self.read = pid.and_then(bytes_read).unwrap_or(0);
            }
        }
        let now = bytes_read(self.pid?)?;
        if now.saturating_sub(self.read) > 500 {
            self.moved = Some(Instant::now());
        }
        self.read = now;
        Some(self.moved.is_some_and(|t| t.elapsed() < Self::GAP))
    }
}

/// O processo e todos os que ele abriu.
fn family(root: u32) -> Vec<u32> {
    let mut all = vec![root];
    let mut i = 0;
    while i < all.len() && all.len() < 400 {
        all.extend(children(all[i]));
        i += 1;
    }
    all
}

fn children(pid: u32) -> Vec<u32> {
    // cada linha do processo tem a lista dos que ela abriu
    std::fs::read_dir(format!("/proc/{pid}/task"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|t| std::fs::read_to_string(t.path().join("children")).ok())
        .flat_map(|l| l.split_whitespace().filter_map(|k| k.parse().ok()).collect::<Vec<_>>())
        .collect()
}

/// Os sons que o agente está tocando. A voz do Codex sai de um programa só dele, que não nasce do
/// terminal.
fn streams(agent: &str, root: u32, all: &[serde_json::Value]) -> Vec<u64> {
    let family = family(root);
    let codex = |pid| agent == "codex" && std::fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|c| c.starts_with("codex-voice"));
    crate::relay::streams(all, |pid| family.contains(&pid) || codex(pid))
}

fn bytes_read(pid: u32) -> Option<u64> {
    std::fs::read_to_string(format!("/proc/{pid}/io")).ok()?.lines().find_map(|l| l.strip_prefix("rchar: ")?.parse().ok())
}

/// O tocador mais novo entre os descendentes do processo.
fn find_player(pid: u32, depth: u8) -> Option<u32> {
    let mut kids = children(pid);
    kids.sort_unstable();
    kids.into_iter().rev().find_map(|k| {
        let args = std::fs::read(format!("/proc/{k}/cmdline")).unwrap_or_default();
        let args: Vec<_> = args.split(|b| *b == 0).map(String::from_utf8_lossy).collect();
        let name = args[0].rsplit('/').next().unwrap_or("");
        let plays = matches!(name, "pw-play" | "paplay" | "aplay") || matches!(name, "pw-cat" | "pacat") && args.iter().any(|a| a == "--playback" || a == "-p");
        if plays { Some(k) } else if depth < 4 { find_player(k, depth + 1) } else { None }
    })
}

/// As teclas que fecham e abrem o microfone, e as que desligam.
fn call_keys(agent: &str, hang_up: bool) -> &'static [&'static str] {
    match (agent, hang_up) {
        ("claude", false) => &["C-x", "m"],
        ("claude", true) => &["C-x", "h"],
        ("gemini", false) => &["F6"],
        ("gemini", true) => &["F7"],
        (_, false) => &["F9"],
        (_, true) => &[],
    }
}

pub struct Term {
    tx: mpsc::Sender<Cmd>,
}

impl Term {
    pub fn open(id: &str, agent: &str, cwd: &str, session: Option<String>) -> (Term, smol::channel::Receiver<Ev>) {
        let (tx, rx) = mpsc::channel();
        let (ev_tx, ev_rx) = smol::channel::unbounded();
        let (id, agent, cwd) = (id.to_string(), agent.to_string(), cwd.to_string());
        std::thread::spawn(move || {
            let ev = |e: Ev| {
                let _ = ev_tx.send_blocking(e);
            };
            if let Err(e) = run(&id, &agent, &cwd, session, &rx, &ev) {
                ev(Ev::Closed(e));
            }
            let _ = tmux(&["kill-session", "-t", &format!("={id}")]);
        });
        (Term { tx }, ev_rx)
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }
}

// ---------------------------------------------------------------- tmux

fn socket(pid: u32) -> PathBuf {
    crate::store::data_dir().join(format!("terminal-{pid}.sock"))
}

fn tmux_at(sock: &Path, args: &[&str], input: Option<&str>) -> Result<String, String> {
    let mut cmd = Command::new("tmux");
    cmd.arg("-S").arg(sock).args(["-f", "/dev/null"]).args(args);
    // o app pode ter sido aberto de dentro de outro agente ou de outro tmux
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy();
        if k.starts_with("CLAUDE") || k.starts_with("TMUX") {
            cmd.env_remove(&*k);
        }
    }
    cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() });
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "tmux is needed to run the agents and was not found".to_string(),
        _ => format!("Could not start tmux: {e}"),
    })?;
    if let (Some(text), Some(mut pipe)) = (input, child.stdin.take()) {
        let _ = pipe.write_all(text.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(short(&String::from_utf8_lossy(&out.stderr), 300))
    }
}

fn tmux(args: &[&str]) -> Result<String, String> {
    tmux_at(&socket(std::process::id()), args, None)
}

/// Um caminho como o tmux o lê ao pé da letra: nele, `#(…)` executa um comando e um `;` no fim começa outro.
fn literal(path: &str) -> String {
    let path = path.replace('#', "##");
    path.strip_suffix(';').map(|p| format!("{p}\\;")).unwrap_or(path)
}

/// O vigia que fecha os agentes se o app for derrubado sem fechá-los.
fn guard(pid: u32, sock: &Path) -> String {
    let sock = crate::status::quote(&sock.display().to_string());
    literal(&format!("while kill -0 {pid} 2>/dev/null; do sleep 2; done; tmux -S {sock} kill-server"))
}

/// Abre um programa num terminal novo do tmux do app.
fn open_session(id: &str, cols: &str, cwd: &str, line: &[String]) -> Result<(), String> {
    std::fs::create_dir_all(crate::store::data_dir()).map_err(|e| e.to_string())?;
    let sock = socket(std::process::id());
    let guard = guard(std::process::id(), &sock);
    let folder = literal(cwd);
    let first = !sock.exists();
    let mut args: Vec<&str> = vec!["start-server"];
    for (k, v) in [("status", "off"), ("focus-events", "on"), ("escape-time", "0"), ("remain-on-exit", "on")] {
        args.extend([";", "set", "-g", k, v]);
    }
    args.extend([";", "new-session", "-d", "-s", id, "-x", cols, "-y", ROWS, "-c", &folder, "--"]);
    args.extend(line.iter().map(String::as_str));
    if first {
        args.extend([";", "run-shell", "-b", &guard]);
    }
    tmux(&args).map(|_| ())
}

/// Fecha todos os terminais deste app.
pub fn close_all() {
    let sock = socket(std::process::id());
    if sock.exists() {
        let _ = tmux(&["kill-server"]);
        let _ = std::fs::remove_file(sock);
    }
}

/// Fecha terminais que sobraram de um app que morreu sem fechar os dele.
pub fn sweep() {
    crate::status::sweep();
    for entry in std::fs::read_dir(crate::store::data_dir()).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let pid = name.strip_prefix("terminal-").and_then(|n| n.strip_suffix(".sock")).and_then(|n| n.parse::<u32>().ok());
        if let Some(pid) = pid
            && !Path::new(&format!("/proc/{pid}")).exists()
        {
            let _ = tmux_at(&entry.path(), &["kill-server"], None);
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

// ---------------------------------------------------------------- a tela

const MARKS: [char; 3] = ['❯', '›', '>'];

fn is_rule(line: &str) -> bool {
    let line = line.trim();
    line.chars().count() >= 40 && line.chars().all(|c| c == '─')
}

fn marked(line: &str) -> bool {
    let mut c = line.trim_start().chars();
    c.next().is_some_and(|m| MARKS.contains(&m)) && c.next().is_none_or(|s| s == ' ' || s == '\u{a0}')
}

/// A caixa de texto do agente: as linhas entre as duas réguas que a cercam.
fn input_box(lines: &[&str]) -> Option<(usize, usize)> {
    let rules: Vec<usize> = (0..lines.len()).filter(|i| is_rule(lines[*i])).collect();
    rules.windows(2).rev().find_map(|w| {
        let (a, b) = (w[0], w[1]);
        let box_ = &lines[a + 1..b];
        if box_.first()?.starts_with(MARKS) {
            return Some((a, b));
        }
        // com a voz ligada, o Codex põe o painel dela dentro da caixa, antes do texto
        let voice = box_.iter().find(|l| !l.is_empty())?.trim_start().starts_with("voice ");
        let text = box_.iter().position(|l| l.starts_with(MARKS))?;
        voice.then_some((a + text, b))
    })
}

/// A linha do Antigravity com uma ligação aberta: "● Live 03:08 · speaking · f6 mute · f7 hang up".
fn agy_call(line: &str) -> bool {
    // "f7 hang up" ou, desde a 1.6.4, "esc hang up"
    line.contains("● Live") && line.contains("hang up")
}

/// Um comando em segundo plano na lista do Antigravity: "● [02:41:15] sleep 14 running".
fn agy_task(line: &str) -> bool {
    line.trim_start().strip_prefix("● [").is_some_and(|l| l.as_bytes().get(8) == Some(&b']') && l.as_bytes()[2] == b':')
}

#[derive(Debug, PartialEq, Default)]
struct Screen {
    /// a caixa de texto está pronta para receber mensagem
    ready: bool,
    working: bool,
    /// o que está escrito na caixa
    typed: String,
    menu: Option<Menu>,
    model: Option<String>,
    voice: bool,
    call: Option<Call>,
}

fn read_screen(agent: &str, title: &str, text: &str) -> Screen {
    let mut lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    let found = input_box(&lines);
    let below = found.map_or(0, |(_, b)| b + 1);
    let tail = &lines[lines.len().saturating_sub(10)..];
    let last = lines.last().copied().unwrap_or("");
    let working = match agent {
        // com mensagem na fila, o rodapé dele muda, mas ele segue trabalhando
        "gemini" => last.starts_with("esc to cancel") || last.contains("edit queued messages"),
        "codex" => {
            title.starts_with(|c| ('\u{2800}'..='\u{28ff}').contains(&c)) || tail.iter().any(|l| l.contains("esc to interrupt"))
        }
        _ => tail.iter().any(|l| l.contains("esc to interrupt")),
    };
    // o Antigravity mantém a caixa e abre o menu embaixo dela; os outros trocam a caixa pelo menu
    let menu = match found {
        Some(_) if agent == "gemini" => {
            let mut area = lines[below.min(lines.len())..lines.len().saturating_sub(1).max(below)].to_vec();
            // o painel da ligação e a lista do que roda em segundo plano ("● [02:41:15] sleep 14
            // running") ficam nesse mesmo lugar, mas não pedem escolha nenhuma
            let call = area.iter().any(|l| agy_call(l));
            if call || area.iter().any(|l| agy_task(l)) {
                area.retain(|l| !agy_call(l) && !agy_task(l) && (l.is_empty() || l.chars().any(char::is_alphanumeric)));
            }
            (area.iter().filter(|l| !l.is_empty()).count() > 1)
                .then(|| menu_of(&area))
                // numa ligação, texto sem opção é conversa
                .filter(|m| !call || !m.options.is_empty())
        }
        Some(_) => None,
        None => {
            let from = menu_start(&lines);
            Some(menu_of(&lines[from..])).filter(|m| !m.lines.is_empty() && (!m.options.is_empty() || !working))
        }
    };
    let model = match agent {
        "codex" => lines[below..].iter().find_map(|l| l.split_once(" · Context")).map(|(m, _)| m.trim().to_string()),
        "gemini" if last.contains(" · ") && !last.contains("Navigate") => last.rsplit("   ").next().map(|m| {
            let parts: Vec<&str> = m.trim().split(" · ").filter(|p| !p.contains(['⚑', '['])).collect();
            parts[parts.len().saturating_sub(2)..].join(" · ")
        }),
        "claude" if chosen_model(&lines).is_some() => chosen_model(&lines),
        "claude" => lines.iter().take(4).find(|l| l.contains("██")).and_then(|_| {
            lines.iter().take(4).find_map(|l| l.split_once("▀  ")?.1.split_once(" · ")).map(|(m, _)| m.trim().to_string())
        }),
        _ => None,
    };
    let mut call = lines.iter().rev().take(12).find_map(|l| read_call(agent, l));
    // o Codex não escreve que está falando: mostra o volume da voz dele
    if let Some(c) = call.as_mut().filter(|_| agent == "codex") {
        let meter = lines.iter().rev().take(12).find_map(|l| l.trim_start().starts_with("mic ").then(|| l.rsplit("codex ").next()).flatten());
        c.speaking = meter.is_some_and(|m| m.chars().any(|c| ('▂'..='█').contains(&c)));
    }
    Screen {
        ready: found.is_some() && menu.is_none(),
        working: working && menu.is_none(),
        typed: found.map(|(a, b)| lines[a + 1..b].join(" ").trim_start_matches(MARKS).trim().to_string()).unwrap_or_default(),
        menu,
        model,
        voice: call.is_some(),
        call,
    }
}

/// Quantas imagens estão anexadas na caixa de texto.
fn pictures_in(agent: &str, text: &str) -> usize {
    if agent == "gemini" {
        // "▸ 📎 2 media attached (…)", em cima da caixa
        let line = text.lines().rev().find_map(|l| l.split_once(" media attached")?.0.rsplit(' ').next()?.parse().ok());
        return line.unwrap_or(0);
    }
    read_screen(agent, "", text).typed.matches("[Image #").count()
}

/// O modelo da última troca feita com `/model` no Claude, enquanto ela está na tela.
fn chosen_model(lines: &[&str]) -> Option<String> {
    let name = lines.iter().rev().find_map(|l| {
        let t = l.trim_start().strip_prefix('⎿')?.trim_start();
        t.strip_prefix("Set model to ").or_else(|| t.strip_prefix("Kept model as "))
    })?;
    let name = name.split(" and ").next()?.split(" for ").next()?.split(" with ").next()?.split(" (default)").next()?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Onde o menu começa: depois da última régua, ou do último trecho da conversa.
fn menu_start(lines: &[&str]) -> usize {
    let edge = |l: &str| {
        let t = l.trim();
        t.chars().count() >= 40 && t.chars().all(|c| matches!(c, '─' | '▔' | '━'))
    };
    if let Some(i) = lines.iter().rposition(|l| edge(l)) {
        return i + 1;
    }
    let sel = lines.iter().rposition(|l| marked(l)).unwrap_or(lines.len().saturating_sub(1));
    let talk = |l: &str| l.trim_start().starts_with(['•', '●', '▸', '✗', '■', '⎿']);
    let from = lines[..sel].iter().rposition(|l| talk(l)).map_or(0, |i| {
        // pula o resto do trecho, até a linha em branco
        i + lines[i..].iter().position(|l| l.is_empty()).unwrap_or(1)
    });
    from.min(sel).max(lines.len().saturating_sub(30).min(sel))
}

fn menu_of(area: &[&str]) -> Menu {
    let start = area.iter().position(|l| !l.is_empty()).unwrap_or(area.len());
    let end = area.iter().rposition(|l| !l.is_empty()).map_or(start, |i| i + 1);
    let lines: Vec<String> = area[start..end].iter().map(|l| l.to_string()).collect();
    let mut menu = Menu { lines, ..Default::default() };
    let Some(sel) = menu.lines.iter().rposition(|l| marked(l) && l.trim().chars().count() > 1) else { return menu };
    // as opções têm o texto na mesma coluna da marcada
    let indent = |l: &str| l.chars().take_while(|c| *c == ' ').count();
    let mark = indent(&menu.lines[sel]);
    let col = mark + 1 + menu.lines[sel].chars().skip(mark + 1).take_while(|c| *c == ' ').count();
    let label = |l: &str| l.chars().skip(col).collect::<String>();
    let numbered = |l: &str| label(l).split_once('.').is_some_and(|(n, _)| n.parse::<u8>().is_ok());
    let by_number = numbered(&menu.lines[sel]);
    let mut options = vec![sel];
    for step in [-1isize, 1] {
        let mut i = sel as isize + step;
        while let Some(l) = usize::try_from(i).ok().and_then(|i| menu.lines.get(i)) {
            match indent(l) {
                _ if l.is_empty() => break,
                n if n == col && !label(l).starts_with('↑') && (numbered(l) || !by_number) => options.push(i as usize),
                _ => {} // continuação da opção de cima
            }
            i += step;
        }
    }
    options.sort();
    menu.selected = options.iter().position(|i| *i == sel).unwrap_or(0);
    menu.options = options;
    menu
}

/// Um comando na lista "/" do agente: nome, descrição e se está marcado.
fn listed(line: &str) -> Option<(String, String, bool)> {
    let t = line.trim_start();
    let on = marked(line);
    let t = if on { t.trim_start_matches(MARKS).trim_start() } else { t };
    let (name, desc) = t.strip_prefix('/')?.split_once("  ")?;
    // alguns trazem o apelido junto: `/resume (switch)`
    let name = name.split(' ').next().unwrap_or(name);
    let ok = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || "-_:.".contains(c));
    ok.then(|| (name.to_string(), desc.trim().to_string(), on))
}

/// Todos os comandos "/" do agente nesta pasta, lidos da lista dele num terminal à parte.
/// Demora alguns segundos; `None` se ele não chegou a abrir (pasta sem confiança, por exemplo).
pub fn commands(agent: &str, cwd: &str) -> Option<Vec<(String, String)>> {
    let bin = match agent {
        "claude" => "claude",
        "codex" => "codex",
        "gemini" => "agy",
        _ => return None,
    };
    let id = format!("commands-{agent}-{}", SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).ok()?.as_nanos());
    let target = format!("={id}:");
    // bem largo, para cada comando caber em uma linha
    open_session(&id, "300", cwd, &[bin.into()]).ok()?;
    let shot = || tmux(&["capture-pane", "-p", "-t", &target]).unwrap_or_default();
    let wait = |ms| std::thread::sleep(Duration::from_millis(ms));
    let mut found: Vec<(String, String)> = vec![];
    let ready = (0..40).any(|_| {
        wait(300);
        read_screen(agent, "", &shot()).ready
    });
    if ready {
        wait(1000);
        let _ = tmux(&["send-keys", "-t", &target, "-l", "/"]);
        wait(1000);
        let mut idle = 0;
        // para quando algumas voltas seguidas não trazem nada novo (a lista recomeça ou acaba)
        while idle < 12 && found.len() < 600 {
            let before = found.len();
            for (name, desc, _) in shot().lines().filter_map(listed) {
                if !found.iter().any(|(n, _)| *n == name) {
                    found.push((name, desc));
                }
            }
            idle = if found.len() == before { idle + 1 } else { 0 };
            let _ = tmux(&["send-keys", "-t", &target, "Down"]);
            wait(35);
        }
    }
    let _ = tmux(&["kill-session", "-t", &format!("={id}")]);
    (!found.is_empty()).then_some(found)
}

// ---------------------------------------------------------------- a conversa gravada

fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}

fn dirs(path: PathBuf) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(path).into_iter().flatten().flatten().map(|e| e.path())
}

fn agy_file(id: &str) -> PathBuf {
    home().join(".gemini/antigravity-cli/brain").join(id).join(".system_generated/logs/transcript.jsonl")
}

/// O arquivo de uma conversa que já tem número.
fn find_session(agent: &str, id: &str) -> Option<PathBuf> {
    match agent {
        "claude" => dirs(home().join(".claude/projects")).map(|d| d.join(format!("{id}.jsonl"))).find(|p| p.exists()),
        "codex" => codex_files().into_iter().find(|p| p.to_string_lossy().ends_with(&format!("{id}.jsonl"))),
        _ => Some(agy_file(id)).filter(|p| p.exists()),
    }
}

fn codex_files() -> Vec<PathBuf> {
    let base = std::env::var_os("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".codex"));
    dirs(base.join("sessions")).flat_map(dirs).flat_map(dirs).flat_map(dirs).collect()
}

/// A conversa nova deste terminal: gravada depois que ele abriu, na mesma pasta, com o texto enviado.
fn find_new(agent: &str, cwd: &str, since: SystemTime, sent: &str) -> Option<(PathBuf, String)> {
    let files: Vec<PathBuf> = match agent {
        "codex" => codex_files(),
        "gemini" => dirs(home().join(".gemini/antigravity-cli/brain"))
            .filter_map(|d| Some(agy_file(d.file_name()?.to_str()?)))
            .collect(),
        _ => return None,
    };
    let mut taken = TAKEN.lock().ok()?;
    let taken = taken.get_or_insert_default();
    // começou por voz: o histórico do Antigravity diz em qual conversa o comando foi dado
    if agent == "gemini" && sent.starts_with("/voice") {
        let history = std::fs::read_to_string(home().join(".gemini/antigravity-cli/history.jsonl")).ok()?;
        let since = since.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_millis() as u64;
        let id = agy_called(&history, cwd, since).into_iter().find(|id| !taken.contains(&agy_file(id)))?;
        // o arquivo só nasce quando a voz passa o primeiro pedido ao agente
        taken.insert(agy_file(&id));
        return Some((agy_file(&id), id));
    }
    for file in files {
        let fresh = file.metadata().and_then(|m| m.created()).is_ok_and(|t| t >= since);
        if !fresh || taken.contains(&file) {
            continue;
        }
        let Ok(body) = std::fs::read_to_string(&file) else { continue };
        let rows: Vec<Value> = body.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        let id = match agent {
            "codex" => {
                let Some(meta) = rows.first().map(|r| &r["payload"]) else { continue };
                // agentes auxiliares do Codex também gravam conversas nesta pasta
                if meta["cwd"] != cwd || meta["source"].is_object() {
                    continue;
                }
                text(&meta["id"]).to_string()
            }
            _ => file.ancestors().nth(3).and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy().into_owned(),
        };
        // começou por voz: não há texto digitado para comparar
        let by_voice = agent == "codex"
            && sent.starts_with("/voice")
            && rows.iter().any(|r| r["payload"]["type"] == "realtime_session_started");
        let mine = by_voice || rows.iter().flat_map(|r| read_line(agent, r)).any(|e| matches!(e, Ev::User(t) if same(&t, sent)));
        if mine && !id.is_empty() {
            taken.insert(file.clone());
            return Some((file, id));
        }
    }
    None
}

/// As conversas do Antigravity em que se pediu voz nesta pasta desde `since` (em milissegundos).
fn agy_called(history: &str, cwd: &str, since: u64) -> Vec<String> {
    let rows = history.lines().rev().filter_map(|l| serde_json::from_str::<Value>(l).ok());
    rows.take_while(|r| r["timestamp"].as_u64().is_none_or(|t| t >= since))
        .filter(|r| r["workspace"] == cwd && text(&r["display"]).starts_with("/voice"))
        .filter_map(|r| r["conversationId"].as_str().map(String::from))
        .collect()
}

/// O mesmo texto, sem contar espaços e quebras.
pub fn same(a: &str, b: &str) -> bool {
    a.split_whitespace().eq(b.split_whitespace())
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn between<'a>(s: &'a str, tag: &str) -> Option<&'a str> {
    let (_, rest) = s.split_once(&format!("<{tag}>"))?;
    Some(rest.split_once(&format!("</{tag}>")).map_or(rest, |(t, _)| t))
}

/// Tira as cores do terminal (ESC [ … letra).
fn plain(s: &str) -> String {
    no_colors(s).trim().to_string()
}

/// Como `plain`, sem mexer nos espaços e quebras das pontas.
pub fn no_colors(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\u{1b}' {
            out.push(c);
        } else if it.next() == Some('[') {
            for c in it.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        }
    }
    out
}

/// Uma linha da conversa gravada, no que o app mostra.
fn read_line(agent: &str, o: &Value) -> Vec<Ev> {
    let all = match agent {
        "claude" => claude_line(o),
        "codex" => codex_line(o),
        _ => agy_line(o),
    };
    all.into_iter().map(|e| if let Ev::User(t) = e { Ev::User(crate::attach::untag(&t)) } else { e }).collect()
}

fn say(t: &str) -> Vec<Ev> {
    if t.trim().is_empty() { vec![] } else { vec![Ev::Block, Ev::Text(t.trim().into())] }
}

/// `claude-opus-5-6` vira `Opus 5.6`, como no terminal.
fn claude_model(id: &str) -> String {
    let mut parts = id.trim_start_matches("claude-").split('-');
    let name = parts.next().unwrap_or("");
    let version: Vec<&str> = parts.take_while(|p| p.len() < 3 && p.parse::<u8>().is_ok()).collect();
    let name: String = name.chars().take(1).flat_map(char::to_uppercase).chain(name.chars().skip(1)).collect();
    if version.is_empty() { id.into() } else { format!("{name} {}", version.join(".")) }
}

fn claude_user(t: &str) -> Vec<Ev> {
    if let Some(out) = between(t, "local-command-stdout") {
        let out = plain(out);
        return match out.lines().count() {
            0 => vec![],
            1 => vec![Ev::Info(out.replace('`', ""))],
            _ => vec![Ev::Block, Ev::Text(format!("```\n{out}\n```"))],
        };
    }
    if t.starts_with("[Request interrupted") {
        return vec![];
    }
    // avisos do próprio Claude Code vêm entre etiquetas; a fala da pessoa fica fora delas
    let mut rest = t.trim();
    while let Some(tag) = rest.strip_prefix('<').and_then(|r| r.split(['>', ' ']).next())
        && let Some((_, after)) = rest.split_once(&format!("</{tag}>"))
    {
        rest = after.trim();
    }
    if rest.is_empty() || rest.starts_with('<') { vec![] } else { vec![Ev::User(rest.into())] }
}

/// Uma fala da ligação do Claude: "[TALK …]\nUser (voice): …" (a linha entre colchetes nem sempre vem).
fn claude_talk(t: &str) -> Option<Ev> {
    let t = t.trim();
    let t = if t.starts_with("[TALK FROM") { t.split_once('\n')?.1.trim_start() } else { t };
    let (user, words) = match t.strip_prefix("User (voice):") {
        Some(w) => (true, w),
        None => (false, t.strip_prefix("Claude (voice):")?),
    };
    let words = words.trim();
    (!words.is_empty()).then(|| Ev::Talk(user, words.into()))
}

/// O fim de um comando em segundo plano, no aviso que o Claude Code grava.
fn claude_ended(t: &str) -> Option<Ev> {
    let note = between(t.trim_start().strip_prefix("<task-notification>").map(|_| t)?, "task-notification")?;
    let end = match between(note, "status")?.trim() {
        "completed" => End::Done,
        "failed" => End::Failed,
        "killed" | "stopped" => End::Stopped,
        _ => return None,
    };
    Some(Ev::Task(Task::Off(between(note, "task-id")?.trim().into(), end)))
}

/// O que o resultado de uma ferramenta diz sobre comandos em segundo plano.
fn claude_task(asked: &str, r: &Value) -> Option<Ev> {
    if let (Some(id), Some(path)) = (r["backgroundTaskId"].as_str(), r["backgroundOutputPath"].as_str()) {
        return Some(Ev::Task(Task::On(asked.into(), id.into(), path.into())));
    }
    // o próprio Claude parou
    let stopped = text(&r["message"]).starts_with("Successfully stopped");
    r["task_id"].as_str().filter(|_| stopped).map(|id| Ev::Task(Task::Off(id.into(), End::Stopped)))
}

fn claude_line(o: &Value) -> Vec<Ev> {
    match (text(&o["type"]), text(&o["subtype"])) {
        ("system", "voice_call_talk") => return claude_talk(text(&o["content"])).into_iter().collect(),
        ("ai-title", _) => return vec![Ev::Title(text(&o["aiTitle"]).into())],
        ("queue-operation", _) => return claude_ended(text(&o["content"])).into_iter().collect(),
        _ => {}
    }
    if o["isSidechain"] == true || o["isMeta"] == true || o["isCompactSummary"] == true {
        return vec![];
    }
    let content = &o["message"]["content"];
    match text(&o["type"]) {
        "assistant" => {
            let mut out = vec![];
            let model = text(&o["message"]["model"]);
            if !model.is_empty() && !model.starts_with('<') {
                out.push(Ev::Model(claude_model(model)));
            }
            let u = &o["message"]["usage"];
            let n: u64 = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"]
                .iter()
                .filter_map(|k| u[*k].as_u64())
                .sum();
            if n > 0 {
                out.push(Ev::Context(n));
            }
            for c in list(content) {
                match text(&c["type"]) {
                    // aviso que o próprio Claude Code grava ao retomar uma conversa
                    "text" if model.starts_with('<') && text(&c["text"]).starts_with("No response requested") => {}
                    "text" => out.extend(say(text(&c["text"]))),
                    "tool_use" => {
                        let (name, i) = (text(&c["name"]), &c["input"]);
                        let arg = ["file_path", "pattern", "url", "query", "description"].iter().find_map(|k| i[*k].as_str());
                        if crate::chart::is_tool(name) {
                            out.push(Ev::Tool(format!("Chart {}", short(text(&i["title"]), 90)).trim().into()));
                            out.push(Ev::Chart(Box::new(crate::chart::Chart::new(text(&c["id"]), i))));
                            continue;
                        }
                        if name == "Bash" {
                            out.push(Ev::Task(Task::Asked(text(&c["id"]).into(), text(&i["command"]).into())));
                        }
                        out.push(Ev::Tool(match name {
                            "Bash" => format!("$ {}", short(text(&i["command"]), 110)),
                            _ => format!("{name} {}", short(arg.unwrap_or(""), 90)).trim().into(),
                        }));
                    }
                    _ => {}
                }
            }
            out
        }
        "user" => match content {
            Value::String(t) => claude_ended(t).into_iter().chain(claude_user(t)).collect(),
            parts => {
                let mut out = vec![];
                for c in list(parts) {
                    if c["type"] == "tool_result" {
                        out.extend(claude_task(text(&c["tool_use_id"]), &o["toolUseResult"]));
                    }
                    if c["type"] == "text" {
                        out.extend(claude_user(text(&c["text"])));
                    } else if c["type"] == "tool_result" && c["is_error"] == true {
                        let why = match &c["content"] {
                            Value::String(s) => s.clone(),
                            parts => list(parts).filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join(" "),
                        };
                        out.push(Ev::ToolErr(short(&plain(&why), 300)));
                    } else if c["type"] == "tool_result" && o["toolUseResult"][0]["_meta"]["easel"].is_object() {
                        let note = list(&c["content"]).filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join("\n");
                        out.push(Ev::ChartDone(text(&c["tool_use_id"]).into(), note));
                    }
                }
                out
            }
        },
        "system" => match text(&o["subtype"]) {
            "local_command" => claude_user(text(&o["content"])),
            "informational" => vec![Ev::Info(plain(text(&o["content"])))],
            "compact_boundary" => vec![Ev::Info("Conversation compacted".into())],
            _ => vec![],
        },
        _ => vec![],
    }
}

fn codex_line(o: &Value) -> Vec<Ev> {
    let p = &o["payload"];
    match (text(&o["type"]), text(&p["type"])) {
        ("event_msg", "token_count") => {
            p["info"]["last_token_usage"]["total_tokens"].as_u64().map(Ev::Context).into_iter().collect()
        }
        // conversa por voz
        ("realtime_item", "transcript_segment") => match text(&p["role"]) {
            "user" => vec![Ev::Spoken(text(&p["text"]).trim().into())],
            _ => say(text(&p["text"])),
        },
        ("event_msg", "error") => vec![Ev::Error(short(text(&p["message"]), 400))],
        ("event_msg", "item_completed") => {
            let item = &p["item"];
            let words = || list(&item["content"]).filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n");
            match text(&item["type"]) {
                // a voz repassa ao agente o que já apareceu como fala
                "UserMessage" if words().trim_start().starts_with("<realtime_delegation>") => vec![],
                "UserMessage" => vec![Ev::User(words())],
                "AgentMessage" => say(&words()),
                "Plan" => say(text(&item["text"])),
                "CommandExecution" => {
                    let parsed: Vec<&str> = list(&item["parsed_cmd"]).filter_map(|c| c["cmd"].as_str()).collect();
                    let cmd = if parsed.is_empty() {
                        list(&item["command"]).last().map(text).unwrap_or("").to_string()
                    } else {
                        parsed.join(" && ")
                    };
                    let mut out = vec![Ev::Tool(format!("$ {}", short(&cmd, 110)))];
                    let code = item["exit_code"].as_i64().unwrap_or(0);
                    if code != 0 {
                        out.push(Ev::ToolErr(format!("exit {code}: {}", short(&plain(text(&item["aggregated_output"])), 300))));
                    }
                    out
                }
                "FileChange" => {
                    let files: Vec<&String> = item["changes"].as_object().into_iter().flatten().map(|(k, _)| k).collect();
                    files.into_iter().map(|f| Ev::Tool(format!("Edit {}", short(f, 100)))).collect()
                }
                "WebSearch" => vec![Ev::Tool(format!("Search {}", short(text(&item["query"]), 100)))],
                "McpToolCall" => vec![Ev::Tool(format!("{} {}", text(&item["server"]), text(&item["tool"])))],
                "ContextCompaction" => vec![Ev::Info("Conversation compacted".into())],
                _ => vec![],
            }
        }
        _ => vec![],
    }
}

/// Um pedido ao Antigravity. Numa ligação, ele traz as instruções da voz e as falas desde o pedido anterior.
fn agy_user(t: &str) -> Vec<Ev> {
    // as instruções citam a etiqueta das falas, então saem primeiro
    let (before, rest) = t.split_once("<voice_instructions>").map_or(("", t), |(a, b)| {
        (a, b.split_once("</voice_instructions>").map_or("", |(_, r)| r))
    });
    let Some((middle, talk)) = rest.split_once("<talker_agent_context>") else {
        return vec![Ev::User(format!("{before}{rest}").trim().into())];
    };
    let (talk, after) = talk.split_once("</talker_agent_context>").unwrap_or((talk, ""));
    let mut said: Vec<(bool, String)> = vec![];
    let mut again = false;
    for line in talk.lines() {
        // [2026-12-24T01:10:07-08:00] user: "…"
        let start = line.strip_prefix('[').and_then(|l| l.split_once("] ")).and_then(|(_, l)| {
            l.strip_prefix("user: ").map(|w| (true, w)).or_else(|| l.strip_prefix("talker: ").map(|w| (false, w)))
        });
        match (start, said.last_mut()) {
            (Some((user, words)), _) => {
                again = false;
                said.push((user, words.into()));
            }
            // sem a hora na frente, é a mesma fala traduzida para o inglês
            (None, _) if again || line.starts_with("user: \"") || line.starts_with("talker: \"") => again = true,
            (None, Some((_, words))) => {
                words.push('\n');
                words.push_str(line);
            }
            _ => {}
        }
    }
    let mut out: Vec<Ev> = said
        .into_iter()
        .map(|(user, w)| {
            let w = w.trim();
            let words = serde_json::from_str::<String>(w).unwrap_or_else(|_| w.trim_matches('"').into());
            (user, words.trim().to_string())
        })
        .filter(|(_, w)| !w.is_empty())
        .map(|(user, w)| Ev::Talk(user, w))
        .collect();
    // o que foi digitado durante a ligação
    let typed = format!("{before}{middle}{after}");
    out.push(if typed.trim().is_empty() { Ev::Busy } else { Ev::User(typed.trim().into()) });
    out
}

/// O Antigravity passa o pedido ao agente no meio da frase da voz; o resto vem no pedido seguinte.
/// `cut` guarda a frase que ficou pela metade.
fn agy_join(cut: &mut String, e: Ev) -> Ev {
    let Ev::Talk(user, t) = e else { return e };
    let more = !user && !cut.is_empty();
    let whole = user || t.ends_with(['.', '!', '?', '…']);
    *cut = if whole { String::new() } else if more { format!("{cut} {t}") } else { t.clone() };
    if more { Ev::TalkMore(t) } else { Ev::Talk(user, t) }
}

fn agy_calls_file(id: &str) -> PathBuf {
    home().join(".gemini/antigravity-cli/voice_chats").join(format!("{id}.json"))
}

fn agy_calls(id: &str) -> Vec<Value> {
    let file = std::fs::read(agy_calls_file(id)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    file.map(|v| list(&v["chats"]).filter(|c| c["stoppedAt"].is_string()).cloned().collect()).unwrap_or_default()
}

/// O fim de uma ligação: o que foi dito depois do último pedido ao agente, que não está na conversa.
fn agy_call_end(call: &Value, cut: &mut String) -> Vec<Ev> {
    let lines: Vec<&Value> = list(&call["lines"]).collect();
    let from = lines.iter().rposition(|l| l["role"] == "ROLE_HANDOFF").map_or(0, |i| i + 1);
    let mut out = vec![];
    let cut = std::mem::take(cut);
    let full = lines[..from].iter().rev().find(|l| l["role"] == "ROLE_VOICE").map_or("", |l| text(&l["text"]));
    if let Some(more) = full.strip_prefix(cut.as_str()).filter(|m| !cut.is_empty() && !m.trim().is_empty()) {
        out.push(Ev::TalkMore(more.trim().into()));
    }
    out.extend(lines[from..].iter().filter_map(|l| {
        let words = text(&l["text"]).trim();
        let user = match text(&l["role"]) {
            "ROLE_USER" => true,
            "ROLE_VOICE" => false,
            _ => return None,
        };
        (!words.is_empty()).then(|| Ev::Talk(user, words.into()))
    }));
    out
}

fn agy_line(o: &Value) -> Vec<Ev> {
    match text(&o["type"]) {
        "USER_INPUT" => {
            let t = text(&o["content"]);
            agy_user(between(t, "USER_REQUEST").unwrap_or(t))
        }
        "PLANNER_RESPONSE" => {
            let mut out = vec![];
            let n: u64 =
                ["input_tokens", "cache_read_tokens", "output_tokens"].iter().filter_map(|k| o[*k].as_u64()).sum();
            if n > 0 {
                out.push(Ev::Context(n));
            }
            out.extend(say(text(&o["content"])));
            for c in list(&o["tool_calls"]) {
                // os argumentos vêm como JSON dentro de texto
                let arg = |k: &str| serde_json::from_str::<String>(text(&c["args"][k])).unwrap_or(text(&c["args"][k]).into());
                out.push(Ev::Tool(match arg("CommandLine") {
                    cmd if !cmd.is_empty() => format!("$ {}", short(&cmd, 110)),
                    _ => short(&format!("{} {}", text(&c["name"]), arg("toolSummary")), 110),
                }));
            }
            out
        }
        _ => vec![],
    }
}

/// Lê o que foi acrescentado a um arquivo, uma linha inteira por vez.
struct Tail {
    path: PathBuf,
    at: u64,
}

impl Tail {
    fn next(&mut self) -> Vec<Value> {
        let mut buf = vec![];
        let read = std::fs::File::open(&self.path)
            .and_then(|mut f| f.seek(SeekFrom::Start(self.at)).and_then(|_| f.read_to_end(&mut buf)));
        let Some(end) = read.ok().and_then(|_| buf.iter().rposition(|b| *b == b'\n')) else { return vec![] };
        self.at += end as u64 + 1;
        buf[..end].split(|b| *b == b'\n').filter_map(|l| serde_json::from_slice(l).ok()).collect()
    }
}

// ---------------------------------------------------------------- o vai e vem

/// O que o Claude precisa saber sobre onde a conversa aparece. O Claude Code grava isso no
/// começo da conversa: nas antigas, só passa a valer depois que ela é compactada.
const MELVEN: &str = "The person reads this conversation in Melven, a desktop app, not in the terminal. \
Charts drawn with the chart tool appear right in the chat: pass the rows in `data`, so the app can draw them. \
Local PNG, JPG and WebP images appear in the chat when your reply contains their file path. \
So do not open an image viewer, browser or other program (xdg-open and the like) to show a chart or an image, \
and do not make an image file of a chart that the chart tool can draw, unless the person asks for it.";

/// Uma mensagem esperando a vez, com os caminhos das imagens dela.
struct Msg {
    t: String,
    pictures: Vec<PathBuf>,
}

impl<T: Into<String>> From<T> for Msg {
    fn from(t: T) -> Self {
        Msg { t: t.into(), pictures: vec![] }
    }
}

impl std::ops::Deref for Msg {
    type Target = str;
    fn deref(&self) -> &str {
        &self.t
    }
}

fn run(
    id: &str,
    agent: &str,
    cwd: &str,
    session: Option<String>,
    rx: &mpsc::Receiver<Cmd>,
    ev: &dyn Fn(Ev),
) -> Result<(), String> {
    if !Path::new(cwd).is_dir() {
        return Err(format!("Folder not found: {cwd}"));
    }
    let since = SystemTime::now();
    let mut session = session;
    let mut tail = None;
    let mut line: Vec<String> = vec![];
    match (agent, &session) {
        ("claude", Some(s)) => line.extend(["claude", "--resume", s].map(String::from)),
        ("claude", None) => {
            let new = std::fs::read_to_string("/proc/sys/kernel/random/uuid").map_err(|e| e.to_string())?;
            line.extend(["claude", "--session-id", new.trim()].map(String::from));
            session = Some(new.trim().into());
            tail = None;
        }
        ("codex", Some(s)) => line.extend(["codex", "resume", s].map(String::from)),
        ("codex", None) => line.push("codex".into()),
        (_, Some(s)) => line.extend(["agy", "--conversation", s].map(String::from)),
        _ => line.push("agy".into()),
    }
    if agent == "claude" {
        line.extend(["--append-system-prompt", MELVEN].map(String::from));
        line.extend(crate::status::claude_args(cwd, session.as_deref().unwrap_or("nova")));
    }
    // uma conversa retomada já está no chat: só interessa o que vier depois
    if let Some(path) = session.as_deref().and_then(|s| find_session(agent, s)) {
        let at = path.metadata().map(|m| m.len()).unwrap_or(0);
        if let Ok(mut t) = TAKEN.lock() {
            t.get_or_insert_default().insert(path.clone());
        }
        tail = Some(Tail { path, at });
    }
    // ligações do Antigravity já mostradas, e a frase da voz que ficou pela metade
    let mut calls = session.as_deref().filter(|_| agent == "gemini").map_or(0, |s| agy_calls(s).len());
    let mut calls_at: Option<SystemTime> = None;
    let mut cut = String::new();
    open_session(id, COLS, cwd, &line)?;

    let target = format!("={id}:");
    let key = |k: &str| tmux(&["send-keys", "-t", &target, k]).map(|_| ());
    let mut queue: Vec<Msg> = vec![];
    // último texto enviado, para achar a conversa nova e conferir se o Enter pegou
    let mut sent: Option<(String, Instant)> = None;
    let mut last = String::new();
    let mut retried = true;
    let mut busy = false;
    let mut quiet = Instant::now();
    let mut had_menu = false;
    let mut menu: Option<Menu> = None;
    let mut seen_menu: Option<Menu> = None;
    let mut model: Option<String> = None;
    let mut looked = Instant::now();
    let mut opened = false;
    let mut voice = false;
    let mut hot = Instant::now();
    let mut call = Call::default();
    let mut player = Player::new();
    // as falas da ligação do Antigravity, e as mensagens escritas, que não são falas
    let mut live = crate::talk::Live::default();
    let mut typed: Vec<String> = vec![];
    // as da ligação do Claude; as de uma conversa retomada já estão no chat
    let mut held = crate::talk::Held::default();
    if let Some(t) = tail.as_ref().filter(|_| agent == "claude") {
        for o in (Tail { path: t.path.clone(), at: 0 }).next() {
            claude_line(&o).into_iter().for_each(|e| {
                held.settle(e);
            });
        }
    }
    // esperando a vez de falar, e quando procurou os sons dele
    let mut relay: Option<(crate::relay::Relay, Instant)> = None;
    let mut root = 0;
    // como o microfone deve ficar (só depois que a pessoa segurou para falar)
    let mut mic: Option<bool> = None;
    let mut pressed: Option<Instant> = None;
    // pedido pelo botão de mudo: feito uma vez, não insiste mais
    let mut muting = false;
    let mut dialled: Option<Instant> = None;
    let mut worked = Instant::now();
    // recusas da ligação que estão na tela, e quantas seguidas
    let (mut refused, mut refusals) = (0, 0);
    let mut ready_at: Option<Instant> = None;
    let mut idle = Instant::now();
    loop {
        let active = busy || menu.is_some() || !queue.is_empty() || since.elapsed().is_ok_and(|d| d.as_secs() < 15);
        // logo depois de uma tecla, relê a tela sem parar para a resposta aparecer na hora
        let pause = if Instant::now() < hot { 12 } else if voice { 60 } else if active { 150 } else { 400 };
        let mut next = match rx.recv_timeout(Duration::from_millis(pause)) {
            Ok(cmd) => Some(cmd),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
        };
        while let Some(cmd) = next {
            match cmd {
                Cmd::Send(t) => queue.push(t.into()),
                Cmd::SendWith(t, pictures) => queue.push(Msg { t, pictures }),
                Cmd::Mic(open) => {
                    // soltou antes de a ligação existir: não liga mais
                    if !open && !voice {
                        queue.retain(|t| !t.starts_with("/voice"));
                    }
                    (mic, pressed, muting) = (Some(open), None, false);
                }
                Cmd::Mute(shut) => {
                    if voice {
                        (mic, pressed, muting) = (Some(!shut), None, true);
                    }
                }
                Cmd::Hold(on) => {
                    if on && relay.is_none() {
                        relay = crate::relay::Relay::new().map(|r| (r, Instant::now()));
                    }
                    if let Some((r, _)) = &relay {
                        r.play(!on);
                    }
                }
                Cmd::HangUp => {
                    mic = None;
                    if voice && agent == "codex" {
                        queue.insert(0, "/voice stop".into());
                    } else if voice {
                        for k in call_keys(agent, true) {
                            key(k)?;
                        }
                    }
                }
                Cmd::Paste(t) => {
                    tmux_at(&socket(std::process::id()), &["load-buffer", "-b", id, "-"], Some(&t))?;
                    tmux(&["paste-buffer", "-p", "-d", "-b", id, "-t", &target])?;
                }
                Cmd::Key(k) if k.chars().count() == 1 => {
                    // sozinho, o `;` separaria dois comandos do tmux
                    let k = if k == ";" { "\\;" } else { &k };
                    tmux(&["send-keys", "-t", &target, "-l", k])?;
                }
                Cmd::Key(k) => key(&k)?,
                Cmd::Pick(to) => {
                    if let Some(m) = menu.as_ref().filter(|m| to < m.options.len()) {
                        let step = if to < m.selected { "Up" } else { "Down" };
                        for _ in 0..to.abs_diff(m.selected) {
                            key(step)?;
                            std::thread::sleep(Duration::from_millis(15));
                        }
                        key("Enter")?;
                    }
                }
            }
            hot = Instant::now() + Duration::from_millis(500);
            next = rx.try_recv().ok();
        }

        let shot = tmux(&["display-message", "-p", "-t", &target, "#{pane_dead} #{pane_pid} #{pane_title}", ";", "capture-pane", "-p", "-t", &target])?;
        let (head, body) = shot.split_once('\n').unwrap_or((&shot, ""));
        let (dead, title) = head.split_once(' ').unwrap_or((head, ""));
        let (pid, title) = title.split_once(' ').unwrap_or((title, ""));
        root = pid.parse().unwrap_or(root);
        // ele pode abrir outro som enquanto espera
        if let Some((r, looked)) = relay.as_mut().filter(|r| r.1.elapsed().as_millis() > r.0.every()) {
            let all = crate::relay::dump();
            r.take(&streams(agent, root, &all), &all);
            *looked = Instant::now();
        }
        let mut s = read_screen(agent, title, body);
        if let Some(c) = s.call.as_mut().filter(|c| agent == "gemini" && !c.connecting)
            && let Some(on) = pid.parse().ok().and_then(|pid| player.playing(pid))
        {
            c.speaking = on;
        }
        if relay.as_ref().is_some_and(|(r, _)| s.call.is_none() || r.done()) {
            relay = None;
        }
        // o que se ouve é a voz guardada, não a que ele está dizendo agora
        if let (Some(c), Some((r, _))) = (s.call.as_mut(), &relay) {
            (c.speaking, c.waiting) = (r.speaking(), r.waiting());
        }
        // enquanto o agente abre, a tela de entrada dele não é um menu
        if !opened && since.elapsed().is_ok_and(|d| d.as_secs() < 10) && s.menu.as_ref().is_some_and(|m| m.options.is_empty()) {
            s.menu = None;
        }

        // a conversa
        if tail.is_none() && looked.elapsed().as_millis() > 300 {
            looked = Instant::now();
            let found = match (&session, agent) {
                (Some(s), _) => find_session(agent, s).map(|p| (p, s.clone())),
                _ if last.is_empty() => None,
                _ => find_new(agent, cwd, since, &last),
            };
            if let Some((path, s)) = found {
                ev(Ev::Session(s.clone()));
                session = Some(s);
                tail = Some(Tail { path, at: 0 });
            }
        }
        // o fim da ligação é visto antes de ler a conversa: assim o último pedido já está nela
        let ended = session.as_deref().filter(|_| agent == "gemini").and_then(|s| {
            let at = agy_calls_file(s).metadata().and_then(|m| m.modified()).ok();
            (at.is_some() && at != calls_at).then(|| {
                calls_at = at;
                agy_calls(s)
            })
        });
        let mut news: Vec<Ev> =
            tail.iter_mut().flat_map(Tail::next).flat_map(|o| read_line(agent, &o)).map(|e| agy_join(&mut cut, e)).collect();
        if let Some(all) = ended {
            news.extend(all.iter().skip(calls).flat_map(|c| agy_call_end(c, &mut cut)));
            calls = calls.max(all.len());
        }
        if agent == "gemini" {
            for e in &news {
                if let Ev::Text(t) = e {
                    live.wrote(t);
                }
            }
            // a tela mostra as falas na hora; a gravação, só depois
            let mut now = vec![];
            if s.voice && !voice {
                live.restart();
            }
            if s.voice && s.ready {
                let lines: Vec<&str> = body.lines().map(str::trim_end).collect();
                if let Some((end, _)) = input_box(&lines) {
                    let quiet = !s.working && worked.elapsed().as_millis() > 1000;
                    now = live.read(&lines[..end], &typed, quiet);
                }
            }
            news = now.into_iter().chain(news.into_iter().filter_map(|e| live.settle(e))).collect();
        }
        if agent == "claude" {
            // enquanto trabalha, ele mostra as falas mas não as grava
            let now = if s.voice { held.read(&body.lines().map(str::trim_end).collect::<Vec<_>>(), s.working) } else { vec![] };
            news = now.into_iter().chain(news.into_iter().filter_map(|e| held.settle(e))).collect();
        }
        let grew = !news.is_empty();
        // conversa que não saiu do input também precisa de um fim
        if !busy && news.iter().any(|e| matches!(e, Ev::User(_) | Ev::Spoken(_) | Ev::Text(_) | Ev::Tool(_) | Ev::Busy)) {
            busy = true;
        }
        news.into_iter().for_each(ev);

        if dead == "1" {
            let why = body.lines().filter(|l| !l.trim().is_empty() && !l.starts_with("Pane is dead")).collect::<Vec<_>>();
            let early = since.elapsed().is_ok_and(|d| d.as_secs() < 10);
            return if early { Err(short(&why[why.len().saturating_sub(6)..].join(" "), 400)) } else { ev(Ev::Closed(String::new())); Ok(()) };
        }
        if s.model.is_some() && s.model != model {
            model = s.model.clone();
            if tail.is_none() || agent != "claude" || body.contains("⎿  Set model to ") || body.contains("⎿  Kept model as ") {
                ev(Ev::Model(model.clone().unwrap_or_default()));
            }
        }
        // para abrir ou fechar, o menu precisa ficar igual em duas leituras seguidas (a tela pode
        // estar no meio do desenho); andar dentro dele vale na hora
        let moved = matches!((&s.menu, &menu), (Some(a), Some(b)) if a.lines.len() == b.lines.len() && !a.options.is_empty());
        if (moved || s.menu == seen_menu) && s.menu != menu {
            menu = s.menu.clone();
            ev(Ev::Menu(menu.clone()));
        }
        seen_menu = s.menu.clone();

        if let Some(new) = s.call.filter(|c| *c != call) {
            call = new;
            ev(Ev::Call(call));
        }
        if call.connecting || call.mic || call.speaking || call.waiting || call.thinking || busy {
            idle = Instant::now();
        }
        if s.ready && ready_at.is_none() {
            ready_at = Some(Instant::now());
        }
        let no = body.matches("isn't available in this session").count();
        if no > refused && dialled.is_some_and(|t| t.elapsed().as_millis() > 1000) {
            (dialled, refusals) = (None, refusals + 1);
            refused = no;
        } else if no < refused {
            refused = no;
        }
        if let Some(open) = mic {
            let since = |t: Option<Instant>, ms: u128| t.is_none_or(|t| t.elapsed().as_millis() > ms);
            if voice {
                // confere na tela e insiste até o microfone ficar como pedido
                if !call.connecting && call.mic != open && since(pressed, 700) {
                    pressed = Some(Instant::now());
                    for k in call_keys(agent, false) {
                        key(k)?;
                    }
                    hot = Instant::now() + Duration::from_millis(700);
                }
                if muting && !call.connecting && call.mic == open {
                    (mic, muting) = (None, false);
                } else if !open && !muting && idle.elapsed() > CALL_IDLE {
                    mic = None;
                    if agent == "codex" {
                        queue.insert(0, "/voice stop".into());
                    } else {
                        for k in call_keys(agent, true) {
                            key(k)?;
                        }
                    }
                }
            } else if open && refusals >= 4 {
                (mic, refusals) = (None, 0);
                ev(Ev::Info("The call could not be opened: the agent says voice is not available now.".into()));
            } else if open
                // recém-aberto, o Antigravity ainda está entrando na conta e recusa a ligação
                && ready_at.is_some_and(|t| agent != "gemini" || t.elapsed().as_millis() > 1200)
                && since(dialled, 15_000)
                && !queue.iter().any(|t| t.starts_with("/voice")) {
                dialled = Some(Instant::now());
                let dial = match agent {
                    "claude" => "/voice call",
                    "gemini" => "/voice live",
                    _ => "/voice",
                };
                queue.insert(0, dial.into());
            }
        }
        if s.voice != voice && (s.ready || s.working) {
            voice = s.voice;
            (pressed, idle, refusals) = (None, Instant::now(), 0);
            if !voice {
                // caiu ou foi desligada: só volta a ligar se a pessoa segurar de novo
                (mic, dialled, call) = (None, None, Call::default());
                ev(Ev::Call(call));
            }
            ev(Ev::Voice(voice));
            // os outros agentes já escrevem isso na conversa
            if agent == "gemini" {
                ev(Ev::Info(if voice { "Started a call with Gemini." } else { "Call ended." }.into()));
            }
        }
        if s.ready && !opened {
            opened = true;
            ev(Ev::Ready);
        }
        // manda quando a caixa de texto está pronta
        // um comando "/" atrás do outro não espera a pausa do anterior
        let next_slash = queue.first().is_some_and(|t| t.starts_with('/')) && last.starts_with('/') && !s.working;
        let voice_first = queue.first().is_some_and(|t| t.starts_with("/voice"));
        // no meio do trabalho, o agente recebe a mensagem e encaixa quando der, como no terminal dele.
        // Um comando "/" espera, e nada vai atrás dele antes de se saber se abriu um menu
        let start = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(30).collect::<String>();
        let left = sent.as_ref().is_some_and(|(t, _)| !t.trim().is_empty() && !s.typed.is_empty() && start(&crate::attach::untag(&s.typed)) == start(t));
        let meanwhile = queue.first().is_some_and(|t| !t.starts_with('/')) && (s.working || !last.starts_with('/')) && tail.is_some() && !left;
        if s.ready && !queue.is_empty() && (!busy || next_slash || voice_first || meanwhile) {
            let Msg { t, pictures } = queue.remove(0);
            if t.starts_with('/') && pictures.is_empty() {
                tmux(&["send-keys", "-t", &target, "-l", &t])?;
                // dá Enter assim que o comando aparece na caixa
                let start = Instant::now();
                while start.elapsed().as_millis() < 400 {
                    std::thread::sleep(Duration::from_millis(15));
                    if read_screen(agent, "", &tmux(&["capture-pane", "-p", "-t", &target])?).typed == t {
                        std::thread::sleep(Duration::from_millis(40));
                        break;
                    }
                }
            } else {
                let paste = |t: &str| {
                    tmux_at(&socket(std::process::id()), &["load-buffer", "-b", id, "-"], Some(t))?;
                    tmux(&["paste-buffer", "-p", "-d", "-b", id, "-t", &target])
                };
                // o próprio agente troca o caminho colado pela imagem: espera aparecer antes de seguir
                for (n, path) in pictures.iter().enumerate() {
                    paste(&path.to_string_lossy())?;
                    let start = Instant::now();
                    while start.elapsed().as_millis() < 3000 {
                        std::thread::sleep(Duration::from_millis(40));
                        if pictures_in(agent, &tmux(&["capture-pane", "-p", "-t", &target])?) > n {
                            break;
                        }
                    }
                }
                if pictures.is_empty() {
                    paste(&t)?;
                } else if t != crate::attach::ONLY {
                    paste(&format!(" {t}"))?;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            key("Enter")?;
            last = t.clone();
            typed.push(t.clone());
            sent = Some((t, Instant::now()));
            (busy, quiet, retried) = (true, Instant::now(), false);
            had_menu = false;
            hot = Instant::now() + Duration::from_millis(1500);
            continue;
        }
        // às vezes o Enter chega antes de o agente terminar de receber o texto colado
        if let Some((t, at)) = &sent
            && !retried
            && at.elapsed().as_millis() > 1200
        {
            retried = true;
            if left && s.ready {
                key("Enter")?;
                sent = Some((t.clone(), Instant::now()));
            }
        }
        if s.working {
            worked = Instant::now();
        }
        if s.working && !busy {
            busy = true;
            ev(Ev::Busy);
        }
        // terminou: caixa pronta, nada novo e nenhum sinal de trabalho por um tempo
        if s.working || grew || !s.ready {
            quiet = Instant::now();
        }
        had_menu |= menu.is_some();
        let settled = (had_menu && last.starts_with('/')) || sent.as_ref().is_none_or(|(_, at)| at.elapsed().as_millis() > 2500);
        if busy && settled && quiet.elapsed().as_millis() > 600 {
            busy = false;
            ev(Ev::Done);
        }
    }
}

/// O motivo de o agente ter fechado, curto o bastante para caber num aviso.
pub fn why_closed(name: &str, why: &str) -> String {
    if why.contains("npm error") && why.contains("EACCES") {
        return format!(
            "{name} tried to update itself but has no permission to change its own folder, so it closed. \
             Send a message to open it again and skip the update."
        );
    }
    format!("{name} closed. {}", short(why, 300))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_folder_name_is_never_a_command() {
        let tmp = tempfile::tempdir().unwrap();
        let sock = tmp.path().join("it's #(touch ran) s");
        let mut at = vec![];
        for (n, name) in ["#(touch ran)", "a#{pid}", "fim;", "it's"].iter().enumerate() {
            let dir = tmp.path().join(name);
            std::fs::create_dir(&dir).unwrap();
            let (id, folder) = (n.to_string(), super::literal(&dir.display().to_string()));
            super::tmux_at(&sock, &["new-session", "-d", "-s", &id, "-c", &folder, "--", "sleep", "20"], None).unwrap();
            at.push((id, dir.canonicalize().unwrap()));
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        for (id, dir) in at {
            let pid = super::tmux_at(&sock, &["display-message", "-p", "-t", &format!("={id}:"), "#{pane_pid}"], None).unwrap();
            assert_eq!(std::fs::read_link(format!("/proc/{}/cwd", pid.trim())).unwrap(), dir);
        }
        // o vigia de um app que já não existe fecha os terminais, mesmo com esse nome
        let mut gone = std::process::Command::new("true").spawn().unwrap();
        gone.wait().unwrap();
        super::tmux_at(&sock, &["run-shell", "-b", &super::guard(gone.id(), &sock)], None).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1000));
        assert!(super::tmux_at(&sock, &["list-sessions"], None).is_err());
        let ran = |d: &std::path::Path| d.join("ran").exists();
        assert!(!ran(tmp.path()) && !ran(std::path::Path::new(".")) && !ran(&super::home()));
    }

    #[test]
    fn a_long_reason_becomes_a_short_notice() {
        let npm = format!("npm error code EACCES {}", "npm error path /usr/local ".repeat(60));
        assert!(why_closed("Codex", &npm).contains("skip the update"));
        assert!(why_closed("Codex", &"x y ".repeat(500)).chars().count() < 330);
        assert_eq!(why_closed("Codex", "bye"), "Codex closed. bye");
    }

    use super::*;

    #[test]
    fn a_call_is_shown_but_is_not_a_request() {
        let line = |c: &str| {
            let o = serde_json::json!({"type": "system", "subtype": "voice_call_talk", "isMeta": true, "content": c});
            format!("{:?}", claude_line(&o))
        };
        assert_eq!(line("[TALK FROM A VOICE CALL - NOT USER INPUT]\nUser (voice): Beleza?"), r#"[Talk(true, "Beleza?")]"#);
        assert_eq!(line("Claude (voice): Beleza."), r#"[Talk(false, "Beleza.")]"#);
        assert_eq!(line("[TALK FROM A VOICE CALL - NOT USER INPUT]"), "[]");
        assert!(!Ev::Talk(true, "oi".into()).is_work() && !Ev::Info("Call ended.".into()).is_work());
    }

    #[test]
    fn an_antigravity_call_becomes_talk() {
        let show = |v: Vec<Ev>| v.iter().map(|e| format!("{e:?}")).collect::<Vec<_>>();
        let ask = |t: &str| agy_line(&serde_json::json!({"type": "USER_INPUT", "content": format!("<USER_REQUEST>\n{t}\n</USER_REQUEST>\n<ADDITIONAL_METADATA>x</ADDITIONAL_METADATA>")}));
        let mut cut = String::new();
        let first = ask("<voice_instructions>\nWith <talker_agent_context>, a voice.\n</voice_instructions>\n<talker_agent_context>\n[2026-12-24T01:10:07-08:00] user: \"Abre o \"Painel\".\"\n[2026-12-24T01:10:18-08:00] talker: \"Vou verificar o\"\n</talker_agent_context>");
        let first = first.into_iter().map(|e| agy_join(&mut cut, e)).collect();
        assert_eq!(show(first), [r#"Talk(true, "Abre o \"Painel\".")"#, r#"Talk(false, "Vou verificar o")"#, "Busy"]);
        let then = ask("<talker_agent_context>\n[2026-12-24T01:10:18-08:00] talker: \"que houve.\"\n[2026-12-24T01:10:49-08:00] user: \"Sim.\"\n[2026-12-24T01:10:50-08:00] talker: \"Reiniciando o\"\n</talker_agent_context>");
        let then = then.into_iter().map(|e| agy_join(&mut cut, e)).collect();
        assert_eq!(show(then), [r#"TalkMore("que houve.")"#, r#"Talk(true, "Sim.")"#, r#"Talk(false, "Reiniciando o")"#, "Busy"]);
        let call = serde_json::json!({"lines": [
            {"role": "ROLE_USER", "text": "Sim."}, {"role": "ROLE_VOICE", "text": "Reiniciando o serviço."}, {"role": "ROLE_HANDOFF"},
            {"role": "ROLE_VOICE", "text": "Pronto."}, {"role": "ROLE_USER", "text": "Funcionou."}]});
        assert_eq!(show(agy_call_end(&call, &mut cut)), [r#"TalkMore("serviço.")"#, r#"Talk(false, "Pronto.")"#, r#"Talk(true, "Funcionou.")"#]);
        assert_eq!(show(ask("Olá")), [r#"User("Olá")"#]);
    }

    #[test]
    fn finds_the_antigravity_call_in_the_history() {
        let h = "{\"display\":\"/voice live\",\"timestamp\":5,\"workspace\":\"/a\",\"conversationId\":\"velha\"}\n{\"display\":\"/voice live\",\"timestamp\":10,\"workspace\":\"/a\"}\n{\"display\":\"/voice live\",\"timestamp\":10,\"workspace\":\"/a\",\"conversationId\":\"c1\"}\n{\"display\":\"/voice live\",\"timestamp\":11,\"workspace\":\"/b\",\"conversationId\":\"c2\"}\n";
        assert_eq!(agy_called(h, "/a", 9), ["c1"]);
    }

    #[test]
    fn reads_how_each_call_is_going() {
        let of = |agent: &str, l: &str| read_call(agent, l).map(|c| (c.mic, c.thinking, c.speaking));
        assert_eq!(of("claude", "  ✔ Call · listening · ctrl+x m to mute · ctrl+x h to hang up"), Some((true, false, false)));
        assert_eq!(of("claude", "  ◯ Call muted · speaking · ctrl+x m to unmute · ctrl+x h to hang up"), Some((false, false, true)));
        assert_eq!(of("claude", "  ◯ Call muted · thinking · ctrl+x m to unmute · ctrl+x h to hang up"), Some((false, true, false)));
        assert!(read_call("claude", "  … Call · connecting… · ctrl+x m to mute · ctrl+x h to hang up").is_some_and(|c| c.connecting && !c.mic));
        assert_eq!(of("gemini", "  ● Live 00:13 · muted · f6 unmute · esc hang up"), Some((false, false, false)));
        assert_eq!(of("gemini", "  ● Live 03:08 · speaking · f6 mute · f7 hang up"), Some((true, false, true)));
        assert_eq!(of("codex", " voice ◌ muted          f9 unmute   /voice stop"), Some((false, false, false)));
        assert_eq!(of("claude", "  ⏵⏵ auto mode on (shift+tab to cycle)"), None);
        let rule = "─".repeat(80);
        let codex = |v: &str| read_screen("codex", "", &format!("{rule}\n voice ◌ muted      f9 unmute   /voice stop\n   mic ▁▁▁▁▁▁  codex {v}\n› Ask Codex to do anything\n{rule}\n  GPT-6-Sol · Context 1% used\n"));
        assert!(codex("██▇▅▁▁").call.unwrap().speaking && !codex("▁▁▁▁▁▁").call.unwrap().speaking);
    }

    #[test]
    fn antigravity_call_panel_is_not_a_menu() {
        let call = format!("  ● Live 03:08 · speaking · f6 mute · f7 hang up\n{RULE}\n");
        let foot = "? for shortcuts    Gemini Carbon · high\n";
        let s = read_screen("gemini", "", &format!("{RULE}\n>\n{RULE}\n{call}{foot}"));
        assert!(s.ready && s.voice && s.menu.is_none(), "{s:?}");
        let s = read_screen("gemini", "", &format!("{RULE}\n>\n{RULE}\n{call}Run this?\n\n> 1. Yes\n  2. No\n\n{foot}"));
        assert_eq!(s.menu.map(|m| m.options.len()), Some(2));
    }

    #[test]
    fn antigravity_queue_and_tasks_are_work_not_a_menu() {
        let queued = "  Press up to edit queued messages      auto · Gemini Carbon · high\n";
        let tasks = "  ● [02:41:15] sleep 14 running\n  ● [02:41:20] npm run dev running\n";
        for panel in [tasks.to_string(), format!("  ● Live 00:26 · listening · f6 mute · esc hang up\n{tasks}")] {
            let s = read_screen("gemini", "", &format!("{RULE}\n>\n{RULE}\n{panel}{RULE}\n{queued}"));
            assert!(s.ready && s.working && s.menu.is_none(), "{s:?}");
        }
        // fala solta no painel da ligação também não é menu
        let talk = "  ● Live 00:26 · speaking · f6 mute · esc hang up\n  Um, dois, três\n  quatro, cinco\n";
        assert!(read_screen("gemini", "", &format!("{RULE}\n>\n{RULE}\n{talk}{RULE}\n{queued}")).menu.is_none());
    }

    #[test]
    fn background_commands_start_and_end() {
        let task = |o: Value| claude_line(&o).into_iter().filter_map(|e| if let Ev::Task(t) = e { Some(t) } else { None }).collect::<Vec<_>>();
        let on = serde_json::json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "x"}]},
            "toolUseResult": {"backgroundTaskId": "b1", "backgroundOutputPath": "/tmp/b1.output"}});
        assert_eq!(task(on), [Task::On("t1".into(), "b1".into(), "/tmp/b1.output".into())]);
        let note = |s: &str| format!("<task-notification>\n<task-id>b1</task-id>\n<status>{s}</status>\n</task-notification>");
        let off = |s: &str| task(serde_json::json!({"type": "queue-operation", "operation": "enqueue", "content": note(s)}));
        assert_eq!(off("completed"), [Task::Off("b1".into(), End::Done)]);
        assert_eq!(off("killed"), [Task::Off("b1".into(), End::Stopped)]);
        assert_eq!(off("running"), []);
        assert_eq!(task(serde_json::json!({"type": "user", "message": {"content": note("failed")}})), [Task::Off("b1".into(), End::Failed)]);
    }

    const RULE: &str = "────────────────────────────────────────────────────────────────────────────────";

    fn picks(m: &Menu) -> Vec<&str> {
        m.options.iter().map(|i| m.lines[*i].trim_start_matches([' ', '❯', '›', '>'])).collect()
    }

    #[test]
    fn claude_permission_has_all_options() {
        let s = read_screen("claude", "", include_str!("term/claude-permissao.txt"));
        let m = s.menu.unwrap();
        assert!(!s.ready && m.selected == 0);
        assert!(m.lines[0].contains("Bash command"));
        assert_eq!(picks(&m).len(), 4);
        assert_eq!(picks(&m)[3], "4. No");
    }

    #[test]
    fn antigravity_permission_skips_wrapped_lines() {
        let s = read_screen("gemini", "", include_str!("term/agy-permissao.txt"));
        assert_eq!(s.model.as_deref(), Some("Gemini Carbon · high"));
        let m = s.menu.unwrap();
        assert_eq!(picks(&m).len(), 4);
        assert_eq!(picks(&m)[3], "4. No, cancel");
    }

    #[test]
    fn knows_when_the_agent_is_ready_or_working() {
        let screen = |box_: &str, foot: &str| format!("● oi\n{RULE}\n{box_}\n{RULE}\n{foot}\n");
        let s = read_screen("claude", "", &screen("❯ ", "  auto mode on"));
        assert!(s.ready && !s.working && s.menu.is_none());
        assert!(read_screen("claude", "", &screen("❯ ", "  auto mode on · esc to interrupt")).working);
        assert!(read_screen("codex", "⠧ Tarefa", &screen("› Ask Codex", "  GPT-6-Sol · Context 1% used")).working);
        assert!(read_screen("gemini", "", &screen(">", "esc to cancel      auto · Gemini Carbon · high")).working);
        assert_eq!(read_screen("claude", "", &screen("❯ ola mundo", "")).typed, "ola mundo");
    }

    #[test]
    fn antigravity_menu_opens_below_the_box() {
        let text = format!("{RULE}\n>\n{RULE}\nSwitch Model\n\n  Gemini Neon\n> Gemini Carbon     (current)\n  Gemini Helium\n\nesc to cancel    auto · Gemini Carbon · high\n");
        let m = read_screen("gemini", "", &text).menu.unwrap();
        assert_eq!((m.options.len(), m.selected), (3, 1));
        assert!(!marked(">_ Session status") && marked("  > Gemini"));
    }

    #[test]
    fn the_login_screen_has_a_whole_link_and_no_model() {
        let text = " Your browser should open automatically. If not:\n\nhttps://accounts.google.com/o/oauth2/auth?a=1&client_id=12\n3456-78.apps&code_challenge=\nlN2&state=x_y\n\n If you aren't redirected, paste the code below:\n\n authorization code...\n\n\n  shift+up/down Navigate · enter Select\n";
        let s = read_screen("gemini", "", text);
        let m = s.menu.unwrap();
        assert!(s.model.is_none() && m.options.is_empty());
        let (at, url) = m.link().unwrap();
        assert_eq!((at.len(), url.as_str()), (3, "https://accounts.google.com/o/oauth2/auth?a=1&client_id=123456-78.apps&code_challenge=lN2&state=x_y"));
        assert!(Menu { lines: vec!["Trust this folder?".into()], ..Default::default() }.link().is_none());
    }

    #[test]
    fn codex_voice_panel_is_not_a_menu() {
        let rule = "─".repeat(80);
        let text = format!(
            "• De nada!\n\n{rule}\n voice ● listening                 f9 mute     /voice stop\n   mic ▃▂▃▂▃▂  codex ▁▁▁▁▁▁\n› Ask Codex to do anything\n{rule}\n  GPT-6-Sol · Context 1% used · 5h 80% left · weekly 54% left\n  esc again to edit previous message\n"
        );
        for text in [text.clone(), text.replace("▁▁▁▁▁▁\n", "▁▁▁▁▁▁\n\n")] {
            let s = read_screen("codex", "", &text);
            assert!(s.ready && s.menu.is_none(), "{s:?}");
            assert_eq!(s.typed, "Ask Codex to do anything");
            assert!(s.voice);
            assert_eq!(s.model.as_deref(), Some("GPT-6-Sol"));
        }
    }

    #[test]
    fn follows_the_model_picked_in_claude() {
        let screen = |l: &str| format!("▝▜██████▀  Opus 5.6 · Claude Pro\n❯ /model\n  ⎿  {l}\n{RULE}\n❯ \n{RULE}\n");
        for (l, want) in [
            ("Kept model as Haiku 5.5", "Haiku 5.5"),
            ("Kept model as Opus 5.6 (default)", "Opus 5.6"),
            ("Set model to Sonnet 5.6 and saved as your default for new sessions", "Sonnet 5.6"),
        ] {
            assert_eq!(read_screen("claude", "", &screen(l)).model.as_deref(), Some(want));
        }
    }

    #[test]
    fn reads_the_slash_list() {
        let name = |l| listed(l).map(|(n, _, on)| (n, on));
        assert_eq!(name("  ❯ /skills                     List available skills"), Some(("skills".into(), true)));
        assert_eq!(name("  /find-skills  Helps users"), Some(("find-skills".into(), false)));
        assert_eq!(name("❯ /skills"), None);
        assert_eq!(name("     /tmp/projeto/x  y"), None);
    }

    #[test]
    fn model_names_match_the_terminal() {
        assert_eq!(claude_model("claude-opus-5-6"), "Opus 5.6");
        assert_eq!(claude_model("claude-haiku-5-5-20261001"), "Haiku 5.5");
        assert_eq!(claude_model("outro"), "outro");
    }

    #[test]
    fn only_what_the_person_said_becomes_a_message() {
        let said = |t: &str| claude_user(t).iter().any(|e| matches!(e, Ev::User(_)));
        assert!(said("Olá"));
        assert!(said("<system-reminder>nota</system-reminder>Olá"));
        assert!(!said("<command-name>/model</command-name>\n<command-args></command-args>"));
        assert!(!said("<task-notification>\n<task-id>1</task-id></task-notification>"));
        assert!(!said("[Request interrupted by user]"));
    }

    /// Precisa do PipeWire: `cargo test -- --ignored hears_the_player`. Toca silêncio.
    #[test]
    #[ignore]
    fn hears_the_player() {
        use std::io::Write;
        let mut p = std::process::Command::new("pw-cat")
            .args(["--playback", "--raw", "--rate", "24000", "--channels", "1", "--format", "s16", "-"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut pipe = p.stdin.take().unwrap();
        let mut player = super::Player::new();
        let mut watch = |ms: u64| {
            let (t, mut seen) = (Instant::now(), vec![]);
            while t.elapsed().as_millis() < ms as u128 {
                seen.push((t.elapsed().as_millis(), player.playing(std::process::id())));
                std::thread::sleep(Duration::from_millis(60));
            }
            seen
        };
        watch(800);
        assert!(watch(300).iter().all(|s| s.1 == Some(false)));
        pipe.write_all(&[0; 48000]).unwrap();
        let seen = watch(2000);
        let on = seen.iter().find(|s| s.1 == Some(true)).unwrap().0;
        let off = seen.iter().rev().find(|s| s.1 == Some(true)).unwrap().0;
        println!("começou em {on} ms, parou em {off} ms");
        let _ = (p.kill(), p.wait());
        assert!(on < 250 && (900..1700).contains(&off));
    }
}
