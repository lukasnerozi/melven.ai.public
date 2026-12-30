//! Os terminais escondidos onde os agentes rodam, um por conversa. O motor é o mesmo do terminal
//! do painel (`alacritty_terminal`); aqui ninguém desenha: o app lê a tela como texto e manda teclas.
//! Se o app cair, o sistema fecha o terminal e avisa o agente, que fecha junto.
use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

/// Alta de propósito: com 50, as falas de uma ligação que esperavam a vez não cabiam e chegavam só com a primeira linha.
const ROWS: usize = 200;

#[derive(Clone, Copy)]
struct Size(usize);

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        ROWS
    }
    fn screen_lines(&self) -> usize {
        ROWS
    }
    fn columns(&self) -> usize {
        self.0
    }
}

impl Size {
    fn window(self) -> WindowSize {
        WindowSize { num_lines: ROWS as u16, num_cols: self.0 as u16, cell_width: 8, cell_height: 16 }
    }
}

/// O que o terminal conta sobre o programa.
struct Said {
    cols: Size,
    /// por onde as perguntas dele são respondidas
    tx: OnceLock<EventLoopSender>,
    title: Mutex<String>,
    dead: AtomicBool,
    revision: AtomicU64,
}

#[derive(Clone)]
struct Ear(Arc<Said>);

impl EventListener for Ear {
    fn send_event(&self, event: Event) {
        let reply = |text: String| {
            if let Some(tx) = self.0.tx.get().filter(|_| !text.is_empty()) {
                let _ = tx.send(Msg::Input(text.into_bytes().into()));
            }
        };
        match event {
            Event::PtyWrite(text) => reply(text),
            Event::TextAreaSizeRequest(f) => reply(f(self.0.cols.window())),
            Event::Title(t) => *held(&self.0.title) = t,
            Event::ResetTitle => held(&self.0.title).clear(),
            // o `ChildExit` vem antes, com a última linha dele ainda por ler
            Event::Exit => self.0.dead.store(true, Ordering::Release),
            Event::Wakeup => {}
            _ => return,
        }
        self.0.revision.fetch_add(1, Ordering::Release);
    }
}

struct Pane {
    term: Arc<FairMutex<Term<Ear>>>,
    tx: EventLoopSender,
    said: Arc<Said>,
    pid: u32,
}

impl Drop for Pane {
    fn drop(&mut self) {
        // a thread do motor fecha o programa ao sair
        let _ = self.tx.send(Msg::Shutdown);
    }
}

static PANES: LazyLock<Mutex<HashMap<String, Arc<Pane>>>> = LazyLock::new(Default::default);

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn pane(id: &str) -> Result<Arc<Pane>, String> {
    held(&PANES).get(id).cloned().ok_or_else(|| "The terminal is closed".into())
}

/// Variáveis que não passam para o agente: o app pode ter sido aberto de dentro de outro agente,
/// de um tmux ou de um terminal que se anuncia, e ele se desenharia para esse outro lugar.
pub fn foreign(name: &str) -> bool {
    ["CLAUDE", "TMUX", "TERM_PROGRAM", "VTE_VERSION", "KITTY_", "GHOSTTY_", "WEZTERM_", "ALACRITTY_"].iter().any(|p| name.starts_with(p))
        || crate::cache::GIVE_BACK.contains(&name)
}

/// Abre um programa num terminal novo, na pasta `cwd`.
pub fn open(id: &str, cols: usize, cwd: &str, line: &[String]) -> Result<(), String> {
    // o `env` só tira as variáveis e vira o próprio programa: nenhum shell lê a linha
    let mut args = vec![];
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy();
        if foreign(&k) {
            args.extend(["-u".to_string(), k.into_owned()]);
        }
    }
    args.extend(line.iter().cloned());
    let size = Size(cols);
    let options = tty::Options {
        shell: Some(tty::Shell::new("env".into(), args)),
        working_directory: Some(cwd.into()),
        drain_on_exit: true,
        env: [("TERM", "xterm-256color"), ("COLORTERM", "truecolor")].map(|(k, v)| (k.into(), v.into())).into(),
    };
    let said = Arc::new(Said { cols: size, tx: OnceLock::new(), title: Default::default(), dead: Default::default(), revision: Default::default() });
    let ear = Ear(said.clone());
    let config = Config { scrolling_history: 0, ..Default::default() };
    let term = Arc::new(FairMutex::new(Term::new(config, &size, ear.clone())));
    let fail = |e: std::io::Error| format!("Could not start the terminal: {e}");
    let pty = tty::new(&options, size.window(), 0).map_err(fail)?;
    let pid = pty.child().id();
    let engine = EventLoop::new(term.clone(), ear, pty, true, false).map_err(fail)?;
    let tx = engine.channel();
    let _ = said.tx.set(tx.clone());
    engine.spawn();
    held(&PANES).insert(id.into(), Arc::new(Pane { term, tx, said, pid }));
    Ok(())
}

/// Fecha o terminal e o programa dele.
pub fn close(id: &str) {
    held(&PANES).remove(id);
}

pub fn close_all() {
    held(&PANES).clear();
}

/// Uma foto do terminal.
pub struct Shot {
    /// o programa terminou; a última tela continua
    pub dead: bool,
    pub pid: u32,
    pub title: String,
    pub text: String,
}

#[cfg(test)]
fn shot(id: &str) -> Result<Shot, String> {
    Ok(changed(id, None)?.unwrap().1)
}

/// Sem saída nova não percorre as 200 linhas. A revisão é lida antes da
/// cópia para que um evento durante a leitura invalide a próxima foto.
pub fn changed(id: &str, last: Option<u64>) -> Result<Option<(u64, Shot)>, String> {
    let p = pane(id)?;
    let revision = p.said.revision.load(Ordering::Acquire);
    if Some(revision) == last { return Ok(None); }
    // antes da tela: assim, se morreu, a tela já é a última
    let dead = p.said.dead.load(Ordering::Acquire);
    let title = held(&p.said.title).clone();
    Ok(Some((revision, Shot { dead, pid: p.pid, title, text: text(&p) })))
}

/// Só o texto que está na tela.
pub fn screen(id: &str) -> Result<String, String> {
    Ok(text(&*pane(id)?))
}

fn text(p: &Pane) -> String {
    let term = p.term.lock();
    let grid = term.grid();
    let mut out = String::new();
    for row in 0..grid.screen_lines() {
        let from = out.len();
        for col in 0..grid.columns() {
            let cell = &grid[Line(row as i32)][Column(col)];
            // a segunda casa de uma letra larga
            if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            out.push(if cell.c == '\t' { ' ' } else { cell.c });
            out.extend(cell.zerowidth().into_iter().flatten());
        }
        out.truncate(from + out[from..].trim_end_matches(' ').len());
        out.push('\n');
    }
    out
}

fn write(p: &Pane, bytes: Vec<u8>) {
    // o motor trava com uma escrita vazia
    if !bytes.is_empty() {
        let _ = p.tx.send(Msg::Input(bytes.into()));
    }
}

/// Digita um texto, letra por letra, sem Enter.
pub fn typing(id: &str, text: &str) -> Result<(), String> {
    write(&*pane(id)?, text.as_bytes().to_vec());
    Ok(())
}

/// Cola um texto, sem Enter.
pub fn paste(id: &str, text: &str) -> Result<(), String> {
    let p = pane(id)?;
    let wrapped = p.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
    write(&p, crate::shell::pasted(text, wrapped));
    Ok(())
}

/// Aperta uma tecla pelo nome: `Up`, `Enter`, `C-x`, `F6`…
pub fn key(id: &str, name: &str) -> Result<(), String> {
    let p = pane(id)?;
    let app = p.term.lock().mode().contains(TermMode::APP_CURSOR);
    write(&p, bytes(name, app).ok_or_else(|| format!("Unknown key: {name}"))?);
    // duas teclas no mesmo instante chegariam juntas, e Esc seguido de outra viraria Alt
    std::thread::sleep(Duration::from_millis(10));
    Ok(())
}

pub(crate) fn bytes(name: &str, app: bool) -> Option<Vec<u8>> {
    let arrow = |c: char| format!("\x1b{}{c}", if app { 'O' } else { '[' }).into_bytes();
    Some(match name {
        "Up" => arrow('A'),
        "Down" => arrow('B'),
        "Right" => arrow('C'),
        "Left" => arrow('D'),
        "Enter" => b"\r".to_vec(),
        "Escape" => b"\x1b".to_vec(),
        "Tab" => b"\t".to_vec(),
        "BSpace" => b"\x7f".to_vec(),
        "F6" => b"\x1b[17~".to_vec(),
        "F7" => b"\x1b[18~".to_vec(),
        "F9" => b"\x1b[20~".to_vec(),
        // a segunda tecla de um atalho, como o `m` de Ctrl+X m
        _ if name.len() == 1 && name.as_bytes()[0].is_ascii_graphic() => name.into(),
        _ => {
            let c = name.strip_prefix("C-").filter(|c| c.len() == 1)?.bytes().next().filter(u8::is_ascii_lowercase)?;
            vec![c - b'a' + 1]
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn wait(id: &str, ok: impl Fn(&Shot) -> bool) -> Shot {
        let start = Instant::now();
        loop {
            let s = shot(id).unwrap();
            if ok(&s) || start.elapsed().as_secs() > 5 {
                return s;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn line(all: &[&str]) -> Vec<String> {
        all.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_folder_name_is_never_a_command() {
        let tmp = tempfile::tempdir().unwrap();
        for (n, name) in ["#(touch ran)", "$(touch ran)", "fim;", "it's"].iter().enumerate() {
            let dir = tmp.path().join(name);
            std::fs::create_dir(&dir).unwrap();
            let id = format!("pasta-{n}");
            open(&id, 80, dir.to_str().unwrap(), &line(&["sleep", "20"])).unwrap();
            let at = format!("/proc/{}/cwd", shot(&id).unwrap().pid);
            assert_eq!(std::fs::read_link(at).unwrap(), dir.canonicalize().unwrap());
            close(&id);
            assert!(shot(&id).is_err() && !dir.join("ran").exists());
        }
        assert!(!tmp.path().join("ran").exists());
    }

    #[test]
    fn what_is_typed_shows_up_and_the_last_screen_stays() {
        let script = "printf '\\033]0;titulo\\007日本 é\\n'; read a; echo \"li $a\"; exit 3";
        open("digita", 80, "/", &line(&["sh", "-c", script])).unwrap();
        let s = wait("digita", |s| s.text.contains('é'));
        assert_eq!((s.text.lines().next(), s.title.as_str(), s.dead), (Some("日本 é"), "titulo", false));
        typing("digita", "olá").unwrap();
        key("digita", "Enter").unwrap();
        let s = wait("digita", |s| s.dead);
        assert!(s.dead && s.text.contains("li olá"), "{}", s.text);
        assert_eq!(s.text.lines().count(), ROWS);
        close("digita");
    }

    #[test]
    #[ignore = "mede cinco terminais locais sem agentes externos"]
    fn measure_idle_panes() {
        let ids = ["idle0", "idle1", "idle2", "idle3", "idle4"];
        for id in ids {
            open(id, 120, "/", &line(&["sh", "-c", "echo ready; read x; seq 1 5000; echo completed; sleep 3"])).unwrap();
            assert!(wait(id, |s| s.text.contains("ready")).text.contains("ready"));
        }
        let revisions = ids.map(|id| changed(id, None).unwrap().unwrap().0);
        let start = Instant::now();
        for _ in 0..100 {
            for id in ids { std::hint::black_box(shot(id).unwrap()); }
        }
        let full = start.elapsed();
        let start = Instant::now();
        for _ in 0..100 {
            for (id, rev) in ids.into_iter().zip(revisions) {
                assert!(changed(id, Some(rev)).unwrap().is_none());
            }
        }
        eprintln!("500 idle polls: full {full:?}, cached {:?}", start.elapsed());
        let start = Instant::now();
        for id in ids { key(id, "Enter").unwrap(); }
        let mut finished = [false; 5];
        let mut seen = revisions;
        while !finished.iter().all(|x| *x) && start.elapsed().as_secs() < 4 {
            for (i, id) in ids.into_iter().enumerate() {
                if let Some((rev, frame)) = changed(id, Some(seen[i])).unwrap() {
                    seen[i] = rev;
                    finished[i] |= frame.text.contains("completed");
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        for id in ids { close(id); }
        assert!(finished.iter().all(|x| *x));
        eprintln!("5 x 5000 lines after Enter: {:?}", start.elapsed());
    }

    #[test]
    fn closing_ends_the_program() {
        open("fecha", 80, "/", &line(&["sleep", "30"])).unwrap();
        let pid = shot("fecha").unwrap().pid;
        close("fecha");
        let start = Instant::now();
        while std::path::Path::new(&format!("/proc/{pid}")).exists() && start.elapsed().as_secs() < 3 {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
    }

    #[test]
    fn keys_have_the_bytes_of_a_terminal() {
        assert_eq!(bytes("C-u", false).unwrap(), [0x15]);
        assert_eq!(bytes("Up", true).unwrap(), b"\x1bOA");
        assert_eq!(bytes("m", false).unwrap(), b"m");
        assert!(bytes("C-é", false).is_none() && bytes("Nada", false).is_none());
    }
}
