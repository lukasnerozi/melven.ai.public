//! A voz de quem espera a vez. Enquanto outro fala, o som do agente é desviado do alto-falante para
//! cá, fica na memória, e toca inteiro quando chega a vez dele. Pausar não serve: a voz do Claude
//! anda em tempo real e o que tocaria na pausa se perde. Só entra aqui o som que o próprio agente
//! toca (nunca o microfone), e nada vai para o disco. Usa as ferramentas do PipeWire; sem elas,
//! `Relay::new` falha e os agentes falam como sempre.
use serde_json::Value;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const RATE: usize = 24_000;
/// 20 ms de som
const STEP: usize = RATE / 50;
/// Pausa mais longa que se guarda entre duas frases.
const PAUSE: usize = RATE * 2 / 5;
/// Quanto vai para o tocador antes da hora: é o que se perde de vista ao parar no meio.
const LEAD: f32 = 0.12;

#[derive(Default)]
struct Tape {
    sound: VecDeque<i16>,
    /// silêncio seguido no fim da fita
    quiet: usize,
    heard: Option<Instant>,
    play: bool,
    audible: bool,
    over: bool,
}

impl Tape {
    fn push(&mut self, chunk: &[i16]) {
        if chunk.iter().any(|s| s.unsigned_abs() > 200) {
            self.quiet = 0;
            self.heard = Some(Instant::now());
        } else {
            self.quiet += chunk.len();
            if self.sound.is_empty() || self.quiet > PAUSE {
                return;
            }
        }
        self.sound.extend(chunk);
    }
}

pub struct Relay {
    tape: Arc<Mutex<Tape>>,
    recorder: Child,
    name: String,
    /// sons desviados, com as ligações que tinham
    taken: Vec<(u64, Vec<(u64, u64)>)>,
}

impl Relay {
    pub fn new() -> Option<Self> {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let name = format!("melven-espera-{}-{}", std::process::id(), COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        // "--target 0": não se liga sozinho a nada, nem ao microfone
        let mut recorder = Command::new("pw-record")
            .args(["--target", "0", "-P", &format!("{{ node.name = \"{name}\" }}"), "--latency", "40ms"])
            .args(["--rate", &RATE.to_string(), "--channels", "1", "--format", "s16", "--raw", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut from = recorder.stdout.take()?;
        let tape = Arc::new(Mutex::new(Tape::default()));
        let into = tape.clone();
        std::thread::spawn(move || {
            let mut raw = [0u8; STEP * 2];
            while from.read_exact(&mut raw).is_ok() {
                let chunk: Vec<i16> = raw.as_chunks().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
                into.lock().unwrap().push(&chunk);
            }
        });
        let out = tape.clone();
        std::thread::spawn(move || play(&out));
        Some(Self { tape, recorder, name, taken: vec![] })
    }

    /// Desvia os sons para cá. Primeiro liga aqui e só depois tira do alto-falante: nada se perde.
    pub fn take(&mut self, streams: &[u64], all: &[Value]) {
        for &s in streams {
            if self.taken.iter().any(|(t, _)| *t == s) {
                continue;
            }
            let Some(out) = ports(all, s, "out").first().copied() else { continue };
            let Some(into) = node(all, &self.name).and_then(|n| ports(all, n, "in").first().copied()) else { return };
            if link(&[&out.to_string(), &into.to_string()]) {
                let had = links(all, s);
                had.iter().for_each(|(a, b)| {
                    link(&["-d", &a.to_string(), &b.to_string()]);
                });
                self.taken.push((s, had));
            }
        }
    }

    /// De quanto em quanto tempo procurar os sons do agente, em ms: logo no começo, depois com calma.
    pub fn every(&self) -> u128 {
        if self.taken.is_empty() { 50 } else { 400 }
    }

    /// Chegou a vez dele (ou outro voltou a falar, e ele para de novo onde estava).
    pub fn play(&self, on: bool) {
        self.tape.lock().unwrap().play = on;
    }

    /// Tem algo guardado que ainda não saiu.
    pub fn waiting(&self) -> bool {
        let t = self.tape.lock().unwrap();
        !t.play && !t.sound.is_empty()
    }

    pub fn speaking(&self) -> bool {
        let t = self.tape.lock().unwrap();
        t.play && (t.audible || !t.sound.is_empty())
    }

    /// Tocou tudo e o agente se calou: o som pode voltar direto para o alto-falante.
    pub fn done(&self) -> bool {
        let t = self.tape.lock().unwrap();
        t.play && !t.audible && t.sound.is_empty() && t.heard.is_none_or(|h| h.elapsed().as_millis() > 600)
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        for (_, had) in &self.taken {
            for (a, b) in had {
                link(&[&a.to_string(), &b.to_string()]);
            }
        }
        self.tape.lock().unwrap().over = true;
        let _ = self.recorder.kill();
        let _ = self.recorder.wait();
    }
}

/// Toca a fita no ritmo do relógio, para poder parar no meio de uma frase.
fn play(tape: &Mutex<Tape>) {
    let mut player: Option<(Child, Instant, usize)> = None;
    let mut last: VecDeque<i16> = VecDeque::new();
    loop {
        std::thread::sleep(Duration::from_millis(10));
        let mut t = tape.lock().unwrap();
        let ahead = |p: &Option<(Child, Instant, usize)>| p.as_ref().map_or(0., |(_, at, sent)| *sent as f32 / RATE as f32 - at.elapsed().as_secs_f32());
        if t.over || !t.play {
            // o que foi para o tocador e ainda não soou volta para a fita
            let back = (ahead(&player).max(0.) * RATE as f32) as usize;
            if let Some((mut child, ..)) = player.take() {
                let _ = (child.kill(), child.wait());
                for s in last.drain(last.len().saturating_sub(back)..).rev() {
                    t.sound.push_front(s);
                }
                last.clear();
            }
            t.audible = false;
            if t.over {
                return;
            }
            continue;
        }
        if t.sound.is_empty() {
            t.audible = ahead(&player) > -0.1 && player.is_some();
            continue;
        }
        if player.is_none() {
            let child = Command::new("pw-cat")
                .args(["--playback", "-P", "{ node.name = melven-voz }", "--latency", "40ms", "--rate", &RATE.to_string(), "--channels", "1", "--format", "s16", "--raw", "-"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            let Ok(child) = child else {
                t.sound.clear();
                continue;
            };
            player = Some((child, Instant::now(), 0));
        }
        t.audible = true;
        let mut chunk = vec![];
        let ahead = ahead(&player);
        let Some((child, at, sent)) = player.as_mut() else { continue };
        if ahead < 0. {
            // ficou sem som por um tempo: o relógio recomeça daqui
            (*at, *sent) = (Instant::now(), 0);
        }
        while (*sent as f32 / RATE as f32) < at.elapsed().as_secs_f32() + LEAD && !t.sound.is_empty() {
            let n = STEP.min(t.sound.len());
            chunk.extend(t.sound.drain(..n));
            *sent += n;
        }
        drop(t);
        last.extend(&chunk);
        let keep = last.len().saturating_sub(RATE);
        last.drain(..keep);
        let bytes: Vec<u8> = chunk.iter().flat_map(|s| s.to_le_bytes()).collect();
        if child.stdin.as_mut().is_none_or(|i| i.write_all(&bytes).is_err()) {
            let _ = (child.kill(), child.wait());
            player = None;
        }
    }
}

fn link(args: &[&str]) -> bool {
    Command::new("pw-link").args(args).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// Tudo o que o PipeWire conhece agora.
pub fn dump() -> Vec<Value> {
    let out = Command::new("pw-dump").stderr(Stdio::null()).output();
    out.ok().and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or_default()
}

fn node(all: &[Value], name: &str) -> Option<u64> {
    all.iter().find(|o| o["info"]["props"]["node.name"] == name && o["type"] == "PipeWire:Interface:Node")?["id"].as_u64()
}

fn ports(all: &[Value], node: u64, way: &str) -> Vec<u64> {
    let mine = |o: &&Value| {
        let p = &o["info"]["props"];
        o["type"] == "PipeWire:Interface:Port" && p["node.id"] == node && p["port.direction"] == way
    };
    all.iter().filter(mine).filter_map(|o| o["id"].as_u64()).collect()
}

fn links(all: &[Value], node: u64) -> Vec<(u64, u64)> {
    all.iter()
        .filter(|o| o["type"] == "PipeWire:Interface:Link" && o["info"]["output-node-id"] == node)
        .filter_map(|o| Some((o["info"]["output-port-id"].as_u64()?, o["info"]["input-port-id"].as_u64()?)))
        .collect()
}

/// Os sons que esses processos tocam.
pub fn streams(all: &[Value], mine: impl Fn(u32) -> bool) -> Vec<u64> {
    let props = |o: &Value| o["info"]["props"].clone();
    let clients: Vec<u64> =
        all.iter().filter(|o| props(o)["pipewire.sec.pid"].as_u64().is_some_and(|p| mine(p as u32))).filter_map(|o| o["id"].as_u64()).collect();
    all.iter()
        .filter(|o| {
            let p = props(o);
            p["media.class"] == "Stream/Output/Audio" && p["client.id"].as_u64().is_some_and(|c| clients.contains(&c))
        })
        .filter_map(|o| o["id"].as_u64())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{PAUSE, STEP, Tape, links, node, ports, streams};
    use serde_json::json;

    #[test]
    fn long_silences_are_not_kept() {
        let mut t = Tape::default();
        (0..100).for_each(|_| t.push(&[0; STEP]));
        assert!(t.sound.is_empty());
        t.push(&[900; STEP]);
        (0..500).for_each(|_| t.push(&[3; STEP]));
        t.push(&[900; STEP]);
        assert_eq!(t.sound.len(), 2 * STEP + PAUSE);
    }

    #[test]
    fn finds_only_the_sound_of_the_agent() {
        let all = [
            json!({"id": 5, "type": "PipeWire:Interface:Client", "info": {"props": {"pipewire.sec.pid": 42}}}),
            json!({"id": 6, "type": "PipeWire:Interface:Client", "info": {"props": {"pipewire.sec.pid": 43}}}),
            json!({"id": 10, "type": "PipeWire:Interface:Node", "info": {"props": {"media.class": "Stream/Output/Audio", "client.id": 5, "node.name": "voz"}}}),
            // o microfone dele não é tocado
            json!({"id": 11, "type": "PipeWire:Interface:Node", "info": {"props": {"media.class": "Stream/Input/Audio", "client.id": 5}}}),
            json!({"id": 12, "type": "PipeWire:Interface:Node", "info": {"props": {"media.class": "Stream/Output/Audio", "client.id": 6}}}),
            json!({"id": 20, "type": "PipeWire:Interface:Port", "info": {"props": {"node.id": 10, "port.direction": "out"}}}),
            json!({"id": 30, "type": "PipeWire:Interface:Link", "info": {"output-node-id": 10, "output-port-id": 20, "input-port-id": 7}}),
        ];
        assert_eq!(streams(&all, |p| p == 42), [10]);
        assert_eq!((node(&all, "voz"), ports(&all, 10, "out"), links(&all, 10)), (Some(10), vec![20], vec![(20, 7)]));
    }
}
