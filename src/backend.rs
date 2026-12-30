//! Eventos que os agentes mandam para a tela, e o Ollama, que conversa por HTTP.
use serde_json::Value;
use std::sync::{Arc, LazyLock, Mutex};
use crate::cache::{Cache, Stamp, stamp};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Debug, Clone)]
pub enum Ev {
    Text(String),
    Block,
    Tool(String),
    ToolErr(String),
    /// gráfico pedido pelo agente, e a resposta da ferramenta (id, resumo)
    Chart(Box<crate::chart::Chart>),
    ChartDone(String, String),
    Info(String),
    Error(String),
    Session(String),
    /// Ollama: a resposta completa, para guardar no histórico
    History(Value),
    Model(String),
    /// o título que o agente deu à conversa
    Title(String),
    Status(String),
    /// mensagem da pessoa que apareceu no terminal
    User(String),
    /// fala da pessoa numa conversa por voz
    Spoken(String),
    /// fala numa ligação do Claude ou do Antigravity, só para mostrar (true = da pessoa); não é um pedido
    Talk(bool, String),
    /// o resto da última fala do agente, que tinha chegado pela metade
    TalkMore(String),
    /// a última fala deste lado, corrigida ou com mais palavras
    TalkNow(bool, String),
    /// a fala que a tela mostrou cortada, e ela inteira
    TalkWhole(bool, String, String),
    /// comando que ficou rodando em segundo plano, ou que terminou
    Task(crate::services::Task),
    /// a voz do agente ligou ou desligou
    Voice(bool),
    /// o que acontece na ligação: microfone aberto, pensando ou falando
    Call(crate::term::Call),
    /// o terminal abriu e aceita mensagens
    Ready,
    /// o agente começou a trabalhar por conta própria
    Busy,
    /// o terminal pede para escolher algo (ou já não pede)
    Menu(Option<crate::term::Menu>),
    /// o terminal fechou; com o motivo, se foi por erro
    Closed(String),
    /// tokens no contexto do chat
    Context(u64),
    Done,
}

impl Ev {
    /// Sinal de que o agente está mesmo trabalhando (o terminal avisa quando acabar).
    pub fn is_work(&self) -> bool {
        matches!(self, Ev::Text(_) | Ev::Block | Ev::Tool(_) | Ev::Chart(_) | Ev::Status(_) | Ev::Busy | Ev::Done)
    }
}

pub struct Run {
    pub history: std::sync::Arc<Vec<Value>>, // mensagens anteriores (só o Ollama usa)
    pub prompt: String,
    /// caminhos dos anexos
    pub files: Vec<String>,
    pub model: Option<String>,
    /// pensar antes de responder
    pub think: bool,
    /// marcado pela interface quando o usuário para a resposta
    pub stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

pub fn short(s: &str, n: usize) -> String {
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= n { s } else { s.chars().take(n - 1).collect::<String>() + "…" }
}

pub fn spawn(run: Run) -> smol::channel::Receiver<Ev> {
    let (tx, rx) = smol::channel::unbounded();
    std::thread::spawn(move || {
        let send = |e: Ev| {
            let _ = tx.send_blocking(e);
        };
        ollama(&run, &send);
        send(Ev::Done);
    });
    rx
}

pub fn codex_default_model() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    let txt = std::fs::read_to_string(format!("{home}/.codex/config.toml")).ok()?;
    let v: toml::Value = toml::from_str(&txt).ok()?;
    v.get("model")?.as_str().map(String::from)
}

pub fn ollama_host() -> String {
    let h = std::env::var("OLLAMA_HOST").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
    if h.starts_with("http") { h } else { format!("http://{h}") }
}

pub fn ollama_models() -> Vec<String> {
    ureq::get(&format!("{}/api/tags", ollama_host()))
        .timeout(std::time::Duration::from_secs(3))
        .call()
        .ok()
        .and_then(|r| r.into_json::<Value>().ok())
        .map(|v| v["models"].as_array().into_iter().flatten().filter_map(|m| m["name"].as_str().map(String::from)).collect())
        .unwrap_or_default()
}

/// Tokens que cabem numa conversa do Ollama (o padrão dele, 4096, acaba em poucas mensagens).
pub const OLLAMA_WINDOW: u64 = 16_384;

/// O modelo sabe fazer isto? "thinking" é pensar antes de responder, "vision" é ver imagens. Pedir a um
/// que não sabe é erro.
fn can(model: &str, what: &str) -> bool {
    ureq::post(&format!("{}/api/show", ollama_host()))
        .timeout(std::time::Duration::from_secs(3))
        .send_json(serde_json::json!({"model": model}))
        .ok()
        .and_then(|r| r.into_json::<Value>().ok())
        .is_some_and(|v| v["capabilities"].as_array().is_some_and(|c| c.iter().any(|c| c == what)))
}

/// Por que a resposta parou no meio, se parou.
fn cut_off(reason: &str, answered: bool) -> Option<&'static str> {
    match (reason, answered) {
        ("length", true) => Some("The answer was cut off: this conversation is full. Start a new chat to continue."),
        ("length", false) => Some("No answer: thinking used up the space in this conversation. Turn off Think or start a new chat."),
        _ => None,
    }
}

/// Guarda apenas o prefixo de uma possível tag entre fragmentos do Ollama.
#[derive(Default)]
struct Answer {
    text: String,
    pending: String,
    thinking: bool,
}

impl Answer {
    fn push(&mut self, chunk: &str) {
        for ch in chunk.chars() {
            if ch == '<' {
                self.flush_pending();
                self.pending.push(ch);
            } else if self.pending.is_empty() {
                if !self.thinking && (!self.text.is_empty() || !ch.is_whitespace()) {
                    self.text.push(ch);
                }
            } else {
                self.pending.push(ch);
                let tag = if self.thinking { "</think>" } else { "<think>" };
                if self.pending == tag {
                    self.thinking = !self.thinking;
                    self.pending.clear();
                } else if !tag.starts_with(&self.pending) {
                    self.flush_pending();
                }
            }
        }
    }

    fn flush_pending(&mut self) {
        if !self.thinking {
            self.text.push_str(&self.pending);
        }
        self.pending.clear();
    }
}

type Encoded = Cache<(Stamp, Arc<str>)>;
static IMAGES: LazyLock<Mutex<Encoded>> = LazyLock::new(|| Mutex::new(Cache::new(16 * 1024 * 1024)));

fn encoded(path: &Path) -> Option<Arc<str>> {
    let current = stamp(path)?;
    if let Some((old, data)) = IMAGES.lock().ok()?.get(path)
        && *old == current
    {
        return Some(data.clone());
    }
    let text: Arc<str> = BASE64_STANDARD.encode(std::fs::read(path).ok()?).into();
    if stamp(path) == Some(current) {
        IMAGES.lock().ok()?.put(path.into(), (current, text.clone()), text.len());
    }
    Some(text)
}

#[derive(serde::Serialize)]
#[serde(untagged)]
enum Message<'a> {
    Plain(&'a Value),
    Attached {
        #[serde(flatten)]
        fields: Value,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        images: Vec<Arc<str>>,
    },
}

#[derive(serde::Serialize)]
struct Request<'a> {
    model: &'a str,
    messages: Vec<Message<'a>>,
    stream: bool,
    think: bool,
    options: Value,
}

/// Só as mensagens com anexos mudam na transmissão.
fn with_files(m: &Value, sees: bool) -> Message<'_> {
    let Some(files) = m.get("files") else { return Message::Plain(m) };
    let mut fields = m.clone();
    if let Some(map) = fields.as_object_mut() {
        map.remove("files");
        map.remove("images");
    }
    let mut content = m["content"].as_str().unwrap_or("").to_string();
    let mut images = vec![];
    for file in files.as_array().into_iter().flatten().filter_map(|f| f.as_str()) {
        let path = Path::new(file);
        if crate::attach::is_picture(path) {
            if sees { images.extend(encoded(path)); }
        } else if let Some(text) = crate::attach::read_text(path) {
            content.push_str(&format!("\n\nFile {}:\n{text}", path.file_name().unwrap_or_default().to_string_lossy()));
        }
    }
    fields["content"] = content.trim().into();
    Message::Attached { fields, images }
}

fn ollama(run: &Run, send: &dyn Fn(Ev)) {
    if let Err(e) = crate::ollama::ensure() {
        return send(Ev::Error(e));
    }
    let model = match run.model.clone().or_else(|| ollama_models().into_iter().next()) {
        Some(m) => m,
        None => return send(Ev::Error("There is no local model yet. Open the model menu, next to the message box, and download one.".into())),
    };
    send(Ev::Model(model.clone()));
    let mut asked = serde_json::json!({"role": "user", "content": run.prompt});
    if !run.files.is_empty() {
        asked["files"] = serde_json::json!(run.files);
    }
    let picture = |m: &Value| m["files"].as_array().is_some_and(|f| f.iter().any(|f| crate::attach::is_picture(Path::new(f.as_str().unwrap_or("")))));
    let sees = (picture(&asked) || run.history.iter().any(picture)) && can(&model, "vision");
    if picture(&asked) && !sees {
        return send(Ev::Error(format!("{model} can't see images. Choose a model with vision and send it again.")));
    }
    let messages = run.history.iter().chain([&asked]).map(|m| with_files(m, sees)).collect();
    let think = run.think && can(&model, "thinking");
    if run.think && !think {
        send(Ev::Info("This model answers without thinking first".into()));
    }
    let resp = ureq::post(&format!("{}/api/chat", ollama_host())).send_json(Request {
        model: &model, messages, stream: true, think, options: serde_json::json!({"num_ctx": OLLAMA_WINDOW}),
    });
    let resp = match resp {
        Ok(r) => r,
        Err(e) => return send(Ev::Error(format!("Ollama: {e}"))),
    };
    send(Ev::Block);
    let mut answer = Answer::default();
    for line in BufReader::new(resp.into_reader()).lines().map_while(Result::ok) {
        if run.stop.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        let Ok(o) = serde_json::from_str::<Value>(&line) else { continue };
        if let Some(e) = o["error"].as_str() {
            return send(Ev::Error(format!("Ollama: {e}")));
        }
        if o["message"]["thinking"].as_str().is_some_and(|t| !t.is_empty()) {
            send(Ev::Status("Thinking".into()));
        }
        let shown = answer.text.len();
        answer.push(o["message"]["content"].as_str().unwrap_or(""));
        if o["done"] == true {
            answer.flush_pending();
        }
        if answer.text.len() > shown {
            send(Ev::Text(answer.text[shown..].to_string()));
        } else if answer.thinking && shown == 0 {
            send(Ev::Status("Thinking".into()));
        }
        if o["done"] == true {
            send(Ev::Context(o["prompt_eval_count"].as_u64().unwrap_or(0) + o["eval_count"].as_u64().unwrap_or(0)));
            if let Some(why) = cut_off(o["done_reason"].as_str().unwrap_or(""), !answer.text.is_empty()) {
                send(Ev::Info(why.into()));
            }
            let n = o["eval_count"].as_f64().unwrap_or(0.0);
            let dur = o["eval_duration"].as_f64().unwrap_or(0.0) / 1e9;
            if dur > 0.0 {
                send(Ev::Info(format!("{n:.0} tokens · {:.1} tok/s", n / dur)));
            }
        }
    }
    let shown = answer.text.len();
    answer.flush_pending();
    if answer.text.len() > shown {
        send(Ev::Text(answer.text[shown..].to_string()));
    }
    send(Ev::History(asked));
    let answer = answer.text;
    if !answer.is_empty() {
        send(Ev::History(serde_json::json!({"role": "assistant", "content": answer})));
    }
}

/// (id, rótulo) dos modelos que dá para usar com cada agente. Pode demorar (agy, Ollama).
pub fn model_options(agent: &str) -> Vec<(String, String)> {
    match agent {
        "claude" => vec![
            ("opus".into(), "Opus".into()),
            ("sonnet".into(), "Sonnet".into()),
            ("haiku".into(), "Haiku".into()),
        ],
        "codex" => codex_default_model().map(|m| vec![(m.clone(), m)]).unwrap_or_default(),
        "gemini" => Command::new("agy")
            .arg("models")
            .stderr(Stdio::null())
            .output()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .filter_map(|l| l.split_once('\t'))
                    .map(|(id, name)| (id.trim().to_string(), name.trim().to_string()))
                    .collect()
            })
            .unwrap_or_default(),
        _ => {
            // desligado, a lista viria vazia
            let _ = crate::ollama::ensure();
            ollama_models().into_iter().map(|m| (m.clone(), m)).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn streamed_thoughts_never_reach_the_answer() {
        for (raw, expected) in [
            ("  <think>abc</think>  olá<think>🤫</think>! ", "olá! "),
            ("<think>aberto</thi", ""),
            ("  x <<think>a</think>y<th", "x <y<th"),
            ("  <texto> 🦀", "<texto> 🦀"),
        ] {
            for (i, _) in raw.char_indices() {
                let mut a = super::Answer::default();
                a.push(&raw[..i]);
                assert!(expected.starts_with(&a.text));
                a.push(&raw[i..]);
                a.flush_pending();
                assert_eq!(a.text, expected);
            }
        }
    }

    #[test]
    fn attachments_become_images_and_text() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (tmp.path().join("a.png"), tmp.path().join("b.txt"));
        std::fs::write(&a, "abc").unwrap();
        std::fs::write(&b, "linha").unwrap();
        let m = serde_json::json!({"role": "user", "content": "oi", "files": [a, b, "/sumiu.png"]});
        let sent = serde_json::json!({"role": "user", "content": "oi\n\nFile b.txt:\nlinha", "images": ["YWJj"]});
        assert_eq!(serde_json::to_value(super::with_files(&m, true)).unwrap(), sent);
        assert!(serde_json::to_value(super::with_files(&m, false)).unwrap().get("images").is_none());
        let before = super::encoded(&a).unwrap();
        assert!(std::sync::Arc::ptr_eq(&before, &super::encoded(&a).unwrap()));
        std::fs::write(&a, "changed").unwrap();
        assert_ne!(before, super::encoded(&a).unwrap());
        let plain = serde_json::json!({"role": "user", "content": "oi"});
        assert_eq!(serde_json::to_value(super::with_files(&plain, true)).unwrap(), plain);
    }

    #[test]
    #[ignore = "mede a preparação do POST local sem inferência"]
    fn measure_ollama() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("image.png");
        std::fs::write(&path, vec![1u8; 1024 * 1024]).unwrap();
        let mut history = vec![serde_json::json!({"role":"user", "content":"x".repeat(200)}); 10000];
        for mode in ["text", "image", "cached"] {
            if mode == "image" { history[0]["files"] = serde_json::json!([path]); }
            let start = std::time::Instant::now();
            let messages = history.iter().map(|m| super::with_files(m, true)).collect();
            let request = super::Request { model: "test", messages, stream: true, think: false, options: serde_json::json!({}) };
            let prep = start.elapsed();
            let start = std::time::Instant::now();
            let wire = serde_json::to_vec(&request).unwrap();
            eprintln!("{mode}: prepare {prep:?}, encode {:?}, {} bytes, {}", start.elapsed(), wire.len(), crate::cache::memory());
        }
    }

    #[test]
    fn says_why_an_answer_stopped() {
        assert!(super::cut_off("length", false).unwrap().contains("Think"));
        assert!(super::cut_off("length", true).unwrap().contains("cut off"));
        assert_eq!(super::cut_off("stop", true), None);
    }
}
