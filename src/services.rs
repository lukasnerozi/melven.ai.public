//! O que o agente deixou rodando (`npm run dev`, `cargo run`…): a faixa atrás do campo de mensagem.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::component::{ActiveTheme, StyledExt};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::ds::{self, Ds, ds};
use crate::{MelvenApp, steps};

/// Quanto a faixa entra por trás do campo de mensagem.
const BEHIND: f32 = 16.;
const TABS: f32 = 36.;
const OUTPUT: f32 = 200.;
/// Linhas da saída que ficam guardadas.
const LINES: usize = 200;
/// Quanto tempo o resultado fica à vista depois que termina.
const STAY: Duration = Duration::from_secs(6);

/// O que o registro da conversa conta sobre comandos em segundo plano.
#[derive(Debug, Clone, PartialEq)]
pub enum Task {
    /// um comando foi pedido (id do pedido, comando); só vira serviço se for para o segundo plano
    Asked(String, String),
    /// ficou rodando: id do pedido, id da tarefa e o arquivo com a saída
    On(String, String, PathBuf),
    Off(String, End),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum End {
    Done,
    Failed,
    Stopped,
}

struct Service {
    task: String,
    name: String,
    command: String,
    wake: smol::channel::Sender<()>,
    output: SharedString,
    /// endereço local que apareceu na saída
    url: Option<String>,
    started: Instant,
    ended: Option<(End, Instant)>,
}

/// Um leitor por serviço. O cursor e o texto bruto ficam fora da interface.
#[derive(Default)]
struct Log {
    read: u64,
    output: String,
    url: Option<String>,
}

const LOG_BYTES: u64 = 128 * 1024;

impl Log {
    fn poll(&mut self, path: &std::path::Path) -> std::io::Result<bool> {
        let mut file = std::fs::File::open(path)?;
        let size = file.metadata()?.len();
        if size == self.read {
            return Ok(false);
        }
        let reset = size < self.read || size - self.read > LOG_BYTES;
        let start = if reset { size.saturating_sub(LOG_BYTES) } else { self.read };
        file.seek(SeekFrom::Start(start))?;
        let mut buf = Vec::with_capacity((size - start) as usize);
        file.take(size - start).read_to_end(&mut buf)?;
        if reset {
            self.output.clear();
            if size < self.read {
                self.url = None;
            }
        }
        self.read = start + buf.len() as u64;
        self.output.push_str(&crate::term::no_colors(&String::from_utf8_lossy(&buf)));
        self.output = last_lines(&self.output);
        if self.url.is_none() {
            self.url = address(&self.output);
        }
        Ok(true)
    }
}

impl Service {
    fn leaving(&self) -> bool {
        self.ended.is_some_and(|(_, at)| at.elapsed() > STAY)
    }
}

#[derive(Default)]
pub struct Services {
    chats: HashMap<String, Vec<Service>>,
    /// comandos pedidos há pouco: (id do pedido, comando)
    asked: Vec<(String, String)>,
    /// serviço com a saída aberta em cada chat
    open: HashMap<String, String>,
    /// o último aberto, para a transição de fechar
    last: HashMap<String, String>,
    scroll: ScrollHandle,
    /// a saída acompanha o fim, até a pessoa subir para reler; e onde a rolagem estava
    follow: std::cell::Cell<(bool, f32)>,
    ticking: bool,
}

impl Services {
    /// Algo ainda rodando neste chat?
    pub fn running(&self, chat: &str) -> bool {
        self.chats.get(chat).is_some_and(|l| l.iter().any(|s| s.ended.is_none()))
    }

    /// O agente fechou: o que ele tinha deixado rodando parou junto.
    pub fn closed(&mut self, chat: &str) {
        for s in self.chats.get_mut(chat).into_iter().flatten() {
            s.wake.close();
            s.ended.get_or_insert((End::Stopped, Instant::now()));
        }
    }

    fn apply(&mut self, chat: &str, task: Task) -> Option<(PathBuf, smol::channel::Receiver<()>, String)> {
        match task {
            Task::Asked(id, command) => {
                self.asked.push((id, command));
                if self.asked.len() > 32 {
                    self.asked.remove(0);
                }
            }
            Task::On(asked, task, path) => {
                let list = self.chats.entry(chat.into()).or_default();
                if list.iter().any(|s| s.task == task) {
                    return None;
                }
                let command = match self.asked.iter().position(|(id, _)| *id == asked) {
                    Some(i) => self.asked.remove(i).1,
                    None => String::new(),
                };
                let (wake, rx) = smol::channel::bounded(1);
                let started = Instant::now();
                list.push(Service {
                    task: task.clone(),
                    name: name(&command),
                    command: command.split_whitespace().collect::<Vec<_>>().join(" "),
                    wake,
                    output: SharedString::default(),
                    url: None,
                    started,
                    ended: None,
                });
                return Some((path, rx, task));
            }
            Task::Off(task, end) => {
                if let Some(s) = self.chats.get_mut(chat).and_then(|l| l.iter_mut().find(|s| s.task == task)) {
                    s.wake.close();
                    s.ended.get_or_insert((end, Instant::now()));
                }
            }
        }
        None
    }

    /// Mantém a saída aberta no fim, a não ser que a pessoa tenha subido.
    fn keep_at_end(&self) {
        let (at, end) = (-f32::from(self.scroll.offset().y), f32::from(self.scroll.max_offset().y));
        let (follow, before) = self.follow.get();
        let follow = if follow { at + 4. >= before } else { at + 4. >= end };
        if follow {
            self.scroll.scroll_to_bottom();
        }
        self.follow.set((follow, at));
    }

    /// Lê as saídas e tira o que já terminou; diz se ainda há algo para acompanhar.
    fn tick(&mut self) -> bool {
        for (chat, list) in &mut self.chats {
            let open = self.open.get(chat);
            for s in list.iter_mut().filter(|s| s.ended.is_none()) {
                let _ = s.wake.try_send(());
            }
            // com a saída aberta, o resultado espera a pessoa terminar de ler
            for s in list.iter_mut().filter(|s| open == Some(&s.task)) {
                if let Some((_, at)) = &mut s.ended {
                    *at = Instant::now();
                }
            }
            // o segundo a mais é o tempo de a tabzinha sumir na tela
            list.retain(|s| s.ended.is_none_or(|(_, at)| at.elapsed() < STAY + Duration::from_secs(1)));
        }
        self.chats.retain(|_, l| !l.is_empty());
        !self.chats.is_empty()
    }
}

/// O nome curto de um comando: "cd app && PORT=3000 npm run dev > log 2>&1" vira "npm run dev".
fn name(command: &str) -> String {
    let quiet = ["cd", "export", "source", ".", "sleep", "mkdir", "set", "echo", "rm"];
    let clean = |part: &str| {
        let mut words: Vec<&str> = part.split_whitespace().collect();
        while words.first().is_some_and(|w| {
            ["nohup", "setsid", "exec", "env", "time"].contains(w)
                || w.split_once('=').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        }) {
            words.remove(0);
        }
        let end = words.iter().position(|w| w.contains('>') || w.starts_with('|') || *w == "&" || *w == "<").unwrap_or(words.len());
        words[..end].join(" ")
    };
    let parts: Vec<String> = command.split(['\n', ';']).flat_map(|l| l.split("&&")).map(clean).filter(|p| !p.is_empty()).collect();
    let main = parts.iter().find(|p| !quiet.contains(&p.split(' ').next().unwrap_or("")) && !p.starts_with('#'));
    match main.or(parts.first()) {
        Some(p) => crate::backend::short(p, 32),
        None => "Command".into(),
    }
}

/// As últimas linhas, com o que `\r` reescreveu já resolvido (barras de progresso).
fn last_lines(s: &str) -> String {
    // Uma linha sem quebra também precisa de limite. Não corta um caractere UTF-8.
    let start = s.ceil_char_boundary(s.len().saturating_sub(LOG_BYTES as usize));
    let mut lines: Vec<_> = s[start..].rsplit('\n').take(LINES)
        .map(|l| l.trim_end_matches('\r').rsplit('\r').next().unwrap_or_default()).collect();
    lines.reverse();
    lines.join("\n")
}

/// O primeiro endereço deste computador na saída, pronto para o navegador.
fn address(s: &str) -> Option<String> {
    ["localhost:", "127.0.0.1:", "0.0.0.0:"]
        .iter()
        .flat_map(|host| s.match_indices(host))
        .filter_map(|(i, host)| {
            let rest = &s[i + host.len()..];
            let port: String = rest.chars().take_while(char::is_ascii_digit).collect();
            port.parse::<u16>().ok().filter(|p| *p > 0)?;
            let path: String = rest[port.len()..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || "/-_.~?=&%#".contains(*c))
                .collect();
            let path = if path.starts_with('/') { path.trim_end_matches('.') } else { "" };
            let scheme = if s[..i].ends_with("https://") { "https" } else { "http" };
            Some((i, format!("{scheme}://localhost:{port}{path}")))
        })
        .min_by_key(|(i, _)| *i)
        .map(|(_, url)| url)
}

fn age(secs: u64) -> String {
    if secs < 3600 { steps::time(secs) } else { format!("{}h {}m", secs / 3600, secs / 60 % 60) }
}

pub fn green(d: &Ds) -> Hsla {
    if d.dark { rgb(0x4ade80) } else { rgb(0x16a34a) }.into()
}

/// A bolinha de "rodando".
pub fn dot(color: Hsla) -> Div {
    div().flex_none().size(px(6.)).rounded_full().bg(color)
}

impl MelvenApp {
    pub(crate) fn on_task(&mut self, chat: &str, task: Task, cx: &mut Context<Self>) {
        let started = matches!(task, Task::On(..));
        // registra a faixa fechada, para a primeira também subir
        if started {
            self.fx.slide(&format!("svc-{chat}"), false);
            if let Task::On(_, id, _) = &task {
                self.fx.smooth(&format!("svctab-{id}"), false, 260);
            }
        }
        if let Some((mut path, rx, id)) = self.services.apply(chat, task) {
            let chat = chat.to_owned();
            cx.spawn(async move |this, cx| {
                let mut log = Log::default();
                loop {
                    // Fechar o canal pede uma última leitura, inclusive se outra estiver em curso.
                    let last = rx.is_closed();
                    let (next, update) = smol::unblock(move || {
                        let update = log.poll(&path).unwrap_or(false).then(|| {
                            (SharedString::from(log.output.trim_end().to_owned()), log.url.clone())
                        });
                        ((log, path), update)
                    }).await;
                    (log, path) = next;
                    if let Some((text, url)) = update {
                        let applied = this.update(cx, |me, cx| {
                            let list = me.services.chats.get_mut(&chat)?;
                            let service = list.iter_mut().find(|s| s.task == id)?;
                            service.output = text;
                            service.url = url;
                            cx.notify();
                            Some(())
                        });
                        if !matches!(applied, Ok(Some(()))) {
                            break;
                        }
                    }
                    if last {
                        break;
                    }
                    let _ = rx.recv().await;
                }
            }).detach();
        }
        cx.notify();
        if !started || std::mem::replace(&mut self.services.ticking, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let more = this.update(cx, |me, cx| {
                    cx.notify();
                    me.services.ticking = me.services.tick();
                    me.services.ticking
                });
                if !more.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    /// A faixa com os serviços do chat; sai de trás do campo de mensagem.
    pub(crate) fn render_services(&self, chat: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = self.services.chats.get(chat)?;
        let d = ds(cx);
        let up = self.fx.slide(&format!("svc-{chat}"), list.iter().any(|s| !s.leaving()))?;
        let open = self.services.open.get(chat).filter(|t| list.iter().any(|s| s.task == **t));
        let grown = self.fx.slide(&format!("svcout-{chat}"), open.is_some()).unwrap_or(0.);
        let shown = open.or(self.services.last.get(chat)).and_then(|t| list.iter().find(|s| s.task == *t));
        let output = shown.filter(|_| grown > 0.).map(|s| self.render_output(s, cx));

        let mut tabs = div()
            .id("services")
            .h_flex()
            .flex_none()
            .items_center()
            .h(px(TABS))
            .px(px(8.))
            .gap(px(4.))
            .overflow_x_scroll();
        for (i, s) in list.iter().enumerate() {
            let Some(t) = self.fx.smooth(&format!("svctab-{}", s.task), !s.leaving(), 260) else { continue };
            tabs = tabs.child(self.render_service(i, chat, s, open == Some(&s.task), t, &d, cx));
        }
        let bg = if d.dark { rgb(0x1a1a1a) } else { rgb(0xf7f7f7) };
        Some(
            div()
                .mx(px(14.))
                .mb(px(-BEHIND))
                .h(px((TABS + BEHIND + OUTPUT * grown) * up))
                // o contorno fica por fora do recorte
                .rounded_t(px(14.))
                .shadow(d.shadow_line())
                .bg(bg)
                .child(
                    div()
                        .v_flex()
                        .size_full()
                        .overflow_hidden()
                        .child(div().flex_none().h(px(OUTPUT * grown)).overflow_hidden().opacity(grown).children(output))
                        .child(tabs),
                )
                .into_any_element(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_service(&self, i: usize, chat: &str, s: &Service, open: bool, t: f32, d: &Ds, cx: &mut Context<Self>) -> AnyElement {
        let (color, note) = match s.ended {
            None => (green(d), age(s.started.elapsed().as_secs())),
            Some((End::Done, _)) => (d.icon_default, "Done".into()),
            Some((End::Failed, _)) => (d.danger_text, "Failed".into()),
            Some((End::Stopped, _)) => (d.icon_default, "Stopped".into()),
        };
        let on = if d.dark { rgb(0x2a2a2a) } else { rgb(0xebebeb) };
        let (chat, task) = (chat.to_string(), s.task.clone());
        div()
            .id(("service", i))
            .h_flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(24.))
            .px(px(8.))
            .rounded(px(8.))
            .opacity(t)
            .text_size(px(12.))
            .line_height(px(16.))
            .whitespace_nowrap()
            .cursor_pointer()
            .when(open, |s| s.bg(on))
            .when(!open, |s| s.hover(move |s| s.bg(on)))
            .child(dot(color))
            .child(div().text_color(d.text_primary).child(s.name.clone()))
            .child(div().text_color(if s.ended.is_some_and(|(e, _)| e == End::Failed) { d.danger_text } else { d.text_secondary }).child(note))
            .on_click(cx.listener(move |this, _, _, cx| {
                let all = &mut this.services;
                if all.open.get(&chat) == Some(&task) {
                    all.open.remove(&chat);
                } else {
                    all.open.insert(chat.clone(), task.clone());
                    all.last.insert(chat.clone(), task.clone());
                    all.follow.set((true, 0.));
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// As últimas linhas do que o serviço escreveu.
    fn render_output(&self, s: &Service, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        let mono = cx.theme().mono_font_family.clone();
        let text = &s.output;
        self.services.keep_at_end();
        let here = s.url.clone().filter(|_| s.ended.is_none()).map(|url| {
            ds::button("service-here", "Preview", None, ds::Variant::Quiet, &d)
                .text_size(px(12.))
                .on_click(cx.listener(move |this, _, window, cx| this.open_site(Some(url.clone()), window, cx)))
        });
        let link = s.url.clone().filter(|_| s.ended.is_none()).map(|url| {
            let label = url.split_once("://").map_or(url.as_str(), |(_, r)| r).trim_end_matches('/').to_string();
            ds::button("service-url", format!("Open {}", crate::backend::short(&label, 36)), None, ds::Variant::Quiet, &d)
                .text_size(px(12.))
                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
        });
        div()
            .v_flex()
            .h(px(OUTPUT))
            .child(
                div()
                    .h_flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .h(px(36.))
                    .pl(px(16.))
                    .pr(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(mono.clone())
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(d.text_secondary)
                            .child(s.command.clone()),
                    )
                    .children(here)
                    .children(link),
            )
            .child(
                div()
                    .id("service-output")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.services.scroll)
                    .px(px(16.))
                    .font_family(mono)
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(if text.is_empty() { d.text_secondary } else { d.text_primary })
                    .child(if text.is_empty() { SharedString::from("No output yet") } else { text.clone() }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // `use super::*` traria o `test` do GPUI, que não serve aqui
    use super::{End, Services, Task, address, age, last_lines, name};

    #[test]
    fn a_command_gets_a_short_name() {
        assert_eq!(name("npm run dev"), "npm run dev");
        assert_eq!(name("cd /a/b && PORT=3000 npm run dev > /tmp/x.log 2>&1"), "npm run dev");
        assert_eq!(name("export A=1; nohup cargo run --release &"), "cargo run --release");
        assert_eq!(name("# sobe o servidor\npython3 -m http.server 8000 | tee log"), "python3 -m http.server 8000");
        assert_eq!(name(""), "Command");
        assert!(name(&"ação ".repeat(40)).chars().count() <= 32);
    }

    #[test]
    fn finds_the_local_address() {
        assert_eq!(address("  ➜  Local:   http://localhost:5173/\n").as_deref(), Some("http://localhost:5173/"));
        assert_eq!(address("Serving on 0.0.0.0:8000 (http://0.0.0.0:8000/)").as_deref(), Some("http://localhost:8000"));
        assert_eq!(address("ready at https://127.0.0.1:8443/app.").as_deref(), Some("https://localhost:8443/app"));
        assert_eq!(address("localhost: não é porta, https://example.com:80"), None);
        assert_eq!(address("localhost:99999"), None);
    }

    #[test]
    fn output_keeps_only_the_end() {
        assert_eq!(last_lines("10%\r50%\r100%\r\nok"), "100%\nok");
        assert_eq!(last_lines(&"a\n".repeat(900)).lines().count(), 199);
    }

    #[test]
    fn a_service_starts_and_ends() {
        let mut s = Services::default();
        s.apply("c", Task::Asked("t1".into(), "npm run dev".into()));
        assert!(!s.running("c"));
        s.apply("c", Task::On("t1".into(), "b1".into(), "/nada".into()));
        s.apply("c", Task::On("t1".into(), "b1".into(), "/nada".into()));
        assert_eq!((s.chats["c"].len(), s.chats["c"][0].name.as_str()), (1, "npm run dev"));
        assert!(s.running("c") && !s.running("outro"));
        // o aviso do fim vem duas vezes no registro: vale o primeiro
        s.apply("c", Task::Off("b1".into(), End::Failed));
        s.apply("c", Task::Off("b1".into(), End::Done));
        s.closed("c");
        assert!(!s.running("c"));
        assert_eq!(s.chats["c"][0].ended.unwrap().0, End::Failed);
        assert!(s.tick(), "o resultado ainda fica um tempo à vista");
    }

    #[test]
    fn log_reads_deltas_and_handles_truncation() {
        use std::io::Write;
        let mut f = tempfile::NamedTempFile::new().unwrap();
        let mut log = super::Log::default();
        writeln!(f, "localhost:3000").unwrap();
        assert!(log.poll(f.path()).unwrap());
        assert!(!log.poll(f.path()).unwrap());
        write!(f, "ok").unwrap();
        assert!(log.poll(f.path()).unwrap());
        assert_eq!(log.output, "localhost:3000\nok");
        assert!(log.url.is_some());
        std::fs::write(f.path(), "").unwrap();
        assert!(log.poll(f.path()).unwrap());
        assert!(log.output.is_empty() && log.url.is_none());
        assert!(last_lines(&"界".repeat(50000)).len() <= super::LOG_BYTES as usize);
    }

    #[test]
    fn ages() {
        assert_eq!(age(59), "59s");
        assert_eq!(age(7500), "2h 5m");
    }
}
