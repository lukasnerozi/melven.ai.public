//! O Ollama sem terminal: o Melven o liga quando alguém escolhe um modelo local e baixa modelos
//! ali mesmo, com o progresso à vista. O motor continua sendo o Ollama instalado no computador.
use crate::backend::ollama_host;
use crate::ds::{Ds, ds, icon, icon_button};
use crate::{MelvenApp, menu_item, toast};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// O que o Melven sugere baixar: nome, tamanho em bytes no registro do Ollama (28/12/2026) e para que serve.
const OFFERS: [(&str, u64, &str); 5] = [
    ("qwen3.5:2b", 2_680_000_000, "Small and quick"),
    ("qwen3.5:4b", 3_320_000_000, "Good balance for most computers"),
    ("qwen3.5:latest", 6_550_000_000, "Better answers, needs more memory"),
    ("gemma4:latest", 6_580_000_000, "From Google"),
    ("gpt-oss:20b", 13_790_000_000, "From OpenAI, for strong computers"),
];

/// O `ollama serve` que o Melven abriu; o que já estava ligado não é dele e fica como está.
static MINE: Mutex<Option<Child>> = Mutex::new(None);

fn mine() -> std::sync::MutexGuard<'static, Option<Child>> {
    MINE.lock().unwrap_or_else(|e| e.into_inner())
}

fn answers() -> bool {
    ureq::get(&format!("{}/api/version", ollama_host())).timeout(Duration::from_millis(800)).call().is_ok()
}

/// O endereço é deste computador? Um de outra máquina não dá para ligar daqui.
fn local(host: &str) -> bool {
    let name = host.split("://").last().unwrap_or(host);
    ["127.0.0.1", "localhost", "0.0.0.0", "[::1]"].iter().any(|h| name.starts_with(h))
}

/// O espaço de conversa de quem não diz quanto quer: o padrão dele, 4096, não cabe nem as instruções
/// do OpenCode. A escolha da pessoa, se houver, vale.
fn room() -> Option<(&'static str, String)> {
    let name = "OLLAMA_CONTEXT_LENGTH";
    std::env::var_os(name).is_none().then(|| (name, crate::opencode::WINDOW.to_string()))
}

/// Liga o Ollama se ele estiver desligado, e espera responder.
pub fn ensure() -> Result<(), String> {
    if answers() {
        return Ok(());
    }
    let host = ollama_host();
    if !local(&host) {
        return Err(format!("Ollama at {host} isn't answering."));
    }
    if !crate::settings::which("ollama") {
        return Err("Ollama isn't installed. Get it at ollama.com/download.".into());
    }
    let mut mine = mine();
    // outro pedido pode ter ligado enquanto este esperava a vez
    if answers() {
        return Ok(());
    }
    if mine.as_mut().is_none_or(|c| c.try_wait().is_ok_and(|s| s.is_some())) {
        let mut serve = Command::new("ollama");
        crate::cache::GIVE_BACK.iter().for_each(|k| {
            serve.env_remove(k);
        });
        let child = serve.arg("serve").envs(room()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        *mine = Some(child.map_err(|e| format!("Couldn't start Ollama: {e}"))?);
    }
    let start = Instant::now();
    while start.elapsed().as_secs() < 15 {
        if answers() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Err("Ollama is taking too long to start. Try again in a moment.".into())
}

/// Desliga o que o Melven ligou.
pub fn stop() {
    if let Some(mut child) = mine().take() {
        // o pedido educado: ele fecha também o modelo que estiver na memória
        let _ = Command::new("kill").arg(child.id().to_string()).status();
        let start = Instant::now();
        while child.try_wait().is_ok_and(|s| s.is_none()) {
            if start.elapsed().as_millis() > 1500 {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Um modelo sendo baixado.
pub struct Pull {
    name: String,
    /// de 0 a 1; `None` enquanto o tamanho não se sabe
    done: Option<f32>,
    stop: Arc<AtomicBool>,
}

enum News {
    Part(Option<f32>),
    End(Result<(), String>),
}

/// Soma os pedaços: cada um vem com o próprio tamanho, e o total cresce quando um novo aparece.
#[derive(Default)]
struct Sum(Vec<(String, u64, u64)>);

impl Sum {
    fn add(&mut self, line: &Value) -> Option<f32> {
        if let (Some(id), Some(total)) = (line["digest"].as_str(), line["total"].as_u64()) {
            let done = line["completed"].as_u64().unwrap_or(0);
            match self.0.iter_mut().find(|p| p.0 == id) {
                Some(p) => (p.1, p.2) = (done, total),
                None => self.0.push((id.into(), done, total)),
            }
        }
        let (done, total) = self.0.iter().fold((0, 0), |a, p| (a.0 + p.1, a.1 + p.2));
        (total > 0).then_some(done as f32 / total as f32)
    }
}

/// Baixa pelo próprio Ollama. Parado no meio, ele guarda o que já veio e continua dali na próxima vez.
fn pull(name: &str, stop: &AtomicBool, say: &dyn Fn(News)) -> Result<(), String> {
    ensure()?;
    let resp = ureq::post(&format!("{}/api/pull", ollama_host()))
        .send_json(json!({"model": name, "stream": true}))
        .map_err(|e| format!("Couldn't download {name}: {e}"))?;
    let mut sum = Sum::default();
    let mut told = Instant::now();
    for line in BufReader::new(resp.into_reader()).lines() {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let line = line.map_err(|e| format!("The download of {name} stopped: {e}"))?;
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        if let Some(e) = v["error"].as_str() {
            return Err(format!("Couldn't download {name}: {e}"));
        }
        if v["status"] == "success" {
            return Ok(());
        }
        let done = sum.add(&v);
        if told.elapsed().as_millis() > 200 {
            told = Instant::now();
            say(News::Part(done));
        }
    }
    Err(format!("The download of {name} stopped before the end. Try again to continue it."))
}

pub fn size(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

/// Os que faltam: quem já tem `qwen3.5:latest` não vê a oferta dele.
fn offers(have: &[(String, String)]) -> Vec<(&'static str, u64, &'static str)> {
    OFFERS.into_iter().filter(|(n, ..)| !have.iter().any(|(id, _)| id == n)).collect()
}

impl MelvenApp {
    /// Liga o Ollama por trás assim que alguém o escolhe; a primeira mensagem já o encontra pronto.
    pub(crate) fn wake_ollama(&mut self, cx: &mut Context<Self>) {
        let task = cx.background_spawn(async { ensure() });
        cx.spawn(async move |this, cx| {
            if let Err(e) = task.await {
                let _ = this.update(cx, |me, cx| {
                    me.toasts.error(e);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn download_model(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.pull.is_some() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.pull = Some(Pull { name: name.into(), done: None, stop: stop.clone() });
        cx.notify();
        let (tx, rx) = smol::channel::unbounded();
        let model = name.to_string();
        std::thread::spawn(move || {
            let say = |n| {
                let _ = tx.send_blocking(n);
            };
            let end = pull(&model, &stop, &say);
            say(News::End(end));
        });
        let name = name.to_string();
        cx.spawn(async move |this, cx| {
            while let Ok(news) = rx.recv().await {
                let alive = this.update(cx, |me, cx| {
                    match news {
                        News::Part(done) => {
                            if let Some(p) = me.pull.as_mut() {
                                p.done = done.or(p.done);
                            }
                        }
                        News::End(end) => {
                            let stopped = me.pull.take().is_some_and(|p| p.stop.load(Ordering::Relaxed));
                            match end {
                                Err(e) if !stopped => me.toasts.error(e),
                                Ok(()) if !stopped => {
                                    me.toast(toast::Kind::Info, format!("{name} is ready to use"), None, cx);
                                    me.reload_local_models(cx);
                                }
                                _ => {}
                            }
                        }
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// A parte do menu de modelos com o que dá para baixar.
    pub(crate) fn render_downloads(&self, have: &[(String, String)], d: &Ds, cx: &mut Context<Self>) -> Div {
        let mut list = div().v_flex().child(
            div().px(px(8.)).pt(px(10.)).pb(px(4.)).text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child("Download"),
        );
        if let Some(p) = &self.pull {
            let done = p.done.unwrap_or(0.);
            let note = p.done.map_or("Starting…".to_string(), |v| format!("{:.0}%", v * 100.));
            let cancel = icon_button("pull-stop", "close", true, d);
            let cancel = self.tip(cancel, "pull-stop", "Stop", crate::ds::Side::Top, cx).on_click(cx.listener(|this, _, _, cx| {
                if let Some(p) = &this.pull {
                    p.stop.store(true, Ordering::Relaxed);
                }
                cx.notify();
            }));
            list = list.child(
                div()
                    .v_flex()
                    .gap(px(6.))
                    .px(px(8.))
                    .py(px(6.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(14.))
                            .text_color(d.text_primary)
                            .child(div().flex_1().min_w_0().truncate().child(p.name.clone()))
                            .child(div().text_size(px(12.)).text_color(d.text_secondary).child(note))
                            .child(cancel),
                    )
                    .child(
                        div().h(px(4.)).rounded(px(2.)).bg(d.meter_track).overflow_hidden().child(
                            div().h_full().w(relative(done.clamp(0., 1.))).rounded(px(2.)).bg(d.action),
                        ),
                    ),
            );
        }
        let busy = self.pull.is_some();
        for (n, (name, bytes, what)) in offers(have).into_iter().enumerate() {
            if self.pull.as_ref().is_some_and(|p| p.name == name) {
                continue;
            }
            let row = menu_item(("offer", n), d)
                .h(px(44.))
                .child(
                    div()
                        .v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().line_height(px(18.)).child(name))
                        .child(div().truncate().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(what)),
                )
                .child(div().text_size(px(12.)).text_color(d.text_secondary).child(size(bytes)))
                .child(icon("plus", 14., d.icon_default));
            // um de cada vez
            list = list.child(if busy {
                row.opacity(0.5)
            } else {
                row.on_click(cx.listener(move |this, _, _, cx| this.download_model(name, cx)))
            });
        }
        list
    }

    pub(crate) fn local_menu_note(&self, cx: &App) -> Div {
        let d = ds(cx);
        div()
            .px(px(8.))
            .py(px(6.))
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(d.text_secondary)
            .when(self.pull.is_none(), |s| s.child("No model yet. Download one to start chatting."))
    }
}

#[cfg(test)]
mod tests {
    use super::{Sum, local, offers};
    use serde_json::json;

    #[test]
    fn progress_counts_every_part() {
        let mut s = Sum::default();
        assert_eq!(s.add(&json!({"status": "pulling manifest"})), None);
        assert_eq!(s.add(&json!({"digest": "a", "total": 100, "completed": 50})), Some(0.5));
        assert_eq!(s.add(&json!({"digest": "b", "total": 100})), Some(0.25));
        assert_eq!(s.add(&json!({"digest": "a", "total": 100, "completed": 100})), Some(0.5));
        assert_eq!(s.add(&json!({"status": "verifying"})), Some(0.5));
    }

    /// Com o Ollama de verdade, numa porta à parte:
    /// `OLLAMA_HOST=127.0.0.1:11999 cargo test starts_and_stops -- --ignored`.
    #[test]
    #[ignore]
    fn starts_and_stops_ollama() {
        assert!(crate::backend::ollama_host().ends_with(":11999"), "use uma porta à parte");
        assert!(!super::answers());
        super::ensure().unwrap();
        assert!(super::answers());
        let never = std::sync::atomic::AtomicBool::new(false);
        let e = super::pull("melven-nao-existe", &never, &|_| {}).unwrap_err();
        assert!(e.contains("melven-nao-existe"), "{e}");
        super::stop();
        assert!(!super::answers());
    }

    #[test]
    fn only_this_computer_is_started_from_here() {
        assert!(local("http://127.0.0.1:11434") && local("http://localhost:1") && !local("http://192.168.0.9:11434"));
    }

    #[test]
    fn what_is_here_is_not_offered() {
        assert!(offers(&[("qwen3.5:4b".into(), String::new())]).iter().all(|o| o.0 != "qwen3.5:4b"));
        assert_eq!(offers(&[]).len(), super::OFFERS.len());
    }
}
