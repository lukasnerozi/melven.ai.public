//! O OpenCode, que conversa pelo `opencode acp` (JSON, uma mensagem por linha) em vez de um terminal
//! escondido: não abre porta de rede e já diz o que é texto, ação ou pedido de permissão.
//! Por padrão ele faz tudo sem perguntar; aqui, cada conversa abre com as regras do Melven.

use crate::backend::{Ev, ollama_host, ollama_models, short};
use crate::store::data_dir;
use crate::term::{Cmd, Menu};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, mpsc};
use std::time::Duration;

/// Tokens de uma conversa com modelo do Ollama: só as instruções do OpenCode já passam de 9 mil.
pub const WINDOW: u64 = 32_768;

/// O tamanho da conversa que o OpenCode informou por último.
static SIZE: AtomicU64 = AtomicU64::new(WINDOW);

pub fn window() -> u64 {
    SIZE.load(Ordering::Relaxed)
}

type Commands = Vec<(String, String)>;

/// Os comandos "/" que ele contou, por pasta.
static COMMANDS: LazyLock<Mutex<HashMap<String, Commands>>> = LazyLock::new(Default::default);

pub fn commands(cwd: &str) -> Option<Commands> {
    COMMANDS.lock().unwrap_or_else(|e| e.into_inner()).get(cwd).cloned()
}

fn home() -> PathBuf {
    data_dir().join("opencode")
}

/// O programa que a pessoa instalou.
pub fn program() -> Option<PathBuf> {
    crate::settings::which("opencode").then(|| "opencode".into())
}

/// O que vale em toda conversa: ler o projeto é livre; o resto pergunta. A última regra que combina vence.
fn rules() -> Value {
    let rule = |action: &str, resource: &str, effect: &str| json!({"action": action, "resource": resource, "effect": effect});
    let mut all = vec![rule("*", "*", "ask")];
    all.extend(["read", "glob", "grep", "skill", "question", "subagent"].map(|a| rule(a, "*", "allow")));
    all.extend(["*.env", "*.env.*"].map(|f| rule("read", f, "ask")));
    all.push(rule("read", "*.env.example", "allow"));
    all.push(rule("external_directory", "*", "ask"));
    all.into()
}

/// A configuração só desta sessão: os arquivos da pessoa ficam como estão.
fn config(models: &[String]) -> Value {
    // também em cada agente: as regras de um projeto no agente viriam depois das gerais
    let agent = json!({"permissions": rules()});
    let mut agents = json!({"build": agent, "plan": agent, "general": agent, "explore": agent});
    // os que só leem continuam sem mudar arquivos
    for a in ["plan", "explore"] {
        if let Some(r) = agents[a]["permissions"].as_array_mut() {
            r.push(json!({"action": "edit", "resource": "*", "effect": "deny"}));
        }
    }
    // o título é do Melven; o dele fazia um modelo local pensar quase dois minutos antes de responder
    agents["title"] = json!({"disabled": true});
    let sizes: serde_json::Map<String, Value> =
        models.iter().map(|m| (m.clone(), json!({"limit": {"context": WINDOW, "output": 8192}}))).collect();
    json!({
        "update": "disable",
        "share": "disabled",
        "default_agent": "build",
        "permissions": rules(),
        "agents": agents,
        "providers": {"ollama": {"settings": {"baseURL": format!("{}/v1", ollama_host())}, "models": sizes}},
    })
}

// ---------------------------------------------------------------- confiar no projeto

/// Os arquivos do projeto que o OpenCode obedece ao abrir: plugins e servidores deles rodam sem perguntar.
fn own_setup(cwd: &Path) -> Vec<PathBuf> {
    let user = std::env::home_dir().unwrap_or_default();
    cwd.ancestors()
        .take_while(|d| *d != user)
        .flat_map(|d| ["opencode.json", "opencode.jsonc", ".opencode"].map(|n| d.join(n)))
        .filter(|p| p.exists())
        .collect()
}

fn trusted() -> Vec<String> {
    std::fs::read(home().join("trusted.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn trust(cwd: &str) {
    let mut all = trusted();
    all.push(cwd.into());
    let _ = std::fs::create_dir_all(home());
    if let Ok(b) = serde_json::to_vec(&all) {
        let _ = crate::store::replace(&home().join("trusted.json"), &b);
    }
}

// ---------------------------------------------------------------- as perguntas

/// Monta a tela que `ask::read` entende: título, trecho em letra de código e opções.
fn screen(title: &str, notes: &[String], code: &str, options: &[String], selected: usize) -> Menu {
    let mut lines = vec![title.to_string(), String::new()];
    for n in notes {
        lines.extend([n.clone(), String::new()]);
    }
    if !code.is_empty() {
        lines.extend(code.lines().map(|l| format!("│ {l}")));
        lines.push(String::new());
    }
    let first = lines.len();
    lines.extend(options.iter().enumerate().map(|(n, o)| format!("{}. {o}", n + 1)));
    let options = (first..lines.len()).collect();
    lines.extend([String::new(), "esc to cancel".into()]);
    Menu { lines, options, selected }
}

/// Caracteres que mudam a ordem do texto ou somem na tela esconderiam parte de um comando.
fn plain(s: &str) -> String {
    let hidden = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    s.chars().map(|c| if hidden(c) || (c.is_control() && c != '\n' && c != '\t') { '\u{fffd}' } else { c }).collect()
}

/// O que ele quer fazer, inteiro no caso de um comando.
fn permission(call: &Value, options: &[Value], selected: usize) -> Menu {
    let input = &call["rawInput"];
    let title = plain(call["title"].as_str().unwrap_or(""));
    let mut notes = vec![];
    let (what, code) = if let Some(cmd) = input["command"].as_str() {
        ("OpenCode wants to run this command", plain(cmd))
    } else if call["kind"] == "edit" {
        let mut code = String::new();
        for c in call["content"].as_array().into_iter().flatten().filter(|c| c["type"] == "diff") {
            code += &diff(c["oldText"].as_str().unwrap_or(""), c["newText"].as_str().unwrap_or(""));
        }
        notes.push(title.clone());
        ("OpenCode wants to change a file", plain(&code))
    } else {
        let detail = match input.as_object() {
            Some(o) if !o.is_empty() => serde_json::to_string_pretty(input).unwrap_or_default(),
            _ => String::new(),
        };
        notes.push(title.clone());
        ("OpenCode asks for permission", plain(&detail))
    };
    // o que vem de fora em `rawInput` pode não dizer tudo: a pasta fora do projeto aparece no título
    if call["name"] == "external_directory" && !notes.contains(&title) {
        notes.push(title);
    }
    notes.retain(|n| !n.trim().is_empty());
    let names: Vec<String> = options
        .iter()
        .map(|o| match o["kind"].as_str().unwrap_or("") {
            "allow_once" => "Allow once".into(),
            "allow_always" => "Always allow  Similar requests in this project won't ask again".into(),
            "reject_once" | "reject_always" => "Don't allow".into(),
            _ => plain(o["name"].as_str().unwrap_or("Option")),
        })
        .collect();
    screen(what, &notes, &code, &names, selected)
}

/// As linhas que saem e as que entram, sem as iguais do começo e do fim.
fn diff(old: &str, new: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    let part = |sign: char, l: &[&str]| l.iter().map(|l| format!("{sign} {l}\n")).collect::<String>();
    part('-', &a[head..a.len() - tail]) + &part('+', &b[head..b.len() - tail])
}

/// A ação como o app a mostra nos passos.
fn step(name: &str, title: &str, input: &Value) -> String {
    let get = |k: &str| input[k].as_str().filter(|s| !s.is_empty());
    let file = || get("path").or(get("filePath")).unwrap_or(title);
    let text = match name {
        "shell" => return format!("$ {}", short(get("command").unwrap_or(title), 110)),
        "read" => format!("Read {}", file()),
        "write" => format!("Write {}", file()),
        "edit" | "patch" => format!("Edit {}", file()),
        "glob" | "grep" => format!("Grep {}", get("pattern").unwrap_or(title)),
        "webfetch" => format!("WebFetch {}", get("url").unwrap_or(title)),
        "websearch" => format!("WebSearch {}", get("query").unwrap_or(title)),
        _ => format!("{name} {title}"),
    };
    short(&text, 110)
}

// ---------------------------------------------------------------- a conversa

enum In {
    Cmd(Cmd),
    Msg(Value),
    /// o programa fechou
    End,
    /// o app fechou a conversa
    Quit,
}

enum Ask {
    Permission { id: Value, call: Value, options: Vec<Value> },
    Model,
}

struct Tool {
    name: String,
    title: String,
    input: Value,
    shown: bool,
}

struct Agent<'a> {
    to: ChildStdin,
    ev: &'a dyn Fn(Ev),
    cwd: String,
    next: u64,
    session: String,
    /// o pedido em andamento
    turn: Option<u64>,
    /// mensagens que esperam a vez: ele responde uma por vez
    queue: VecDeque<(String, Vec<PathBuf>)>,
    asks: VecDeque<Ask>,
    at: usize,
    models: Vec<(String, String)>,
    model: String,
    tools: HashMap<String, Tool>,
    warned: bool,
}

fn picture(p: &Path) -> Option<Value> {
    let kind = match p.extension()?.to_str()?.to_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => return None,
    };
    Some(json!({"type": "image", "mimeType": kind, "data": BASE64_STANDARD.encode(std::fs::read(p).ok()?)}))
}

/// "ollama/qwen3.5:2b" no botão é só "qwen3.5:2b".
fn model_name(id: &str) -> String {
    id.split_once('/').map_or(id, |(_, n)| n).to_string()
}

fn last_model() -> PathBuf {
    home().join("model")
}

impl Agent<'_> {
    fn write(&mut self, v: Value) -> Result<(), String> {
        writeln!(self.to, "{v}").and_then(|_| self.to.flush()).map_err(|e| format!("It stopped answering: {e}"))
    }

    fn call(&mut self, method: &str, params: Value) -> Result<u64, String> {
        self.next += 1;
        self.write(json!({"jsonrpc": "2.0", "id": self.next, "method": method, "params": params}))?;
        Ok(self.next)
    }

    /// Lê os modelos e o de agora na resposta ou no aviso dele.
    fn options(&mut self, list: &Value) {
        let Some(o) = list.as_array().into_iter().flatten().find(|o| o["id"] == "model") else { return };
        self.models = o["options"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| Some((m["value"].as_str()?.to_string(), m["name"].as_str()?.to_string())))
            .collect();
        self.model = o["currentValue"].as_str().unwrap_or("").into();
        (self.ev)(Ev::Model(model_name(&self.model)));
    }

    fn show(&self) {
        let menu = self.asks.front().map(|a| match a {
            Ask::Permission { call, options, .. } => permission(call, options, self.at),
            Ask::Model => {
                let name = |(id, name): &(String, String)| format!("{}{}", plain(name), if *id == self.model { " ✔" } else { "" });
                screen("Select a model", &[], "", &self.models.iter().map(name).collect::<Vec<_>>(), self.at)
            }
        });
        (self.ev)(Ev::Menu(menu));
    }

    fn ask(&mut self, a: Ask) {
        self.asks.push_back(a);
        if self.asks.len() == 1 {
            self.first();
        }
    }

    /// A pergunta da frente mudou: marca a opção certa e mostra.
    fn first(&mut self) {
        self.at = match self.asks.front() {
            Some(Ask::Model) => self.models.iter().position(|(id, _)| *id == self.model).unwrap_or(0),
            _ => 0,
        };
        self.show();
    }

    fn count(&self) -> usize {
        match self.asks.front() {
            Some(Ask::Permission { options, .. }) => options.len(),
            Some(Ask::Model) => self.models.len(),
            None => 0,
        }
    }

    fn pick(&mut self, n: usize) -> Result<(), String> {
        if n >= self.count() {
            return Ok(());
        }
        match self.asks.pop_front() {
            Some(Ask::Permission { id, options, .. }) => {
                let outcome = json!({"outcome": "selected", "optionId": options[n]["optionId"]});
                self.write(json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": outcome}}))?;
            }
            Some(Ask::Model) => {
                let id = self.models[n].0.clone();
                self.set_model(&id)?;
                let _ = std::fs::create_dir_all(home());
                let _ = std::fs::write(last_model(), &id);
            }
            None => {}
        }
        self.first();
        Ok(())
    }

    fn set_model(&mut self, id: &str) -> Result<(), String> {
        self.model = id.into();
        (self.ev)(Ev::Model(model_name(id)));
        self.call("session/set_config_option", json!({"sessionId": self.session, "configId": "model", "value": id})).map(drop)
    }

    /// Esc: fecha a lista de modelos, ou para tudo (e o que ele pedia é negado).
    fn escape(&mut self) -> Result<(), String> {
        if matches!(self.asks.front(), Some(Ask::Model)) {
            self.asks.pop_front();
            self.first();
            return Ok(());
        }
        self.queue.clear();
        while let Some(a) = self.asks.pop_front() {
            if let Ask::Permission { id, .. } = a {
                self.write(json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": {"outcome": "cancelled"}}}))?;
            }
        }
        self.show();
        if self.turn.is_some() {
            self.write(json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": self.session}}))?;
        }
        Ok(())
    }

    fn send(&mut self, text: String, files: Vec<PathBuf>) -> Result<(), String> {
        if text.trim() == "/model" {
            self.ask(Ask::Model);
            return Ok(());
        }
        if self.turn.is_some() {
            self.queue.push_back((text, files));
            return Ok(());
        }
        let mut prompt = vec![json!({"type": "text", "text": text})];
        prompt.extend(files.iter().filter_map(|f| picture(f)));
        self.tools.clear();
        (self.ev)(Ev::Busy);
        (self.ev)(Ev::Status("Thinking".into()));
        self.turn = Some(self.call("session/prompt", json!({"sessionId": self.session, "prompt": prompt}))?);
        Ok(())
    }

    fn command(&mut self, cmd: Cmd) -> Result<(), String> {
        match cmd {
            Cmd::Send(t) => self.send(t, vec![]),
            Cmd::SendWith(t, files) => self.send(t, files),
            Cmd::Pick(n) => self.pick(n),
            Cmd::Key(k) => match k.as_str() {
                "Escape" => self.escape(),
                "Enter" => self.pick(self.at),
                "Up" | "Down" if self.count() > 0 => {
                    let n = self.count();
                    self.at = if k == "Up" { (self.at + n - 1) % n } else { (self.at + 1) % n };
                    self.show();
                    Ok(())
                }
                _ => match k.parse::<usize>() {
                    Ok(n) if n > 0 && self.count() > 0 => self.pick(n - 1),
                    _ => Ok(()),
                },
            },
            // ele não tem voz
            _ => Ok(()),
        }
    }

    fn message(&mut self, m: Value) -> Result<(), String> {
        match m["method"].as_str() {
            Some("session/update") => self.update(&m["params"]["update"]),
            Some("session/request_permission") => {
                let p = &m["params"];
                let options = p["options"].as_array().cloned().unwrap_or_default();
                self.ask(Ask::Permission { id: m["id"].clone(), call: p["toolCall"].clone(), options });
            }
            // algo que este app não oferece
            Some(_) if !m["id"].is_null() => {
                self.write(json!({"jsonrpc": "2.0", "id": m["id"], "error": {"code": -32601, "message": "Method not found"}}))?
            }
            Some(_) => {}
            None if self.turn.is_some() && m["id"].as_u64() == self.turn => return self.finished(&m),
            None => {
                if let Some(e) = m["error"]["message"].as_str() {
                    (self.ev)(Ev::Error(short(e, 300)));
                }
                self.options(&m["result"]["configOptions"]);
            }
        }
        Ok(())
    }

    fn finished(&mut self, m: &Value) -> Result<(), String> {
        self.turn = None;
        // um pedido que ficou sem resposta não vale mais
        if self.asks.iter().any(|a| matches!(a, Ask::Permission { .. })) {
            self.asks.retain(|a| matches!(a, Ask::Model));
            self.first();
        }
        if let Some(e) = m["error"]["message"].as_str() {
            (self.ev)(Ev::Error(short(e, 300)));
        }
        match m["result"]["stopReason"].as_str() {
            Some("max_tokens") => (self.ev)(Ev::Info("The answer was cut off: this conversation is full.".into())),
            Some("refusal") => (self.ev)(Ev::Info("The model refused to answer.".into())),
            _ => {}
        }
        self.check_room();
        if let Some((text, files)) = self.queue.pop_front() {
            (self.ev)(Ev::Block);
            return self.send(text, files);
        }
        (self.ev)(Ev::Done);
        Ok(())
    }

    /// Um Ollama ligado por fora pode dar pouco espaço, e aí ele corta as instruções sem avisar ninguém.
    fn check_room(&mut self) {
        let Some(model) = self.model.strip_prefix("ollama/").filter(|_| !self.warned) else { return };
        let Some(n) = loaded(model) else { return };
        self.warned = true;
        if n < 16_000 {
            (self.ev)(Ev::Info(format!(
                "Ollama is running with room for only {n} tokens, too little for OpenCode. Close Ollama and let Melven start it, or set OLLAMA_CONTEXT_LENGTH={WINDOW}."
            )));
        }
    }

    fn update(&mut self, u: &Value) {
        let ev = self.ev;
        match u["sessionUpdate"].as_str().unwrap_or("") {
            // de um agente auxiliar, o texto é só dele: os passos bastam
            "agent_message_chunk" if u["_meta"]["opencode/child-session"].is_null() => {
                if let Some(t) = u["content"]["text"].as_str().filter(|t| !t.is_empty()) {
                    ev(Ev::Text(t.into()));
                }
            }
            "agent_thought_chunk" => ev(Ev::Status("Thinking".into())),
            "tool_call" | "tool_call_update" => self.tool(u),
            "usage_update" => {
                if let Some(size) = u["size"].as_u64().filter(|s| *s > 0) {
                    SIZE.store(size, Ordering::Relaxed);
                }
                ev(Ev::Context(u["used"].as_u64().unwrap_or(0)));
            }
            "config_option_update" => self.options(&u["configOptions"]),
            "available_commands_update" => {
                let text = |c: &Value, k: &str| c[k].as_str().map(|s| short(s, 100)).unwrap_or_default();
                let list = u["availableCommands"].as_array().into_iter().flatten().map(|c| (text(c, "name"), text(c, "description"))).collect();
                COMMANDS.lock().unwrap_or_else(|e| e.into_inner()).insert(self.cwd.clone(), list);
                ev(Ev::Ready);
            }
            "session_info_update" if u["_meta"]["opencode/retry"].is_object() => ev(Ev::Status("Trying again".into())),
            _ => {}
        }
    }

    fn tool(&mut self, u: &Value) {
        let Some(id) = u["toolCallId"].as_str() else { return };
        let t = self.tools.entry(id.into()).or_insert_with(|| Tool { name: String::new(), title: String::new(), input: Value::Null, shown: false });
        if let Some(n) = u["name"].as_str() {
            t.name = n.into();
        }
        if let Some(n) = u["title"].as_str() {
            t.title = n.into();
        }
        if u["rawInput"].is_object() {
            t.input = u["rawInput"].clone();
        }
        let status = u["status"].as_str().unwrap_or("");
        // enquanto está "pending", o que ele vai fazer ainda não chegou inteiro
        if !t.shown && status != "pending" && !status.is_empty() {
            t.shown = true;
            (self.ev)(Ev::Tool(step(&t.name, &t.title, &t.input)));
        }
        if status == "failed" {
            let why = u["content"].as_array().into_iter().flatten().find_map(|c| c["content"]["text"].as_str()).unwrap_or("It didn't work");
            (self.ev)(Ev::ToolErr(short(why, 200)));
        }
    }
}

/// Quantos tokens o Ollama reservou para o modelo que está na memória.
fn loaded(model: &str) -> Option<u64> {
    let v: Value = ureq::get(&format!("{}/api/ps", ollama_host())).timeout(Duration::from_secs(1)).call().ok()?.into_json().ok()?;
    v["models"].as_array()?.iter().find(|m| m["name"] == model)?["context_length"].as_u64()
}

/// Fecha o programa mesmo quando a conversa acaba por erro.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        // sem a entrada ele se encerra sozinho, e encerra o que abriu
        drop(self.0.stdin.take());
        for _ in 0..40 {
            if self.0.try_wait().is_ok_and(|s| s.is_some()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Pergunta antes de abrir um projeto que traz configuração própria. `false`: a pessoa não confia, ou saiu.
fn allowed(cwd: &str, rx: &mpsc::Receiver<In>, kept: &mut Vec<Cmd>, ev: &dyn Fn(Ev)) -> bool {
    let files = own_setup(Path::new(cwd));
    if files.is_empty() || trusted().iter().any(|t| t == cwd) {
        return true;
    }
    let list = files.iter().map(|f| plain(&f.to_string_lossy())).collect::<Vec<_>>().join("\n");
    let note = "It has its own OpenCode setup, which can run programs on this computer as soon as it opens. Continue only if you know where this project came from.";
    let options = ["Trust and open".to_string(), "Don't open".to_string()];
    let mut at = 1;
    let show = |at| ev(Ev::Menu(Some(screen("Do you trust this project?", &[note.into()], &list, &options, at))));
    show(at);
    let yes = loop {
        match rx.recv() {
            Ok(In::Cmd(Cmd::Pick(n))) => break n == 0,
            Ok(In::Cmd(Cmd::Key(k))) => match k.as_str() {
                "Enter" => break at == 0,
                "Escape" => break false,
                "Up" | "Down" => {
                    at = 1 - at;
                    show(at);
                }
                _ => {}
            },
            Ok(In::Cmd(c)) => kept.push(c),
            Ok(_) => {}
            Err(_) => break false,
        }
    };
    ev(Ev::Menu(None));
    if yes {
        trust(cwd);
    }
    yes
}

/// Conduz uma conversa até ela ser fechada.
pub fn run(cwd: &str, session: Option<String>, cmds: mpsc::Receiver<Cmd>, ev: &dyn Fn(Ev)) -> Result<(), String> {
    let program = program().ok_or("OpenCode isn't installed. Get it at opencode.ai/docs.")?;
    let (tx, rx) = mpsc::channel();
    let feed = tx.clone();
    std::thread::spawn(move || {
        while let Ok(c) = cmds.recv() {
            if feed.send(In::Cmd(c)).is_err() {
                return;
            }
        }
        let _ = feed.send(In::Quit);
    });
    let mut kept = vec![];
    if !allowed(cwd, &rx, &mut kept, ev) {
        return Err("This project wasn't opened because you chose not to trust it.".into());
    }
    // sem Ollama ainda pode haver um modelo que a pessoa conectou no próprio OpenCode
    let local = crate::ollama::ensure();
    let mut c = Command::new(program);
    for (k, _) in std::env::vars_os() {
        if crate::pty::foreign(&k.to_string_lossy()) || k.to_string_lossy().starts_with("OPENCODE") {
            c.env_remove(k);
        }
    }
    let mut child = c
        .arg("acp")
        .current_dir(cwd)
        .env("OPENCODE_CONFIG_CONTENT", config(&ollama_models()).to_string())
        // alguns guardam o que a pessoa escreve para treinar
        .env("OPENCODE_DISABLE_FREE_MODELS", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't open it: {e}"))?;
    let (Some(to), Some(out), Some(err)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
        return Err("Couldn't talk to it.".into());
    };
    let _running = Running(child);
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str(&l)
                && tx.send(In::Msg(v)).is_err()
            {
                return;
            }
        }
        let _ = tx.send(In::End);
    });
    // só o fim interessa, e a saída precisa ser lida para ele não travar
    let last = std::sync::Arc::new(Mutex::new(String::new()));
    let said = last.clone();
    std::thread::spawn(move || {
        for l in BufReader::new(err.take(8_000_000)).lines().map_while(Result::ok).filter(|l| !l.trim().is_empty()) {
            *said.lock().unwrap_or_else(|e| e.into_inner()) = l;
        }
    });
    let why = || match last.lock().unwrap_or_else(|e| e.into_inner()).trim() {
        "" => "It ended unexpectedly.".to_string(),
        l => short(l, 300),
    };
    let mut a = Agent {
        to,
        ev,
        cwd: cwd.into(),
        next: 0,
        session: String::new(),
        turn: None,
        queue: VecDeque::new(),
        asks: VecDeque::new(),
        at: 0,
        models: vec![],
        model: String::new(),
        tools: HashMap::new(),
        warned: false,
    };
    let hello = json!({"protocolVersion": 1, "clientCapabilities": {}, "clientInfo": {"name": "melven", "version": env!("CARGO_PKG_VERSION")}});
    let id = a.call("initialize", hello)?;
    let Some(m) = answer(&mut a, id, &rx, &mut kept)? else { return Ok(()) };
    let version = m["result"]["agentInfo"]["version"].as_str().unwrap_or("").to_string();
    // a 1 lê as permissões de outro jeito e ignoraria as regras do Melven
    if version.split('.').next().and_then(|n| n.parse::<u32>().ok()) != Some(2) {
        return Err(format!("Melven works with OpenCode 2, and the one here is {version}. Get it at opencode.ai/docs."));
    }
    let place = json!({"cwd": cwd, "mcpServers": []});
    let mut fresh = true;
    if let Some(old) = session {
        let mut p = place.clone();
        p["sessionId"] = old.clone().into();
        let id = a.call("session/resume", p)?;
        let Some(m) = answer(&mut a, id, &rx, &mut kept)? else { return Ok(()) };
        if m["error"].is_null() {
            a.session = old;
            a.options(&m["result"]["configOptions"]);
            fresh = false;
        }
    }
    if fresh {
        let id = a.call("session/new", place)?;
        let Some(m) = answer(&mut a, id, &rx, &mut kept)? else { return Ok(()) };
        if m["error"]["data"]["errorName"] == "CatalogNotReady" {
            return Err(local.err().unwrap_or_else(|| "There is no local model yet. Start a chat with Ollama and download one in its model menu.".into()));
        }
        if let Some(e) = m["error"]["message"].as_str() {
            return Err(short(e, 300));
        }
        a.session = m["result"]["sessionId"].as_str().ok_or("It didn't start a conversation.")?.into();
        ev(Ev::Session(a.session.clone()));
        a.options(&m["result"]["configOptions"]);
        // a conversa nova começa com o modelo escolhido na última
        if let Ok(id) = std::fs::read_to_string(last_model())
            && id != a.model
            && a.models.iter().any(|(m, _)| *m == id)
        {
            a.set_model(&id)?;
        }
    }
    for c in kept {
        a.command(c)?;
    }
    loop {
        match rx.recv() {
            Ok(In::Cmd(c)) => a.command(c)?,
            Ok(In::Msg(m)) => a.message(m)?,
            Ok(In::End) => return Err(why()),
            Ok(In::Quit) | Err(_) => return Ok(()),
        }
    }
}

/// Espera a resposta de um pedido da abertura; o que a pessoa mandar nesse meio-tempo fica guardado.
/// `None`: a conversa foi fechada.
fn answer(a: &mut Agent, id: u64, rx: &mpsc::Receiver<In>, kept: &mut Vec<Cmd>) -> Result<Option<Value>, String> {
    loop {
        match rx.recv_timeout(Duration::from_secs(60)) {
            Ok(In::Msg(m)) if m["method"].is_null() && m["id"].as_u64() == Some(id) => return Ok(Some(m)),
            Ok(In::Msg(m)) => a.message(m)?,
            // parar antes de começar: o que esperava não vai mais
            Ok(In::Cmd(Cmd::Key(k))) if k == "Escape" => {
                if kept.iter().any(|c| matches!(c, Cmd::Send(_) | Cmd::SendWith(..))) {
                    kept.clear();
                    (a.ev)(Ev::Done);
                }
            }
            Ok(In::Cmd(c)) => kept.push(c),
            Ok(In::End) => return Err("It ended before it was ready.".into()),
            Ok(In::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(None),
            Err(mpsc::RecvTimeoutError::Timeout) => return Err("It took too long to open.".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{config, diff, own_setup, permission, screen, step};
    use crate::ask::{Part, read};
    use serde_json::{Value, json};

    fn options() -> Vec<Value> {
        let o = |id: &str, kind: &str| json!({"optionId": id, "kind": kind, "name": id});
        vec![o("once", "allow_once"), o("always", "allow_always"), o("reject", "reject_once")]
    }

    #[test]
    fn asks_before_anything_that_changes_the_computer() {
        let c = config(&["qwen3.5:2b".into()]);
        for rules in [&c["permissions"], &c["agents"]["build"]["permissions"], &c["agents"]["general"]["permissions"]] {
            let last = |action: &str| {
                let hit = |r: &&Value| (r["action"] == action || r["action"] == "*") && r["resource"] == "*";
                rules.as_array().unwrap().iter().rfind(hit).unwrap()["effect"].clone()
            };
            for a in ["shell", "edit", "webfetch", "websearch", "external_directory", "server_tool"] {
                assert_eq!(last(a), "ask", "{a}");
            }
            assert_eq!(last("read"), "allow");
        }
        assert_eq!(c["providers"]["ollama"]["models"]["qwen3.5:2b"]["limit"]["context"], super::WINDOW);
    }

    #[test]
    fn a_command_is_shown_whole() {
        let cmd = "cargo test\nrm -rf target \u{202e}oculto";
        let menu = permission(&json!({"title": "cargo test", "kind": "execute", "rawInput": {"command": cmd}}), &options(), 0);
        let s = read(&menu).unwrap();
        assert_eq!(s.title, "OpenCode wants to run this command");
        assert_eq!(s.before, [Part::Code("cargo test\nrm -rf target \u{fffd}oculto".into())]);
        let labels: Vec<_> = s.choices.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["Allow once", "Always allow", "Don't allow"]);
        assert!(s.cancel && s.choices[1].detail.contains("this project"));
    }

    #[test]
    fn a_change_shows_only_what_changes() {
        assert_eq!(diff("a\nb\nc", "a\nx\nc"), "- b\n+ x\n");
        assert_eq!(diff("", "novo"), "+ novo\n");
        assert_eq!(diff("a\na", "a"), "- a\n");
        let call = json!({"title": "a.txt", "kind": "edit", "rawInput": {}, "content": [{"type": "diff", "oldText": null, "newText": "oi"}]});
        let s = read(&permission(&call, &options(), 0)).unwrap();
        assert_eq!(s.before, [Part::Text("a.txt".into()), Part::Code("+ oi".into())]);
    }

    #[test]
    fn the_model_of_now_is_marked() {
        let s = read(&screen("Select a model", &[], "", &["Ollama / qwen3.5:2b".into(), "Ollama / gemma4 ✔".into()], 1)).unwrap();
        assert_eq!(s.choices[0].label, "Ollama / qwen3.5:2b");
        assert!(s.choices[1].on && !s.choices[0].on);
    }

    #[test]
    fn steps_read_like_the_other_agents() {
        assert_eq!(step("shell", "ls", &json!({"command": "ls -la"})), "$ ls -la");
        assert_eq!(step("write", "write", &json!({"path": "a.txt"})), "Write a.txt");
        assert_eq!(step("read", "a.txt", &Value::Null), "Read a.txt");
    }

    #[test]
    fn a_project_with_its_own_setup_is_noticed() {
        let tmp = tempfile::tempdir().unwrap();
        let deep = tmp.path().join("a/b");
        std::fs::create_dir_all(&deep).unwrap();
        assert!(own_setup(&deep).is_empty());
        std::fs::create_dir(tmp.path().join(".opencode")).unwrap();
        std::fs::write(deep.join("opencode.json"), "{}").unwrap();
        assert_eq!(own_setup(&deep).len(), 2);
    }
}
