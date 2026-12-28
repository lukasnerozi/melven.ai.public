//! Eventos que os agentes mandam para a tela, e o Ollama, que conversa por HTTP.
use serde_json::Value;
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
    pub history: Vec<Value>, // mensagens anteriores (só o Ollama usa)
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

/// Tira blocos <think>…</think> (fechados ou ainda abertos) do texto do modelo.
fn strip_think(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some(i) = rest.find("<think>") {
        out.push_str(&rest[..i]);
        match rest[i..].find("</think>") {
            Some(j) => rest = &rest[i + j + "</think>".len()..],
            None => return out.trim_start().to_string(),
        }
    }
    out.push_str(rest);
    out.trim_start().to_string()
}

/// A mensagem como o Ollama espera: no chat ficam só os caminhos, e aqui eles viram imagens e texto.
fn with_files(m: &Value, sees: bool) -> Value {
    let mut m = m.clone();
    let Some(files) = m.as_object_mut().and_then(|m| m.remove("files")) else { return m };
    let mut content = m["content"].as_str().unwrap_or("").to_string();
    let mut pictures = vec![];
    for file in files.as_array().into_iter().flatten().filter_map(|f| f.as_str()) {
        let path = Path::new(file);
        if crate::attach::is_picture(path) {
            // o arquivo pode ter sumido: a conversa continua sem ele
            pictures.extend(std::fs::read(path).ok().filter(|_| sees).map(|b| Value::from(BASE64_STANDARD.encode(b))));
        } else if let Some(text) = crate::attach::read_text(path) {
            content.push_str(&format!("\n\nFile {}:\n{text}", path.file_name().unwrap_or_default().to_string_lossy()));
        }
    }
    m["content"] = content.trim().into();
    if !pictures.is_empty() {
        m["images"] = pictures.into();
    }
    m
}

fn ollama(run: &Run, send: &dyn Fn(Ev)) {
    let model = match run.model.clone().or_else(|| ollama_models().into_iter().next()) {
        Some(m) => m,
        None => return send(Ev::Error("Ollama isn't running or has no models (run: ollama serve)".into())),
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
    let messages: Vec<Value> = run.history.iter().chain([&asked]).map(|m| with_files(m, sees)).collect();
    let think = run.think && can(&model, "thinking");
    if run.think && !think {
        send(Ev::Info("This model answers without thinking first".into()));
    }
    let resp = ureq::post(&format!("{}/api/chat", ollama_host())).send_json(serde_json::json!({
        "model": model, "messages": messages, "stream": true, "think": think, "options": {"num_ctx": OLLAMA_WINDOW},
    }));
    let resp = match resp {
        Ok(r) => r,
        Err(e) => return send(Ev::Error(format!("Ollama: {e}"))),
    };
    send(Ev::Block);
    let (mut raw, mut shown) = (String::new(), 0usize);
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
        raw.push_str(o["message"]["content"].as_str().unwrap_or(""));
        let visible = strip_think(&raw);
        if visible.len() > shown && visible.is_char_boundary(shown) {
            send(Ev::Text(visible[shown..].to_string()));
            shown = visible.len();
        } else if raw.contains("<think>") && shown == 0 {
            send(Ev::Status("Thinking".into()));
        }
        if o["done"] == true {
            send(Ev::Context(o["prompt_eval_count"].as_u64().unwrap_or(0) + o["eval_count"].as_u64().unwrap_or(0)));
            if let Some(why) = cut_off(o["done_reason"].as_str().unwrap_or(""), !visible.trim().is_empty()) {
                send(Ev::Info(why.into()));
            }
            let n = o["eval_count"].as_f64().unwrap_or(0.0);
            let dur = o["eval_duration"].as_f64().unwrap_or(0.0) / 1e9;
            if dur > 0.0 {
                send(Ev::Info(format!("{n:.0} tokens · {:.1} tok/s", n / dur)));
            }
        }
    }
    send(Ev::History(asked));
    let answer = strip_think(&raw);
    if !answer.trim().is_empty() {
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
        _ => ollama_models().into_iter().map(|m| (m.clone(), m)).collect(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn attachments_become_images_and_text() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (tmp.path().join("a.png"), tmp.path().join("b.txt"));
        std::fs::write(&a, "abc").unwrap();
        std::fs::write(&b, "linha").unwrap();
        let m = serde_json::json!({"role": "user", "content": "oi", "files": [a, b, "/sumiu.png"]});
        let sent = serde_json::json!({"role": "user", "content": "oi\n\nFile b.txt:\nlinha", "images": ["YWJj"]});
        assert_eq!(super::with_files(&m, true), sent);
        assert!(super::with_files(&m, false).get("images").is_none());
        let plain = serde_json::json!({"role": "user", "content": "oi"});
        assert_eq!(super::with_files(&plain, true), plain);
    }

    #[test]
    fn says_why_an_answer_stopped() {
        assert!(super::cut_off("length", false).unwrap().contains("Think"));
        assert!(super::cut_off("length", true).unwrap().contains("cut off"));
        assert_eq!(super::cut_off("stop", true), None);
    }
}
