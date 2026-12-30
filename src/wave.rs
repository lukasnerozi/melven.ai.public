//! As ondas da ligação no campo de mensagem: mexem com a voz de quem fala e mostram há quanto tempo a
//! ligação está aberta. O microfone é lido só para medir o volume, e só enquanto o do agente está aberto:
//! nada é gravado, guardado ou enviado.
use crate::MelvenApp;
use crate::ds::ds;
use crate::term::Call;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

const STEP: Duration = Duration::from_millis(33);
/// Altura de cada barra e em que ponto do balanço ela começa.
const BARS: [(f32, f32); 12] = [
    (6., 0.), (12., 0.42), (16., 0.18), (9., 0.64), (14., 0.3), (18., 0.82),
    (10., 0.12), (15., 0.56), (7., 0.92), (13., 0.24), (17., 0.7), (8., 0.38),
];
/// Quanto sobra de cada barra no silêncio.
const REST: f32 = 0.2;

/// O volume do microfone, lido pelo `pw-record` (do PipeWire).
struct Meter {
    child: Child,
    level: Arc<AtomicU32>,
}

impl Meter {
    fn open() -> Option<Self> {
        let mut child = Command::new("pw-record")
            .args(["-P", "{ node.name = \"melven-ondas\" }", "--latency", "20ms"])
            .args(["--rate", "16000", "--channels", "1", "--format", "s16", "--raw", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut from = child.stdout.take()?;
        let level = Arc::new(AtomicU32::new(0));
        let into = level.clone();
        std::thread::spawn(move || {
            // 20 ms de som por vez; dele só fica o volume
            let mut raw = [0u8; 640];
            while from.read_exact(&mut raw).is_ok() {
                into.store(loudness(&raw).to_bits(), Ordering::Relaxed);
            }
            into.store(0, Ordering::Relaxed);
        });
        Some(Self { child, level })
    }

    fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }
}

impl Drop for Meter {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// O volume de um trecho de som, de 0 (o ruído da sala) a 1 (voz alta).
fn loudness(raw: &[u8]) -> f32 {
    let n = (raw.len() / 2).max(1) as f32;
    let sum: f32 = raw.as_chunks().0.iter().map(|b| (i16::from_le_bytes(*b) as f32 / 32768.).powi(2)).sum();
    let db = 20. * (sum / n).sqrt().max(1e-6).log10();
    ((db + 50.) / 32.).clamp(0., 1.)
}

/// Quanto da altura cada barra tem agora.
fn scale(level: f32, phase: f32, t: f32) -> f32 {
    let swing = 0.625 + 0.375 * ((t / 0.9 + phase) * std::f32::consts::TAU).sin();
    REST + (1. - REST) * level * swing
}

pub fn clock(secs: u64) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// O que está acontecendo na ligação, em poucas palavras.
pub fn doing(call: Call, name: &str) -> String {
    if call.connecting {
        "Connecting".into()
    } else if call.waiting {
        "Waiting to speak".into()
    } else if call.speaking {
        format!("{name} is speaking")
    } else if call.thinking {
        "Thinking".into()
    } else if !call.mic {
        "Muted".into()
    } else {
        "Listening".into()
    }
}

pub struct Wave {
    meter: Option<Meter>,
    /// sem o `pw-record`, não fica tentando
    deaf: bool,
    level: f32,
    since: Option<Instant>,
    secs: u64,
    born: Instant,
    running: bool,
}

impl Wave {
    pub fn new() -> Self {
        Self { meter: None, deaf: false, level: 0., since: None, secs: 0, born: Instant::now(), running: false }
    }

    /// O volume da sua voz agora; `None` quando o microfone não está sendo medido.
    pub fn volume(&self) -> Option<f32> {
        self.meter.as_ref().map(|_| self.level)
    }

    /// Um passo: `call` é a ligação do chat à vista, com a hora em que ela começou.
    fn step(&mut self, call: Option<(Call, Instant)>, cx: &mut Context<Self>) {
        let (call, since) = call.map_or((Call::default(), None), |(c, s)| (c, Some(s)));
        if !call.mic {
            self.meter = None;
        } else if self.meter.is_none() && !self.deaf {
            self.meter = Meter::open();
            self.deaf = self.meter.is_none();
        }
        // a voz do agente não passa por aqui: enquanto ele fala, as barras só balançam
        let to = if call.speaking { 0.8 } else { self.meter.as_ref().map_or(0., Meter::level) };
        let was = self.level;
        self.level += (to - self.level) * if to > self.level { 0.6 } else { 0.25 };
        if self.level < 0.02 {
            self.level = 0.;
        }
        let secs = since.map_or(0, |s| s.elapsed().as_secs());
        // no silêncio nada se mexe, e nada é redesenhado
        if self.level > 0. || was > 0. || secs != self.secs || since != self.since {
            cx.notify();
        }
        (self.since, self.secs) = (since, secs);
    }
}

impl Render for Wave {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let d = ds(cx);
        let t = self.born.elapsed().as_secs_f32();
        let level = self.level;
        div()
            .flex()
            // sem espaço, somem barras; o tempo e os botões ficam
            .min_w_0()
            .items_center()
            .gap(px(8.))
            .mr(px(6.))
            .child(div().flex().min_w_0().overflow_hidden().items_center().gap(px(2.)).h(px(20.)).children(
                BARS.map(|(tall, phase)| div().flex_none().w(px(2.)).h(px(tall * scale(level, phase, t))).rounded(px(1.)).bg(d.text_primary)),
            ))
            .child(div().flex_none().min_w(px(26.)).text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(clock(self.secs)))
    }
}

/// Um pedaço das ondas, para onde elas não cabem inteiras.
#[derive(Clone, Copy, PartialEq)]
pub enum Part {
    /// verdes, para o aviso
    Wide,
    Clock,
    /// poucas e baixas
    Few,
}

pub struct Slice(Entity<Wave>, Part);

impl Slice {
    pub fn new(wave: Entity<Wave>, part: Part, cx: &mut Context<Self>) -> Self {
        cx.observe(&wave, |_, _, cx| cx.notify()).detach();
        Self(wave, part)
    }
}

impl Render for Slice {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let d = ds(cx);
        let w = self.0.read(cx);
        if self.1 == Part::Clock {
            return div().flex_none().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(clock(w.secs));
        }
        let (n, k, high, thick, color) = if self.1 == Part::Few { (5, 0.6, 10., 2., d.text_primary) } else { (9, 1.4, 28., 3., d.success) };
        // a do aviso é um desenho: não murcha no silêncio
        let level = if self.1 == Part::Wide { w.level.max(0.8) } else { w.level };
        let t = w.born.elapsed().as_secs_f32();
        div().flex().flex_none().items_center().gap(px(thick)).h(px(high)).children(
            BARS[..n].iter().map(|(tall, phase)| div().flex_none().w(px(thick)).h(px(tall * k * scale(level, *phase, t))).rounded(px(thick / 2.)).bg(color)),
        )
    }
}

impl MelvenApp {
    /// Enquanto houver ligação, as ondas seguem a do chat aberto, e as do cartão a que não está à vista (`calling`).
    pub fn mind_wave(&mut self, cx: &mut Context<Self>) {
        let wave = self.wave.clone();
        if wave.update(cx, |w, _| std::mem::replace(&mut w.running, true)) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let more = this.update(cx, |me, cx| {
                    let id = me.current.as_ref().filter(|id| me.voices.contains(*id));
                    let call = id.map(|id| {
                        let since = me.call_since.get(id).copied().unwrap_or_else(Instant::now);
                        (me.calls.get(id).copied().unwrap_or_default(), since)
                    });
                    let away = me.carded_call();
                    // cada microfone é medido por um só: fora da vista, é o cartão
                    let call = call.filter(|_| me.in_sight());
                    let more = !me.voices.is_empty();
                    me.wave.update(cx, |w, cx| {
                        w.step(call, cx);
                        w.running = more;
                    });
                    me.calling.wave.clone().update(cx, |w, cx| w.step(away, cx));
                    more.then_some(if call.is_some() || away.is_some() { STEP } else { Duration::from_millis(200) })
                });
                let Ok(Some(delay)) = more else { break };
                smol::Timer::after(delay).await;
            }
        })
        .detach();
    }

    /// Fecha ou abre o microfone da ligação à vista, sem desligar.
    pub fn mute(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else { return };
        let open = !self.calls.get(&id).is_some_and(|c| c.mic);
        self.set_mic(&id, open, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{BARS, Call, REST, clock, doing, loudness, scale};

    fn tone(peak: f32) -> Vec<u8> {
        (0..320).flat_map(|i| (((i as f32 * 0.2).sin() * peak * 32767.) as i16).to_le_bytes()).collect()
    }

    #[test]
    fn bars_follow_the_voice_and_rest_in_silence() {
        assert_eq!(loudness(&[0; 640]), 0.);
        assert_eq!(loudness(&tone(0.002)), 0.);
        assert!(loudness(&tone(0.05)) > 0.3 && loudness(&tone(0.05)) < loudness(&tone(0.3)));
        assert!(BARS.iter().all(|(_, p)| scale(0., *p, 3.) == REST));
        assert!((0..200).all(|i| (REST..=1.).contains(&scale(1., 0.3, i as f32 * 0.05))));
    }

    #[test]
    fn closing_meter_reaps_its_process_without_opening_audio() {
        let child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        drop(super::Meter { child, level: Default::default() });
        assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
    }

    #[test]
    fn says_what_the_call_is_doing() {
        let c = Call { mic: true, ..Default::default() };
        assert_eq!(doing(c, "Codex"), "Listening");
        assert_eq!(doing(Call { mic: false, ..c }, "Codex"), "Muted");
        // de microfone fechado, ele ainda pode estar falando
        assert_eq!(doing(Call { mic: false, speaking: true, ..c }, "Codex"), "Codex is speaking");
        assert_eq!(doing(Call { connecting: true, ..Default::default() }, "Codex"), "Connecting");
        assert_eq!((clock(9), clock(725)), ("0:09".into(), "12:05".into()));
    }
}
