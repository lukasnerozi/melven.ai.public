//! Uma página viva dentro do app: o Chrome da máquina roda escondido, manda a imagem da página
//! e recebe o mouse e o teclado. A conversa é pelo próprio cano, sem abrir porta.
//!
//! O que protege quem usa: o isolamento normal do Chrome fica ligado, e permissões, downloads, envio de
//! arquivos e janelas novas são negados. Arquivos e servidores desta máquina abrem num perfil descartável,
//! sem as contas da pessoa; a internet, em outro, só do Melven, que guarda os logins (`Kind`).
use crate::ds::Glide;
use crate::preview;
use base64::Engine;
use gpui_kit::RenderImage;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, Weak, mpsc};
use std::time::{Duration, Instant};
use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};

/// O que o app pede à página.
#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    /// largura e altura em pontos da tela, e a escala
    Size(u32, u32, f32),
    Go(String),
    /// o tema do app mudou: escuro ou claro
    Dark(bool),
    Reload,
    Back,
    /// a aba está à vista: escondida, a página para de mandar imagem
    Show(bool),
    /// `with`: as teclas seguradas junto (`modifiers`)
    Move { x: f32, y: f32, held: Option<Button>, with: u32 },
    Press { x: f32, y: f32, button: Button, down: bool, clicks: usize, with: u32 },
    Wheel { x: f32, y: f32, dx: f32, dy: f32, with: u32 },
    /// um clique da rodinha do mouse: a página desliza até lá
    Roll { x: f32, y: f32, dy: f32, with: u32 },
    Key(Key),
    /// a barra de espaço, que as telas de desenho usam segurada para arrastar
    Space(bool),
    Text(String),
    /// copia a seleção da página; com `true`, também recorta
    Copy(bool),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

impl Button {
    /// o nome e o número dele entre os apertados
    fn cdp(self) -> (&'static str, u8) {
        match self {
            Button::Left => ("left", 1),
            Button::Middle => ("middle", 4),
            Button::Right => ("right", 2),
        }
    }
}

/// Alt, Ctrl, Super e Shift, como o Chrome os soma.
pub fn modifiers(m: &gpui_kit::Modifiers) -> u32 {
    m.alt as u32 | (m.control as u32) << 1 | (m.platform as u32) << 2 | (m.shift as u32) << 3
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Key {
    pub name: String,
    pub code: String,
    pub number: u32,
    pub text: Option<String>,
    pub modifiers: u32,
    pub command: Option<&'static str>,
}

/// O que a página conta ao app.
pub enum News {
    Frame(Arc<RenderImage>),
    At(String),
    Loading(bool),
    /// a página pedida não abriu
    Failed(String),
    /// um link que sai deste perfil (da máquina para a internet, ou o contrário), que não foi aberto
    Blocked(String),
    /// a pessoa clicou em algo que abre outra janela
    Window(String),
    Copied(String),
    /// o Chrome não abriu ou fechou
    Gone(&'static str),
}

pub async fn next_news(news: &smol::channel::Receiver<News>, pending: &mut Option<News>) -> Option<News> {
    let mut event = match pending.take() {
        Some(event) => event,
        None => news.recv().await.ok()?,
    };
    if matches!(event, News::Frame(_)) {
        match news.try_recv() {
            Ok(next @ News::Frame(_)) => event = next,
            Ok(control) => *pending = Some(control),
            Err(_) => {}
        }
    }
    Some(event)
}

pub struct Live {
    tx: mpsc::Sender<Do>,
}

impl Live {
    pub fn open(to: String, kind: Kind, scale: f32) -> (Live, smol::channel::Receiver<News>) {
        let (tx, rx) = mpsc::channel();
        // poucas imagens na fila: se o app se atrasa, a página espera
        let (news, out) = smol::channel::bounded(2);
        std::thread::spawn(move || {
            if let Err(why) = run(to, kind, scale, rx, &news) {
                let _ = news.send_blocking(News::Gone(why));
            }
        });
        (Live { tx }, out)
    }

    pub fn send(&self, what: Do) {
        let _ = self.tx.send(what);
    }
}

/// O endereço digitado, se for desta máquina: `3000`, `localhost:3000/a`, `http://127.0.0.1:8080`.
pub fn place(typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.is_empty() || typed.contains(|c: char| c.is_whitespace() || c.is_control() || c == '\\') {
        return None;
    }
    if typed.parse::<u16>().is_ok_and(|p| p > 0) {
        return Some(format!("http://localhost:{typed}/"));
    }
    let (scheme, rest) = match typed.split_once("://") {
        Some((s, rest)) if s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https") => (s.to_lowercase(), rest),
        Some(_) => return None,
        None => ("http".into(), typed),
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (server, path) = rest.split_at(end);
    // `localhost:3000@outro.com` é o site outro.com
    if server.contains('@') {
        return None;
    }
    let (host, port) = match server.strip_prefix('[') {
        Some(v6) => {
            let (host, after) = v6.split_once(']')?;
            (format!("[{host}]"), after.strip_prefix(':').or(after.is_empty().then_some(""))?)
        }
        None => server.split_once(':').map_or((server.to_lowercase(), ""), |(h, p)| (h.to_lowercase(), p)),
    };
    let host = if host == "0.0.0.0" { "localhost".to_string() } else { host };
    let ours = ["localhost", "127.0.0.1", "[::1]"].contains(&host.as_str())
        || host.strip_suffix(".localhost").is_some_and(|h| h.chars().all(|c| c.is_ascii_alphanumeric() || "-.".contains(c)));
    if !ours || (!port.is_empty() && port.parse::<u16>().is_err()) {
        return None;
    }
    let port = if port.is_empty() { String::new() } else { format!(":{port}") };
    Some(format!("{scheme}://{host}{port}{}", if path.starts_with('/') { path.to_string() } else { format!("/{path}") }))
}

/// O endereço digitado, da máquina ou da internet: `localhost:3000`, `exemplo.com`, `https://exemplo.com/a`.
pub fn address(typed: &str) -> Option<String> {
    let typed = typed.trim();
    if let Some(here) = place(typed) {
        return Some(here);
    }
    if typed.contains(|c: char| c.is_whitespace() || c.is_control() || c == '\\') {
        return None;
    }
    let (scheme, rest) = match typed.split_once("://") {
        Some((s, rest)) if s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https") => (s.to_lowercase(), rest),
        Some(_) => return None,
        None => (String::new(), typed),
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (server, path) = rest.split_at(end);
    let (host, port) = server.split_once(':').map_or((server, ""), |(h, p)| (h, p));
    let named = host.contains('.')
        && host.split('.').all(|part| !part.is_empty() && part.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_'));
    // `localhost.` e `127.1` também são esta máquina: escritos assim, não abrem
    let local = host.starts_with("127.") || host.starts_with("0.") || host.to_lowercase().ends_with(".localhost");
    if !named || local || (server.contains(':') && !port.parse::<u16>().is_ok_and(|p| p > 0)) {
        return None;
    }
    // um aparelho da rede de casa quase nunca tem https
    let number = host.chars().all(|c| c.is_ascii_digit() || c == '.');
    let scheme = if scheme.is_empty() { if number { "http" } else { "https" } } else { &scheme };
    Some(format!("{scheme}://{}{}", server.to_lowercase(), if path.starts_with('/') { path.to_string() } else { format!("/{path}") }))
}

/// Um arquivo ou um servidor desta máquina?
fn allowed(url: &str) -> bool {
    url == "about:blank" || url.starts_with("file:///") || (url.contains("://") && place(url).is_some())
}

/// Onde a página roda. As duas nunca se misturam: o que um agente constrói não alcança as contas da pessoa.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// arquivos do workspace e servidores desta máquina: perfil descartável, um Chrome por aba
    Here,
    /// a internet: o perfil guardado nesta pasta, com um Chrome só para todas as abas
    Web(PathBuf),
}

impl Kind {
    pub fn of(url: &str) -> Kind {
        if address(url).is_some() && place(url).is_none() { Kind::Web(profile_dir()) } else { Kind::Here }
    }

    /// A página principal pode ir para lá?
    fn allows(&self, url: &str) -> bool {
        match self {
            Kind::Here => allowed(url),
            Kind::Web(_) => url == "about:blank" || (url.contains("://") && address(url).is_some() && place(url).is_none()),
        }
    }
}

/// O perfil da internet, só do Melven; o Chrome da pessoa não é tocado.
pub fn profile_dir() -> PathBuf {
    crate::store::data_dir().join("browser")
}

/// Apaga os logins e o histórico do painel. As abas da internet já precisam estar fechadas.
pub fn forget(dir: &Path) -> std::io::Result<()> {
    let _one = SHARED.lock().map_err(|_| std::io::ErrorKind::Other)?;
    let start = Instant::now();
    while IN_USE.load(Ordering::Acquire) {
        if start.elapsed() > Duration::from_secs(6) {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// O Chrome da internet, enquanto houver uma aba nele.
static SHARED: Mutex<Weak<Chrome>> = Mutex::new(Weak::new());
/// O perfil da internet está com um Chrome, que pode ainda estar fechando.
static IN_USE: AtomicBool = AtomicBool::new(false);

/// A pessoa está entrando numa conta pela janela do Chrome.
static SIGNING: AtomicBool = AtomicBool::new(false);

pub const SIGN_IN: &str = "Sign in using the Chrome window, then close it to continue here.";

/// Abre uma janela comum do Chrome, à vista e sem o app no controle, no perfil do painel, e espera a pessoa
/// fechá-la. As abas da internet já precisam estar fechadas: dois Chromes não dividem um perfil.
pub fn sign_in(chrome: &Path, dir: &Path, url: &str) -> Result<(), &'static str> {
    if !matches!(Kind::of(url), Kind::Web(_)) {
        return Err(FAILED);
    }
    {
        let _one = SHARED.lock().map_err(|_| FAILED)?;
        if SIGNING.load(Ordering::Acquire) {
            return Err(SIGN_IN);
        }
        free()?;
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(|_| FAILED)?;
        IN_USE.store(true, Ordering::Release);
        SIGNING.store(true, Ordering::Release);
    }
    let done = Command::new(chrome)
        .args(["--no-first-run", "--no-default-browser-check", "--password-store=basic", "--disable-background-mode"])
        .arg(format!("--user-data-dir={}", dir.display()))
        .args(["--new-window", url])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    SIGNING.store(false, Ordering::Release);
    IN_USE.store(false, Ordering::Release);
    done.map(|_| ()).map_err(|_| FAILED)
}

/// Espera o Chrome anterior terminar de fechar e largar o perfil.
fn free() -> Result<(), &'static str> {
    let start = Instant::now();
    while IN_USE.load(Ordering::Acquire) {
        if start.elapsed() > Duration::from_secs(6) {
            return Err(FAILED);
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    Ok(())
}

/// O tema do app, para a página já abrir nele. Escondido, o Chrome diz a todo site que o tema é claro.
pub static DARK: AtomicBool = AtomicBool::new(false);

fn theme(dark: bool) -> Value {
    json!({ "features": [{ "name": "prefers-color-scheme", "value": if dark { "dark" } else { "light" } }] })
}

/// Quem recebe cada resposta e cada notícia do Chrome.
#[derive(Default)]
struct Desk {
    closed: bool,
    calls: HashMap<u64, mpsc::Sender<Value>>,
    tabs: HashMap<String, mpsc::Sender<Value>>,
}

struct Wire {
    to: Mutex<ChildStdin>,
    id: AtomicU64,
    desk: Mutex<Desk>,
}

impl Wire {
    /// Entrega as mensagens às abas até o Chrome fechar; aí manda `Null` a todas.
    fn deliver(&self, out: std::process::ChildStdout) {
        let mut out = BufReader::new(out);
        loop {
            let mut raw = vec![];
            if out.read_until(0, &mut raw).is_err() || raw.pop() != Some(0) {
                break;
            }
            let Ok(msg) = serde_json::from_slice::<Value>(&raw) else { continue };
            let Ok(mut desk) = self.desk.lock() else { break };
            if let Some(tab) = msg["sessionId"].as_str() {
                if let Some(tab) = desk.tabs.get(tab) {
                    let _ = tab.send(msg);
                }
            } else if let Some(asked) = msg["id"].as_u64().and_then(|id| desk.calls.remove(&id)) {
                // a aba nova passa a receber antes de saber que abriu
                if let Some(tab) = msg["result"]["sessionId"].as_str() {
                    desk.tabs.insert(tab.into(), asked.clone());
                }
                let _ = asked.send(msg);
            }
        }
        if let Ok(mut desk) = self.desk.lock() {
            desk.closed = true;
            let desk = &mut *desk;
            for (_, tab) in desk.calls.drain() {
                let _ = tab.send(Value::Null);
            }
            for (_, tab) in desk.tabs.drain() {
                let _ = tab.send(Value::Null);
            }
        }
    }

    fn write(&self, session: Option<&String>, answer: Option<&mpsc::Sender<Value>>, method: &str, params: Value) -> Option<u64> {
        // o número sai junto com a escrita, para os pedidos irem em ordem
        let mut to = self.to.lock().ok()?;
        let id = self.id.fetch_add(1, Ordering::Relaxed) + 1;
        let mut msg = json!({ "id": id, "method": method, "params": params });
        if let Some(s) = session {
            msg["sessionId"] = s.as_str().into();
        }
        {
            let mut desk = self.desk.lock().ok()?;
            if desk.closed {
                return None;
            }
            if let (None, Some(answer)) = (session, answer) {
                desk.calls.insert(id, answer.clone());
            }
        }
        to.write_all(format!("{msg}\0").as_bytes()).ok()?;
        Some(id)
    }
}

/// Um Chrome aberto; fecha quando a última aba dele some.
struct Chrome {
    wire: Arc<Wire>,
    child: Mutex<Child>,
    /// o perfil descartável, apagado junto
    temp: Option<tempfile::TempDir>,
}

impl Chrome {
    fn open(kind: &Kind, scale: f32) -> Result<Arc<Chrome>, &'static str> {
        let Kind::Web(dir) = kind else {
            sweep();
            let temp = tempfile::Builder::new().prefix(&format!("{PROFILE}{}-", std::process::id())).tempdir().map_err(|_| FAILED)?;
            let dir = temp.path().to_path_buf();
            return Chrome::launch(&dir, Some(temp), scale).map(Arc::new);
        };
        let mut shared = SHARED.lock().map_err(|_| FAILED)?;
        if let Some(open) = shared.upgrade().filter(|c| c.wire.desk.lock().is_ok_and(|d| !d.closed)) {
            return Ok(open);
        }
        if SIGNING.load(Ordering::Acquire) {
            return Err(SIGN_IN);
        }
        free()?;
        // tem os logins da pessoa: só ela pode ler
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(|_| FAILED)?;
        let new = Arc::new(Chrome::launch(dir, None, scale)?);
        IN_USE.store(true, Ordering::Release);
        *shared = Arc::downgrade(&new);
        Ok(new)
    }

    fn launch(dir: &Path, temp: Option<tempfile::TempDir>, scale: f32) -> Result<Chrome, &'static str> {
        let chrome = preview::chrome().ok_or("Preview needs Google Chrome or Chromium")?;
        let mut child = start(&chrome, dir, scale).map_err(|_| FAILED)?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else { return Err(FAILED) };
        let wire = Arc::new(Wire { to: Mutex::new(stdin), id: AtomicU64::new(0), desk: Default::default() });
        let reader = wire.clone();
        std::thread::spawn(move || reader.deliver(stdout));
        Ok(Chrome { wire, child: Mutex::new(child), temp })
    }
}

impl Drop for Chrome {
    fn drop(&mut self) {
        let _ = self.wire.write(None, None, "Browser.close", json!({}));
        let Ok(child) = self.child.get_mut() else { return };
        // o da internet ainda grava os logins ao fechar
        let wait = Duration::from_secs(if self.temp.is_some() { 2 } else { 5 });
        let start = Instant::now();
        while start.elapsed() < wait && matches!(child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(30));
        }
        let _ = child.kill();
        let _ = child.wait();
        if self.temp.is_none() {
            IN_USE.store(false, Ordering::Release);
        }
    }
}

/// O lado de uma aba na conversa com o Chrome.
struct Pipe {
    chrome: Arc<Chrome>,
    kind: Kind,
    /// a caixa de entrada da aba
    inbox: mpsc::Sender<Value>,
    session: OnceLock<String>,
    /// O pedido de imagem em curso; vazio com a aba escondida.
    cast: Mutex<Option<Value>>,
    /// a aba vazia do Chrome, atrás da qual a página se esconde por um instante
    empty: OnceLock<String>,
    /// o pedido de cópia que espera resposta
    copy: AtomicU64,
    /// os movimentos e giros do mouse que a página ainda está tratando
    busy: Mutex<Vec<u64>>,
    done: Condvar,
}

impl Pipe {
    fn write_to(&self, session: Option<&String>, method: &str, params: Value) -> Option<u64> {
        self.chrome.wire.write(session, Some(&self.inbox), method, params)
    }

    fn write(&self, method: &str, params: Value) -> Option<u64> {
        self.write_to(self.session.get(), method, params)
    }

    /// Movimento ou giro do mouse: guarda o número dele até a página responder.
    fn write_paced(&self, params: Value) -> Option<u64> {
        let mut busy = self.busy.lock().ok()?;
        let id = self.write("Input.dispatchMouseEvent", params)?;
        busy.push(id);
        Some(id)
    }

    /// Espera a página tratar o movimento anterior; travada, ela não segura os outros pedidos para sempre.
    fn wait_page(&self) {
        if let Ok(busy) = self.busy.lock() {
            self.wait_for(busy, 0);
        }
    }

    /// Espera restarem até `left` movimentos sem resposta.
    fn wait_for(&self, busy: MutexGuard<Vec<u64>>, left: usize) {
        if let Ok((mut busy, late)) = self.done.wait_timeout_while(busy, Duration::from_secs(1), |b| b.len() > left)
            && late.timed_out()
        {
            busy.clear();
        }
    }

    /// Espera a vez do próximo passo da rodinha. Enquanto algo na página se anima (uma sombra ao passar o mouse),
    /// o Chrome só responde duas imagens depois: esperando a resposta, a rolagem caía para 30 por segundo.
    /// Passada uma imagem, o próximo vai mesmo com o anterior sem resposta; nunca mais de dois.
    fn wait_step(&self, last: Option<Instant>) {
        const IMAGE: Duration = Duration::from_micros(16_700);
        let Ok(busy) = self.busy.lock() else { return };
        let rest = last.map_or(Duration::ZERO, |t| IMAGE.saturating_sub(t.elapsed()));
        if let Ok((busy, _)) = self.done.wait_timeout_while(busy, rest, |b| !b.is_empty()) {
            self.wait_for(busy, 1);
        }
    }

    fn answered(&self, id: u64) {
        if let Ok(mut busy) = self.busy.lock()
            && busy.contains(&id)
        {
            busy.retain(|b| *b != id);
            self.done.notify_all();
        }
    }
}

type From = mpsc::Receiver<Value>;

/// A próxima mensagem; `None` quando a aba ou o Chrome fechou.
fn read(from: &From) -> Option<Value> {
    from.recv().ok().filter(|m| !m.is_null())
}

fn ask(pipe: &Pipe, from: &From, method: &str, params: Value) -> Option<Value> {
    let id = pipe.write(method, params)?;
    loop {
        let mut msg = read(from)?;
        if msg["id"] == id {
            return msg.get("error").is_none().then(|| msg["result"].take());
        }
    }
}

fn start(chrome: &Path, profile: &Path, scale: f32) -> std::io::Result<Child> {
    let mut command = Command::new("sh");
    command
        // o Chrome lê os pedidos no canal 3 e responde no 4
        .args(["-c", "exec \"$0\" \"$@\" 3<&0 4>&1 0</dev/null 1>/dev/null 2>&1"])
        .arg(chrome)
        .args(["--headless=new", "--remote-debugging-pipe", "--no-first-run", "--no-default-browser-check"])
        // sem o cofre do sistema: trancado ou ausente, ele deixa toda página em branco, sem aviso
        .args(["--password-store=basic", "--mute-audio", "--disable-extensions", "--disable-sync"])
        .args(["--disable-background-networking", "--disable-component-update"])
        .args(["--deny-permission-prompts", "--block-new-web-contents"])
        // escondido, o Chrome não usa a placa de vídeo sozinho, e WebGL não abre
        .arg("--enable-gpu")
        // a imagem sai na escala com que o Chrome abriu, e não na pedida depois
        .arg(format!("--force-device-scale-factor={scale}"))
        .arg("--force-webrtc-ip-handling-policy=disable_non_proxied_udp")
        .arg(format!("--user-data-dir={}", profile.display()));
    // nos testes, um site de mentira
    if cfg!(test) {
        command.arg("--host-resolver-rules=MAP *.test 127.0.0.1").arg("--disable-features=HttpsUpgrades");
    }
    command.arg("about:blank").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
}

const PROFILE: &str = "melven-page-";

/// Apaga os perfis de um Melven que fechou com uma página aberta.
fn sweep() {
    for e in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let owner = name.strip_prefix(PROFILE).and_then(|r| r.split_once('-')).and_then(|(pid, _)| pid.parse::<u32>().ok());
        if owner.is_some_and(|pid| !Path::new(&format!("/proc/{pid}")).exists()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

const FAILED: &str = "Could not open this page";

fn run(to: String, kind: Kind, scale: f32, rx: mpsc::Receiver<Do>, news: &smol::channel::Sender<News>) -> Result<(), &'static str> {
    let chrome = Chrome::open(&kind, scale)?;
    let (inbox, from) = mpsc::channel();
    let pipe = Arc::new(Pipe { chrome, kind, inbox, session: OnceLock::new(), cast: Mutex::default(), empty: OnceLock::new(), copy: AtomicU64::new(0), busy: Default::default(), done: Condvar::new() });
    // fecha a página quando a aba some, mesmo que ela esteja presa
    let hands = {
        let pipe = pipe.clone();
        std::thread::spawn(move || {
            obey(&pipe, &rx);
            if let Some(tab) = pipe.session.get() {
                pipe.write_to(Some(tab), "Page.close", json!({}));
                if let Ok(mut desk) = pipe.chrome.wire.desk.lock() {
                    desk.tabs.remove(tab);
                }
            }
            let _ = pipe.inbox.send(Value::Null);
        })
    };
    let done = setup(&pipe, &from).and_then(|frame| {
        go(&pipe, &to);
        watch(&pipe, &from, &frame, news)
    });
    // o Chrome fechou sozinho: avisa antes de esperar a aba sair
    if done.is_none() {
        let _ = news.send_blocking(News::Gone("This page closed"));
    }
    let _ = hands.join();
    Ok(())
}

/// A lista de um `<select>` abre numa janela à parte, que não sai na imagem. Só enquanto está aberta, ela
/// passa a ser desenhada dentro da página. Roda separado dos scripts da página, que não o enxergam.
const LISTS: &str = r"(() => {
  const sheet = new CSSStyleSheet();
  sheet.replaceSync('select[data-open-here], select[data-open-here]::picker(select) { appearance: base-select }');
  let on = null;
  const off = () => { if (on) on.removeAttribute('data-open-here'); on = null; };
  addEventListener('mousedown', e => {
    const s = e.composedPath()[0]?.closest?.('select');
    if (on && s !== on) off();
    if (!s || s.multiple || s.size > 1 || s.getRootNode() !== document) return;
    if (!document.adoptedStyleSheets.includes(sheet)) document.adoptedStyleSheets.push(sheet);
    on = s;
    s.setAttribute('data-open-here', '');
  }, true);
  addEventListener('change', e => { if (e.target === on) setTimeout(off); }, true);
  addEventListener('keyup', e => { if (on && !on.matches(':open')) off(); }, true);
})()";

/// Um link que pediria outra janela abre nesta mesma aba.
const LINKS: &str = r"addEventListener('click', e => {
  const a = e.composedPath().find(n => n.localName === 'a' && n.href);
  if (a && a.target && !['_self', '_top', '_parent'].includes(a.target)) a.target = '_self';
}, true);
// com Ctrl, Shift ou o botão do meio, o link abre em outra aba do painel
for (const type of ['click', 'auxclick']) addEventListener(type, e => {
  const a = e.composedPath().find(n => n.localName === 'a' && n.href);
  if (!a || e.defaultPrevented || !(e.ctrlKey || e.metaKey || e.shiftKey || e.button === 1)) return;
  e.preventDefault();
  open(a.href);
})";

/// Prepara a aba, com tudo que é perigoso negado antes de abrir qualquer coisa. Devolve o quadro principal.
fn setup(pipe: &Pipe, from: &From) -> Option<String> {
    ask(pipe, from, "Browser.setDownloadBehavior", json!({ "behavior": "deny" }))?;
    // a aba vazia com que o Chrome abre: a única sem ninguém ligado a ela
    let all = ask(pipe, from, "Target.getTargets", json!({}))?;
    let empty = all["targetInfos"].as_array()?.iter().find(|t| t["type"] == "page" && t["attached"] == false && t["url"] == "about:blank");
    if let Some(empty) = empty.and_then(|t| t["targetId"].as_str()) {
        let _ = pipe.empty.set(empty.into());
    }
    let target = ask(pipe, from, "Target.createTarget", json!({ "url": "about:blank" }))?;
    let frame = target["targetId"].as_str()?.to_string();
    let session = ask(pipe, from, "Target.attachToTarget", json!({ "targetId": frame, "flatten": true }))?;
    pipe.session.set(session["sessionId"].as_str()?.into()).ok()?;
    ask(pipe, from, "Page.enable", json!({}))?;
    ask(pipe, from, "Emulation.setEmulatedMedia", theme(DARK.load(Ordering::Relaxed)))?;
    for script in [LISTS, LINKS] {
        let script = json!({ "source": script, "worldName": "melven" });
        ask(pipe, from, "Page.addScriptToEvaluateOnNewDocument", script)?;
    }
    // escondido, o Chrome se apresenta como "HeadlessChrome"; aqui há uma pessoa usando
    if matches!(pipe.kind, Kind::Web(_)) {
        let version = ask(pipe, from, "Browser.getVersion", json!({}))?;
        if let Some(name) = version["userAgent"].as_str() {
            ask(pipe, from, "Network.setUserAgentOverride", json!({ "userAgent": name.replace("HeadlessChrome", "Chrome") }))?;
        }
    }
    ask(pipe, from, "Page.setInterceptFileChooserDialog", json!({ "enabled": true }))?;
    let pages = json!({ "patterns": [{ "urlPattern": "*", "resourceType": "Document", "requestStage": "Request" }] });
    ask(pipe, from, "Fetch.enable", pages)?;
    Some(frame)
}

fn go(pipe: &Pipe, url: &str) {
    if pipe.kind.allows(url) {
        pipe.write("Page.navigate", json!({ "url": url }));
    }
}

/// Lê a página até ela fechar (`None`) ou o app não querer mais (`Some`).
fn watch(pipe: &Pipe, from: &From, frame: &str, news: &smol::channel::Sender<News>) -> Option<()> {
    loop {
        let msg = read(from)?;
        if let Some(id) = msg["id"].as_u64() {
            pipe.answered(id);
        }
        let p = &msg["params"];
        let main = |f: &Value| f.as_str() == Some(frame);
        let new = match msg["method"].as_str() {
            Some("Page.screencastFrame") => {
                let image = p["data"].as_str().and_then(picture);
                let sent = image.is_none_or(|i| news.send_blocking(News::Frame(i)).is_ok());
                pipe.write("Page.screencastFrameAck", json!({ "sessionId": p["sessionId"] }))?;
                if !sent {
                    return Some(());
                }
                None
            }
            Some("Fetch.requestPaused") => {
                let url = p["request"]["url"].as_str().unwrap_or("");
                let id = &p["requestId"];
                if main(&p["frameId"]) && !pipe.kind.allows(url) {
                    // "sem conteúdo": a página à vista fica onde está
                    pipe.write("Fetch.fulfillRequest", json!({ "requestId": id, "responseCode": 204 }))?;
                    Some(News::Blocked(url.into()))
                } else {
                    pipe.write("Fetch.continueRequest", json!({ "requestId": id }))?;
                    None
                }
            }
            // um alert() pararia a página para sempre
            Some("Page.javascriptDialogOpening") => {
                let accept = p["type"] == "alert" || p["type"] == "beforeunload";
                pipe.write("Page.handleJavaScriptDialog", json!({ "accept": accept }))?;
                None
            }
            Some("Page.windowOpen") if p["userGesture"] == true => p["url"].as_str().map(|u| News::Window(u.into())),
            Some("Page.frameNavigated") if main(&p["frame"]["id"]) => {
                let failed = p["frame"]["unreachableUrl"].as_str();
                match failed {
                    Some(url) => Some(News::Failed(url.into())),
                    None => p["frame"]["url"].as_str().map(|u| News::At(u.into())),
                }
            }
            Some("Page.navigatedWithinDocument") if main(&p["frameId"]) => p["url"].as_str().map(|u| News::At(u.into())),
            Some("Page.frameStartedLoading") if main(&p["frameId"]) => Some(News::Loading(true)),
            Some("Page.frameStoppedLoading") if main(&p["frameId"]) => {
                // um pedido de imagem feito enquanto a página trocava pode se perder, e ela ficaria em branco
                if let Ok(Some(ask)) = pipe.cast.lock().map(|now| now.clone()) {
                    pipe.write("Page.stopScreencast", json!({}));
                    pipe.write("Page.startScreencast", ask);
                }
                Some(News::Loading(false))
            }
            Some("Inspector.targetCrashed") => return None,
            _ if msg["id"].as_u64().is_some_and(|id| id == pipe.copy.load(Ordering::Relaxed)) => {
                msg["result"]["result"]["value"].as_str().filter(|t| !t.is_empty()).map(|t| News::Copied(t.into()))
            }
            _ => None,
        };
        if new.is_some_and(|n| news.send_blocking(n).is_err()) {
            return Some(());
        }
    }
}

/// O quadro como o app desenha (BGRA).
fn picture(data: &str) -> Option<Arc<RenderImage>> {
    let raw = base64::engine::general_purpose::STANDARD.decode(data).ok()?;
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::BGRA);
    let mut jpeg = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(&raw[..]), options);
    let all = jpeg.decode().ok()?;
    let (w, h) = jpeg.dimensions()?;
    let all = image::RgbaImage::from_raw(w as u32, h as u32, all)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(all)])))
}

const SELECTED: &str = "(()=>{const a=document.activeElement;if(a&&a.type!=='password'&&typeof a.selectionStart==='number')\
return a.value.slice(a.selectionStart,a.selectionEnd);return String(getSelection())})()";

/// A rodinha deslizando. O passo é calculado quando a página está pronta para o próximo: no ritmo da tela do
/// app (75 por segundo, contra as 60 imagens do Chrome), de vez em quando uma imagem andava o dobro e tremia.
struct Roll {
    glide: Glide,
    /// até onde a página já foi
    sent: f32,
    x: f32,
    y: f32,
    with: u32,
    /// o mouse andou enquanto isso: a página fica sabendo no fim
    moved: Option<Do>,
    last: Option<Instant>,
}

impl Roll {
    fn new() -> Roll {
        Roll { glide: Glide::default(), sent: 0., x: 0., y: 0., with: 0, moved: None, last: None }
    }

    /// Soma um giro ao que falta andar; para o outro lado, o que faltava é esquecido.
    fn push(&mut self, by: f32) {
        let g = &self.glide;
        if (g.to.get() - g.at.get()) * by < 0. {
            g.jump(self.sent);
        }
        g.to.set(g.to.get() + by);
    }
}

/// O próximo pedido; com a rodinha deslizando, os passos dela (também `Do::Roll`) entram no meio. `None` quando a aba fechou.
fn next(pipe: &Pipe, rx: &mpsc::Receiver<Do>, held: &mut Option<Do>, roll: &mut Option<Roll>) -> Option<Do> {
    /// entre dois passos: numa página que nem rola, as respostas vêm na hora
    const PAUSE: Duration = Duration::from_millis(6);
    loop {
        let new = match (held.take(), &roll) {
            (Some(what), _) => Some(what),
            (None, None) => Some(rx.recv().ok()?),
            (None, Some(_)) => match rx.try_recv() {
                Ok(what) => Some(what),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => return None,
            },
        };
        match (new, roll.as_mut()) {
            (Some(Do::Roll { x, y, dy, with }), _) => {
                let r = roll.get_or_insert_with(Roll::new);
                (r.x, r.y, r.with) = (x, y, with);
                r.push(dy);
                continue;
            }
            (Some(what @ Do::Move { held: None, .. }), Some(r)) => {
                if let Do::Move { x, y, .. } = what {
                    (r.x, r.y) = (x, y);
                }
                r.moved = Some(what);
                continue;
            }
            (Some(what), _) => {
                if matches!(what, Do::Go(_) | Do::Reload | Do::Back | Do::Show(_)) {
                    *roll = None;
                }
                return Some(what);
            }
            (None, _) => {}
        }
        let Some(r) = roll.as_mut() else { continue };
        pipe.wait_step(r.last);
        if let Some(rest) = r.last.and_then(|t| PAUSE.checked_sub(t.elapsed())) {
            std::thread::sleep(rest);
        }
        r.last = Some(Instant::now());
        let more = r.glide.advance(r.glide.to.get(), 0.25);
        let dy = r.glide.at.get() - r.sent;
        // menos de um ponto não se vê: vai junto com o próximo
        if more && dy.abs() < 1. {
            continue;
        }
        r.sent += dy;
        let step = Do::Roll { x: r.x, y: r.y, dy, with: r.with };
        if !more {
            *held = r.moved.take();
            *roll = None;
        }
        if dy != 0. {
            return Some(step);
        }
    }
}

/// Cumpre os pedidos do app, em ordem, até a aba fechar.
fn obey(pipe: &Pipe, rx: &mpsc::Receiver<Do>) {
    let (mut size, mut on, mut space) = (None, false, false);
    let (mut held, mut roll) = (None, None);
    loop {
        let Some(mut what) = next(pipe, rx, &mut held, &mut roll) else { return };
        // um mouse manda até 1000 movimentos por segundo: tratando todos, uma página pesada não tem vez de se
        // desenhar. O próximo só vai quando ela terminar o anterior, já com a posição mais nova
        if matches!(what, Do::Move { .. } | Do::Wheel { .. }) {
            pipe.wait_page();
        }
        // do mouse que só anda (e da janela que muda de tamanho) vale o último; os giros da rodinha se somam
        while held.is_none() && matches!(what, Do::Move { .. } | Do::Size(..) | Do::Wheel { .. }) {
            match rx.try_recv() {
                Ok(Do::Wheel { x, y, dx, dy, with }) if matches!(what, Do::Wheel { with: w, .. } if w == with) => {
                    if let Do::Wheel { dx: sx, dy: sy, .. } = what {
                        what = Do::Wheel { x, y, dx: sx + dx, dy: sy + dy, with };
                    }
                }
                Ok(next @ (Do::Move { .. } | Do::Size(..))) if std::mem::discriminant(&next) == std::mem::discriminant(&what) => what = next,
                Ok(next) => {
                    held = Some(next);
                    break;
                }
                Err(_) => break,
            }
        }
        // a aba ainda está abrindo
        let start = Instant::now();
        while pipe.session.get().is_none() {
            if start.elapsed() > Duration::from_secs(15) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let mouse = |kind: &str, x: f32, y: f32, more: Value| {
            let mut m = json!({ "type": kind, "x": x, "y": y });
            for (k, v) in more.as_object().into_iter().flatten() {
                m[k] = v.clone();
            }
            match kind {
                "mouseMoved" | "mouseWheel" => pipe.write_paced(m),
                _ => pipe.write("Input.dispatchMouseEvent", m),
            }
        };
        let cast = |(w, h, scale): (u32, u32, f32)| {
            let (w, h) = ((w as f32 * scale).ceil(), (h as f32 * scale).ceil());
            let ask = json!({ "format": "jpeg", "quality": 92, "maxWidth": w, "maxHeight": h });
            if let Ok(mut now) = pipe.cast.lock() {
                *now = Some(ask.clone());
            }
            pipe.write("Page.startScreencast", ask)
        };
        let sent = match what {
            Do::Size(w, h, scale) => {
                let (w, h, scale) = (w.clamp(1, 8000), h.clamp(1, 8000), scale.clamp(0.5, 4.));
                size = Some((w, h, scale));
                let screen = json!({ "width": w, "height": h, "deviceScaleFactor": scale, "mobile": false });
                let sent = pipe.write("Emulation.setDeviceMetricsOverride", screen);
                if on {
                    pipe.write("Page.stopScreencast", json!({}));
                    cast((w, h, scale));
                }
                sent
            }
            Do::Show(show) => {
                on = show;
                // escondida, a página também para de gastar processador
                let state = if show { "active" } else { "frozen" };
                pipe.write("Page.setWebLifecycleState", json!({ "state": state }));
                // descongelada, ela só volta a se redesenhar depois de sair da frente e voltar
                if show {
                    if let Some(empty) = pipe.empty.get() {
                        pipe.write_to(None, "Target.activateTarget", json!({ "targetId": empty }));
                    }
                    pipe.write("Page.bringToFront", json!({}));
                }
                match (show, size) {
                    (true, Some(size)) => cast(size),
                    _ => {
                        if let Ok(mut now) = pipe.cast.lock() {
                            *now = None;
                        }
                        pipe.write("Page.stopScreencast", json!({}))
                    }
                }
            }
            Do::Go(url) => {
                go(pipe, &url);
                Some(0)
            }
            Do::Dark(dark) => pipe.write("Emulation.setEmulatedMedia", theme(dark)),
            Do::Reload => pipe.write("Page.reload", json!({})),
            Do::Back => pipe.write("Runtime.evaluate", json!({ "expression": "history.back()" })),
            Do::Move { x, y, held, with } => {
                let (name, number) = held.map_or(("none", 0), Button::cdp);
                mouse("mouseMoved", x, y, json!({ "button": name, "buttons": number, "modifiers": with }))
            }
            Do::Press { x, y, button, down, clicks, with } => {
                let kind = if down { "mousePressed" } else { "mouseReleased" };
                let (name, number) = button.cdp();
                let held = if down { number } else { 0 };
                mouse(kind, x, y, json!({ "button": name, "buttons": held, "clickCount": clicks, "modifiers": with }))
            }
            Do::Wheel { x, y, dx, dy, with } => mouse("mouseWheel", x, y, json!({ "deltaX": dx, "deltaY": dy, "modifiers": with })),
            // um passo, que já esperou a vez em `next`
            Do::Roll { x, y, dy, with } => mouse("mouseWheel", x, y, json!({ "deltaX": 0, "deltaY": dy, "modifiers": with })),
            Do::Space(down) => {
                let mut m = json!({ "type": "keyUp", "key": " ", "code": "Space", "windowsVirtualKeyCode": 32 });
                if down {
                    m["type"] = "keyDown".into();
                    m["text"] = " ".into();
                    m["autoRepeat"] = space.into();
                }
                space = down;
                pipe.write("Input.dispatchKeyEvent", m)
            }
            Do::Key(k) => {
                let mut m = json!({
                    "type": if k.text.is_some() { "keyDown" } else { "rawKeyDown" },
                    "key": k.name, "code": k.code, "windowsVirtualKeyCode": k.number, "modifiers": k.modifiers,
                });
                if let Some(t) = &k.text {
                    m["text"] = t.as_str().into();
                }
                if let Some(c) = k.command {
                    m["commands"] = json!([c]);
                }
                pipe.write("Input.dispatchKeyEvent", m);
                pipe.write(
                    "Input.dispatchKeyEvent",
                    json!({ "type": "keyUp", "key": k.name, "code": k.code, "windowsVirtualKeyCode": k.number, "modifiers": k.modifiers }),
                )
            }
            Do::Text(t) => pipe.write("Input.insertText", json!({ "text": t })),
            Do::Copy(cut) => {
                let id = pipe.write("Runtime.evaluate", json!({ "expression": SELECTED, "returnByValue": true }));
                pipe.copy.store(id.unwrap_or(0), Ordering::Relaxed);
                if cut {
                    let x = json!({ "type": "rawKeyDown", "key": "x", "code": "KeyX", "windowsVirtualKeyCode": 88, "modifiers": 2, "commands": ["cut"] });
                    pipe.write("Input.dispatchKeyEvent", x);
                }
                id
            }
        };
        if sent.is_none() {
            return;
        }
    }
}

/// A tecla do app, no que o Chrome entende.
pub fn key(stroke: &gpui_kit::Keystroke) -> Option<Do> {
    let m = &stroke.modifiers;
    let modifiers = modifiers(m);
    let bare = !m.control && !m.alt && !m.platform;
    let named = |name: &str, number: u32, text: Option<&str>| {
        let code = if name == " " { "Space" } else { name };
        Some(Do::Key(Key { name: name.into(), code: code.into(), number, text: text.filter(|_| bare).map(Into::into), modifiers, command: None }))
    };
    match stroke.key.as_str() {
        "enter" => return named("Enter", 13, Some("\r")),
        "tab" => return named("Tab", 9, None),
        "backspace" => return named("Backspace", 8, None),
        "delete" => return named("Delete", 46, None),
        "escape" => return named("Escape", 27, None),
        "left" => return named("ArrowLeft", 37, None),
        "up" => return named("ArrowUp", 38, None),
        "right" => return named("ArrowRight", 39, None),
        "down" => return named("ArrowDown", 40, None),
        "home" => return named("Home", 36, None),
        "end" => return named("End", 35, None),
        "pageup" => return named("PageUp", 33, None),
        "pagedown" => return named("PageDown", 34, None),
        "space" => return named(" ", 32, Some(" ")),
        _ => {}
    }
    if let Some(n) = stroke.key.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=12).contains(n)) {
        return named(&format!("F{n}"), 111 + n, None);
    }
    let typed = stroke.key_char.clone().filter(|c| !c.is_empty() && !m.control && !m.platform);
    let c = stroke.key.chars().next().filter(|_| stroke.key.chars().count() == 1);
    match (c, typed) {
        // letras com acento e o que mais o teclado compuser
        (_, Some(t)) if !t.is_ascii() || t.chars().count() > 1 => Some(Do::Text(t)),
        (Some(c), typed) if c.is_ascii() => {
            let up = c.to_ascii_uppercase();
            let code = match up {
                'A'..='Z' => format!("Key{up}"),
                '0'..='9' => format!("Digit{up}"),
                _ => String::new(),
            };
            let command = match (m.control && !m.alt, up, m.shift) {
                (true, 'A', _) => Some("selectAll"),
                (true, 'Z', false) => Some("undo"),
                (true, 'Z', true) | (true, 'Y', _) => Some("redo"),
                _ => None,
            };
            let number = if up.is_ascii_alphanumeric() { up as u32 } else { 0 };
            let name = typed.clone().unwrap_or_else(|| c.to_string());
            Some(Do::Key(Key { name, code, number, text: typed, modifiers, command }))
        }
        (_, Some(t)) => Some(Do::Text(t)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Button, Do, Kind, Live, News, address, allowed, forget, place};
    use crate::preview;
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};

    #[test]
    fn newest_frame_preserves_navigation_order() {
        let frame = || super::Arc::new(super::RenderImage::new(vec![image::Frame::new(image::RgbaImage::new(1, 1))]));
        let (tx, rx) = smol::channel::bounded(2);
        let mut pending = None;
        let latest = frame();
        tx.try_send(News::Frame(frame())).unwrap();
        tx.try_send(News::Frame(latest.clone())).unwrap();
        let mut next = || smol::block_on(super::next_news(&rx, &mut pending));
        assert!(matches!(next(), Some(News::Frame(f)) if super::Arc::ptr_eq(&f, &latest)));
        tx.try_send(News::Frame(frame())).unwrap();
        tx.try_send(News::Loading(true)).unwrap();
        drop(tx);
        assert!(matches!(next(), Some(News::Frame(_))));
        assert!(matches!(next(), Some(News::Loading(true))));
        assert!(next().is_none());
    }

    #[test]
    fn only_this_machine() {
        let ok = |t: &str| place(t);
        assert_eq!(ok("3000").as_deref(), Some("http://localhost:3000/"));
        assert_eq!(ok(" localhost:5173/a?b=1#c ").as_deref(), Some("http://localhost:5173/a?b=1#c"));
        assert_eq!(ok("https://127.0.0.1:8443").as_deref(), Some("https://127.0.0.1:8443/"));
        assert_eq!(ok("http://[::1]:80/x").as_deref(), Some("http://[::1]:80/x"));
        assert_eq!(ok("0.0.0.0:8000").as_deref(), Some("http://localhost:8000/"));
        assert_eq!(ok("app.localhost:3000").as_deref(), Some("http://app.localhost:3000/"));
        for bad in [
            "", "0", "99999", "example.com", "http://example.com", "http://localhost@evil.com", "localhost:80@evil.com",
            "http://localhost.evil.com", "http://127.0.0.1.evil.com", "http://evil.com/localhost", "http://localhost\\@evil.com",
            "javascript:alert(1)", "javascript://localhost/%0aalert(1)", "file:///etc/passwd", "chrome://settings", "http://192.168.0.1",
            "http://evil.com#.localhost", "data:text/html,x",
        ] {
            assert_eq!(ok(bad), None, "{bad}");
        }
        assert!(allowed("file:///a.html") && !allowed("chrome://settings") && !allowed("3000") && !allowed("file://outro/a"));
    }

    #[test]
    fn internet_addresses() {
        let ok = |t: &str| address(t);
        assert_eq!(ok("exemplo.com").as_deref(), Some("https://exemplo.com/"));
        assert_eq!(ok(" https://claude.ai/artifact/abC?x=1#y ").as_deref(), Some("https://claude.ai/artifact/abC?x=1#y"));
        assert_eq!(ok("http://Exemplo.com:8080?a").as_deref(), Some("http://exemplo.com:8080/?a"));
        assert_eq!(ok("192.168.0.1").as_deref(), Some("http://192.168.0.1/"));
        assert_eq!(ok("3000").as_deref(), Some("http://localhost:3000/"));
        for bad in [
            "", "duas palavras.com", "palavra", "https://", "http://a@evil.com", "javascript:alert(1)", "file:///etc/passwd",
            "chrome://settings", "data:text/html,x", "a.com:0", "a.com:x", "a.com:", "..", "localhost.", "127.1", "http://evil.com\\@a.com",
        ] {
            assert_eq!(ok(bad), None, "{bad}");
        }
        let web = Kind::Web("/x".into());
        assert!(web.allows("https://a.com/") && !web.allows("http://localhost:3000/") && !web.allows("file:///a") && !web.allows("chrome://settings"));
        assert!(Kind::Here.allows("http://localhost:3000/") && !Kind::Here.allows("https://a.com/"));
        assert_eq!(Kind::of("http://localhost:3000/"), Kind::Here);
        assert_eq!(Kind::of("file:///a.html"), Kind::Here);
        assert!(matches!(Kind::of("https://a.com/"), Kind::Web(_)));
    }

    #[test]
    fn the_internet_keeps_its_login_and_shares_one_chrome() {
        if preview::chrome().is_none() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("perfil");
        let web = || Kind::Web(dir.clone());
        let (port, seen) = serve(
            "<body style='margin:0;height:200px' onclick=\"if(event.clientY>190)document.body.style.background='#00f'\"><a href='/link' target=_blank style='position:absolute;left:0;top:0;width:100px;height:100px'>a</a>
             <button style='position:absolute;left:0;top:120px;width:100px;height:60px' onclick=\"window.open('/outra')\">b</button><script>
             fetch('/visto?'+(document.cookie||'nada')+'&'+navigator.userAgent.includes('Headless')).then(()=>document.cookie='conta=eu;max-age=9999')</script>",
        );
        let has = |what: &str| {
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(10) {
                if seen.lock().unwrap().iter().any(|l| l.contains(what)) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            false
        };
        let site = format!("http://site.test:{port}/");
        let (live, rx) = Live::open(site.clone(), web(), 1.);
        for l in [Do::Size(200, 200, 1.), Do::Show(true)] {
            live.send(l);
        }
        assert!(has("/visto?nada&false"), "{:?}", seen.lock().unwrap());
        assert!(until(&rx, |n| matches!(n, News::Loading(false)).then_some(())).is_some());
        // outra aba, no mesmo Chrome, já entra com a conta
        let (other, other_rx) = Live::open(format!("{site}segunda"), web(), 1.);
        for l in [Do::Size(200, 200, 1.), Do::Show(true)] {
            other.send(l);
        }
        assert!(has("GET /segunda") && has("/visto?conta=eu"), "{:?}", seen.lock().unwrap());
        assert!(until(&other_rx, |n| matches!(n, News::Frame(_)).then_some(())).is_some(), "a segunda aba não aparece");
        // a primeira volta à vista e continua se redesenhando, com a segunda ainda aberta
        other.send(Do::Show(false));
        live.send(Do::Show(false));
        live.send(Do::Show(true));
        live.send(Do::Go(format!("{site}volta")));
        assert!(until(&rx, |n| matches!(n, News::At(u) if u.ends_with("/volta")).then_some(())).is_some());
        assert!(until(&rx, |n| matches!(n, News::Loading(false)).then_some(())).is_some());
        live.send(Do::Press { x: 50., y: 195., down: true, button: Button::Left, clicks: 1, with: 0 });
        live.send(Do::Press { x: 50., y: 195., down: false, button: Button::Left, clicks: 1, with: 0 });
        assert!(until(&rx, |n| pixel(n, 190, 190).filter(|p| near(*p, [0, 0, 255]))).is_some(), "a primeira aba parou de se redesenhar");
        // um botão que abre janela avisa o app
        let click = |live: &Live, y: f32| [true, false].map(|down| live.send(Do::Press { x: 50., y, down, button: Button::Left, clicks: 1, with: 0 }));
        click(&live, 150.);
        let opened = until(&rx, |n| if let News::Window(u) = n { Some(u.clone()) } else { None });
        assert_eq!(opened, Some(format!("{site}outra")));
        // Ctrl ou o botão do meio num link: outra aba do painel
        for (button, with) in [(Button::Left, 2), (Button::Middle, 0)] {
            for down in [true, false] {
                live.send(Do::Press { x: 50., y: 50., button, down, clicks: 1, with });
            }
            let opened = until(&rx, |n| if let News::Window(u) = n { Some(u.clone()) } else { None });
            assert_eq!(opened, Some(format!("{site}link")), "{button:?}");
        }
        // fechar uma aba não fecha a outra, e o link com target=_blank abre nela
        drop(other);
        std::thread::sleep(Duration::from_millis(300));
        click(&live, 50.);
        assert!(has("GET /link"), "{:?}", seen.lock().unwrap());
        // para a máquina ele não vai
        live.send(Do::Go(format!("http://localhost:{port}/dentro")));
        // fecha tudo, espera o Chrome sair de verdade e abre de novo: a conta continua
        let closed = || {
            let start = Instant::now();
            while super::IN_USE.load(super::Ordering::Acquire) && start.elapsed() < Duration::from_secs(8) {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(!super::IN_USE.load(super::Ordering::Acquire), "o Chrome não fechou");
        };
        drop((live, rx, other_rx));
        closed();
        seen.lock().unwrap().clear();
        let (live, rx) = Live::open(site.clone(), web(), 1.);
        assert!(has("/visto?conta=eu"), "o login não ficou guardado {:?}", seen.lock().unwrap());
        assert!(!has_now(&seen, "/dentro"));
        // a janela de entrar: enquanto está aberta, o painel espera; fechada, volta a abrir
        drop((live, rx));
        let window = tmp.path().join("janela");
        std::fs::write(&window, "#!/bin/sh\necho \"$@\" > \"$0.args\"\nsleep 1\n").unwrap();
        std::fs::set_permissions(&window, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let entering = {
            let (window, dir, site) = (window.clone(), dir.clone(), site.clone());
            std::thread::spawn(move || super::sign_in(&window, &dir, &site))
        };
        let start = Instant::now();
        while !window.with_extension("args").exists() && start.elapsed() < Duration::from_secs(8) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let (_wait, wait_rx) = Live::open(site.clone(), web(), 1.);
        assert!(until(&wait_rx, |n| matches!(n, News::Gone(super::SIGN_IN)).then_some(())).is_some());
        assert_eq!(entering.join().unwrap(), Ok(()));
        let args = std::fs::read_to_string(window.with_extension("args")).unwrap();
        assert!(args.trim_end().ends_with(&site) && !args.contains("remote-debugging") && !args.contains("headless"), "{args}");
        assert!(super::sign_in(&window, &dir, "http://localhost:3000/").is_err());
        let (live, rx) = Live::open(site.clone(), web(), 1.);
        // apagar os logins, com o Chrome ainda fechando
        drop((live, rx));
        forget(&dir).unwrap();
        assert!(!dir.exists());
        seen.lock().unwrap().clear();
        let (_live, _rx) = Live::open(site, web(), 1.);
        assert!(has("/visto?nada"));
    }

    fn has_now(seen: &std::sync::Mutex<Vec<String>>, what: &str) -> bool {
        seen.lock().unwrap().iter().any(|l| l.contains(what))
    }

    /// Servidor de uma página só; conta quantos pedidos recebeu em cada caminho.
    fn serve(body: &'static str) -> (u16, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let log = seen.clone();
        std::thread::spawn(move || {
            for mut s in server.incoming().flatten() {
                // o Chrome abre conexões de reserva, sem pedir nada: uma não pode segurar as outras
                let log = log.clone();
                std::thread::spawn(move || {
                    let mut buf = [0; 4096];
                    let n = s.read(&mut buf).unwrap_or(0);
                    let line = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").to_string();
                    log.lock().unwrap().push(line);
                    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                });
            }
        });
        (port, seen)
    }

    /// Lê as novidades até uma servir.
    fn until<T>(rx: &smol::channel::Receiver<News>, mut f: impl FnMut(&News) -> Option<T>) -> Option<T> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(30) {
            match rx.try_recv() {
                Ok(n) => {
                    if let Some(t) = f(&n) {
                        return Some(t);
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        None
    }

    fn pixel(n: &News, x: u32, y: u32) -> Option<[u8; 3]> {
        let News::Frame(f) = n else { return None };
        let w = f.size(0).width.0 as u32;
        let b = f.as_bytes(0)?;
        let i = ((y * w + x) * 4) as usize;
        Some([*b.get(i + 2)?, *b.get(i + 1)?, *b.get(i)?])
    }

    fn near(a: [u8; 3], b: [u8; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 12)
    }

    #[test]
    fn a_live_page_takes_clicks_and_keys() {
        if preview::chrome().is_none() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let page = tmp.path().join("pá gina.html");
        std::fs::write(
            &page,
            "<body style='margin:0;background:#f00'><button style='position:absolute;left:0;top:0;width:100px;height:100px'
             onclick=\"document.body.style.background='#0f0';i.focus()\">a</button><input id=i style='position:absolute;top:150px'
             oninput=\"if(this.value=='oi é')document.body.style.background='#00f'\">",
        )
        .unwrap();
        let (live, rx) = Live::open(preview::url(&page), Kind::Here, 1.);
        live.send(Do::Size(400, 300, 1.));
        live.send(Do::Show(true));
        let red = until(&rx, |n| pixel(n, 390, 290).filter(|p| near(*p, [255, 0, 0])).map(|_| {
            let News::Frame(f) = n else { return (0, 0) };
            (f.size(0).width.0, f.size(0).height.0)
        }));
        assert_eq!(red, Some((400, 300)));
        for down in [true, false] {
            live.send(Do::Press { x: 50., y: 50., down, button: Button::Left, clicks: 1, with: 0 });
        }
        assert!(until(&rx, |n| pixel(n, 390, 290).filter(|p| near(*p, [0, 255, 0]))).is_some(), "o clique não chegou");
        for k in ["o", "i", "space"] {
            let c = if k == "space" { " " } else { k };
            let stroke = gpui_kit::Keystroke { key: k.into(), key_char: Some(c.into()), modifiers: Default::default() };
            live.send(super::key(&stroke).unwrap());
        }
        live.send(Do::Text("é".into()));
        assert!(until(&rx, |n| pixel(n, 390, 290).filter(|p| near(*p, [0, 0, 255]))).is_some(), "o teclado não chegou");
        // tela com o dobro de pontos
        let (live, rx) = Live::open(preview::url(&page), Kind::Here, 2.);
        live.send(Do::Size(400, 300, 2.));
        live.send(Do::Show(true));
        let wide = until(&rx, |n| if let News::Frame(f) = n { Some(f.size(0).width.0) } else { None });
        assert_eq!(wide, Some(800));
    }

    #[test]
    fn a_page_follows_the_app_theme() {
        if preview::chrome().is_none() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let page = tmp.path().join("tema.html");
        std::fs::write(&page, "<style>body{background:#f00}@media(prefers-color-scheme:dark){body{background:#00f}}</style>").unwrap();
        let (live, rx) = Live::open(preview::url(&page), Kind::Here, 1.);
        live.send(Do::Size(200, 200, 1.));
        live.send(Do::Show(true));
        for (dark, color) in [(false, [255, 0, 0]), (true, [0, 0, 255]), (false, [255, 0, 0])] {
            live.send(Do::Dark(dark));
            assert!(until(&rx, |n| pixel(n, 100, 100).filter(|p| near(*p, color))).is_some(), "escuro: {dark}");
        }
    }

    #[test]
    fn a_framed_page_can_be_zoomed_and_dragged() {
        if preview::chrome().is_none() {
            return;
        }
        // como um artefato: o conteúdo é de outro site, numa moldura
        let (inner, seen) = serve("<body style='margin:0;height:3000px'><script>
            for(const t of ['wheel','mousedown','mousemove','mouseup','contextmenu','keydown','keyup'])
            addEventListener(t,e=>fetch('/ev/'+t+'?'+[+e.ctrlKey,e.buttons??'',e.code??'',+!!e.repeat,devicePixelRatio,innerWidth]));
            </script>");
        let body = format!("<body style='margin:0'><iframe src='http://127.0.0.1:{inner}/' style='border:0;width:100vw;height:300px'></iframe>");
        let (outer, _) = serve(Box::leak(body.into_boxed_str()));
        let (live, rx) = Live::open(format!("http://localhost:{outer}/"), Kind::Here, 1.);
        live.send(Do::Size(300, 300, 1.));
        live.send(Do::Show(true));
        assert!(until(&rx, |n| matches!(n, News::Loading(false)).then_some(())).is_some());
        let has = |what: &str| {
            let start = Instant::now();
            while !has_now(&seen, what) && start.elapsed() < Duration::from_secs(4) {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(has_now(&seen, what), "{what} {:#?}", seen.lock().unwrap());
        };
        std::thread::sleep(Duration::from_millis(400));
        let middle = |down| Do::Press { x: 100., y: 100., button: Button::Middle, down, clicks: 1, with: 0 };
        live.send(middle(true));
        has("/ev/mousedown?0,4,");
        live.send(Do::Move { x: 120., y: 130., held: Some(Button::Middle), with: 0 });
        has("/ev/mousemove?0,4,");
        live.send(middle(false));
        has("/ev/mouseup?0,0,");
        // o botão direito abre o menu que a própria página desenha
        for down in [true, false] {
            live.send(Do::Press { x: 100., y: 100., button: Button::Right, down, clicks: 1, with: 0 });
        }
        has("/ev/mousedown?0,2,");
        has("/ev/contextmenu?0,");
        for down in [true, false] {
            live.send(Do::Press { x: 100., y: 100., button: Button::Left, down, clicks: 1, with: 0 });
        }
        live.send(Do::Space(true));
        live.send(Do::Space(true));
        has("/ev/keydown?0,,Space,1");
        assert!(!has_now(&seen, "/ev/keyup"));
        live.send(Do::Space(false));
        has("/ev/keyup?0,,Space");
        live.send(Do::Wheel { x: 100., y: 100., dx: 0., dy: -120., with: 2 });
        has("/ev/wheel?1,");
    }

    #[test]
    fn a_fast_mouse_leaves_time_to_draw() {
        if preview::chrome().is_none() {
            return;
        }
        // uma tela de desenho: redesenha tudo a cada movimento
        let (port, _) = serve("<body style='margin:0'><canvas id=k width=900 height=800></canvas><script>const g=k.getContext('2d');let n=0;
            addEventListener('mousemove',()=>{n++;g.clearRect(0,0,900,800);for(let i=0;i<4000;i++){g.fillStyle=`hsl(${i},60%,60%)`;
            g.fillRect((i*37+n*5)%900,(i*53+n*3)%800,30,20);g.fillText('t'+i,(i*37+n*5)%900,(i*53)%800)}})</script>");
        let (live, rx) = Live::open(format!("http://localhost:{port}/"), Kind::Here, 1.);
        live.send(Do::Size(900, 800, 1.));
        live.send(Do::Show(true));
        assert!(until(&rx, |n| matches!(n, News::Loading(false)).then_some(())).is_some());
        std::thread::sleep(Duration::from_millis(300));
        while rx.try_recv().is_ok() {}
        // um mouse de 1000 movimentos por segundo, por dois segundos
        let start = Instant::now();
        let (mut sent, mut frames) = (0, 0);
        while start.elapsed() < Duration::from_secs(2) {
            while sent < start.elapsed().as_millis() {
                sent += 1;
                live.send(Do::Move { x: (sent % 290) as f32, y: 100., held: None, with: 0 });
            }
            while let Ok(n) = rx.try_recv() {
                frames += matches!(n, News::Frame(_)) as u32;
            }
            std::thread::sleep(Duration::from_micros(300));
        }
        println!("QUADROS {frames}");
        // fluido são uns 120; a folga é para uma máquina ocupada
        assert!(frames > 30, "só {frames} quadros em 2 s");
    }

    #[test]
    #[ignore = "mede o primeiro evento de rolagem numa página local"]
    fn measure_scroll() {
        assert!(preview::chrome().is_some());
        let (port, seen) = serve("<body style='height:9000px'><script>addEventListener('scroll',()=>fetch('/scrolled'),{once:true})</script>");
        let (live, rx) = Live::open(format!("http://localhost:{port}/"), Kind::Here, 1.);
        live.send(Do::Size(400, 300, 1.));
        live.send(Do::Show(true));
        assert!(until(&rx, |n| matches!(n, News::Loading(false)).then_some(())).is_some());
        let start = Instant::now();
        live.send(Do::Roll { x: 50., y: 50., dy: 160., with: 0 });
        while !has_now(&seen, "/scrolled") && start.elapsed() < Duration::from_secs(5) {
            while rx.try_recv().is_ok() {}
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(has_now(&seen, "/scrolled"));
        eprintln!("wheel to local scroll callback {:?}", start.elapsed());
        drop(live);
        let start = Instant::now();
        while !rx.is_closed() && start.elapsed() < Duration::from_secs(5) {
            while rx.try_recv().is_ok() {}
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(rx.is_closed());
        eprintln!("close to disconnect {:?}", start.elapsed());
    }

    #[test]
    fn the_wheel_glides_to_the_right_place() {
        if preview::chrome().is_none() {
            return;
        }
        let (port, seen) = serve("<body style='margin:0;height:9000px'><script>let n=0,t;addEventListener('wheel',()=>n++,{passive:true});
            addEventListener('scroll',()=>{clearTimeout(t);t=setTimeout(()=>fetch('/fim?'+Math.round(scrollY)+'&'+(n>5)),250)})</script>");
        let (live, rx) = Live::open(format!("http://localhost:{port}/"), Kind::Here, 1.);
        live.send(Do::Size(300, 300, 1.));
        live.send(Do::Show(true));
        assert!(until(&rx, |n| matches!(n, News::Loading(false)).then_some(())).is_some());
        std::thread::sleep(Duration::from_millis(300));
        // com o mouse andando junto
        for i in 0..5 {
            live.send(Do::Roll { x: 100., y: 100., dy: 99., with: 0 });
            live.send(Do::Move { x: 100. + i as f32, y: 100., held: None, with: 0 });
            std::thread::sleep(Duration::from_millis(60));
        }
        // numa máquina ocupada ela pode parar no meio: vale chegar ao lugar certo, sem passar dele
        let start = Instant::now();
        while !has_now(&seen, "/fim?495&") && start.elapsed() < Duration::from_secs(8) {
            while rx.try_recv().is_ok() {}
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(has_now(&seen, "/fim?495&true"), "{:?}", seen.lock().unwrap());
    }

    #[test]
    fn a_hidden_page_comes_back_alive() {
        if preview::chrome().is_none() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let page = tmp.path().join("volta.html");
        std::fs::write(&page, "<body style='margin:0;height:200px;background:#f00' onclick=\"document.body.style.background='#00f'\">").unwrap();
        let (live, rx) = Live::open(preview::url(&page), Kind::Here, 1.);
        live.send(Do::Size(200, 200, 1.));
        live.send(Do::Show(true));
        assert!(until(&rx, |n| pixel(n, 190, 190).filter(|p| near(*p, [255, 0, 0]))).is_some());
        live.send(Do::Show(false));
        std::thread::sleep(Duration::from_millis(500));
        live.send(Do::Show(true));
        for down in [true, false] {
            live.send(Do::Press { x: 50., y: 50., down, button: Button::Left, clicks: 1, with: 0 });
        }
        assert!(until(&rx, |n| pixel(n, 190, 190).filter(|p| near(*p, [0, 0, 255]))).is_some(), "voltou parada");
    }

    #[test]
    fn a_page_cannot_leave_this_machine_or_open_windows() {
        if preview::chrome().is_none() {
            return;
        }
        let (port, seen) = serve(
            "<body style='margin:0;background:#f00'><script>
             (async()=>{const no=[];
             const q=async n=>{try{return (await navigator.permissions.query({name:n})).state}catch(e){return 'x'}};
             for(const n of ['camera','microphone','geolocation','notifications'])if(await q(n)=='granted')no.push(n);
             if(window.open('/janela'))no.push('open');
             const a=document.createElement('a');a.href='data:text/plain,x';a.download='x.txt';a.click();
             await fetch('/resultado?'+(no.join()||'nada'));
             setTimeout(()=>location='http://example.com/fora',100)})()</script>",
        );
        let (live, rx) = Live::open(format!("http://localhost:{port}/"), Kind::Here, 1.);
        live.send(Do::Size(200, 200, 1.));
        live.send(Do::Show(true));
        let blocked = until(&rx, |n| if let News::Blocked(u) = n { Some(u.clone()) } else { None });
        // o Chrome pode trocar http por https antes de pedir
        assert!(blocked.as_ref().is_some_and(|u| u.ends_with("://example.com/fora")), "{blocked:?} {:?}", seen.lock().unwrap());
        let seen = seen.lock().unwrap().clone();
        assert!(seen.iter().any(|l| l.contains("/resultado?nada")), "{seen:?}");
        assert!(!seen.iter().any(|l| l.contains("/janela")), "{seen:?}");
        // o app também não consegue mandar a página para fora
        live.send(Do::Go("http://example.com/".into()));
        live.send(Do::Reload);
        let at = until(&rx, |n| {
            assert!(!matches!(n, News::Failed(_)), "a página deu lugar a um erro");
            if let News::At(u) = n { Some(u.clone()) } else { None }
        });
        assert!(at.is_some_and(|u| u.starts_with("http://localhost:")));
    }

    #[test]
    fn closing_the_tab_closes_chrome_and_its_profile() {
        if preview::chrome().is_none() {
            return;
        }
        let profiles = || {
            let all = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten();
            all.filter(|e| e.file_name().to_string_lossy().starts_with("melven-page-")).map(|e| e.path()).collect::<Vec<_>>()
        };
        // outro teste pode estar com o dele aberto: procura pela página deste
        let tmp = tempfile::tempdir().unwrap();
        let page = tmp.path().join("fecha.html");
        std::fs::write(&page, "<body style='background:#f00'>").unwrap();
        let before = profiles();
        let (live, rx) = Live::open(preview::url(&page), Kind::Here, 1.);
        live.send(Do::Size(100, 100, 1.));
        live.send(Do::Show(true));
        assert!(until(&rx, |n| matches!(n, News::Frame(_)).then_some(())).is_some());
        // contar não serve: outro teste pode fechar o dele no meio
        assert!(profiles().iter().any(|p| !before.contains(p)));
        drop(live);
        let start = Instant::now();
        while !rx.is_closed() && start.elapsed() < Duration::from_secs(6) {
            let _ = rx.try_recv();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(rx.is_closed(), "o Chrome não fechou");
    }

    #[test]
    fn a_page_can_use_webgl() {
        if preview::chrome().is_none() {
            return;
        }
        let (port, seen) = serve("<script>fetch('/gl?'+!!document.createElement('canvas').getContext('webgl2'))</script>");
        let (_live, _rx) = Live::open(format!("http://localhost:{port}/"), Kind::Here, 1.);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) && !seen.lock().unwrap().iter().any(|l| l.contains("/gl?")) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(seen.lock().unwrap().iter().any(|l| l.contains("/gl?true")));
    }

    #[test]
    fn a_dead_server_is_reported() {
        if preview::chrome().is_none() {
            return;
        }
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let (_live, rx) = Live::open(format!("http://localhost:{port}/"), Kind::Here, 1.);
        assert!(until(&rx, |n| matches!(n, News::Failed(_)).then_some(())).is_some());
    }
}
