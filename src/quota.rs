//! Uso da conta no Antigravity (sessão de 5h e semana), pelo próprio `agy usage`.
//! O comando leva uns 2 s e consulta a conta: roda por trás, só quando alguém abre o medidor
//! ou a página do agente, e a tela fica com a última resposta até a próxima chegar.
use crate::MelvenApp;
use gpui_kit::*;
use serde_json::Value;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const AGAIN: Duration = Duration::from_secs(60);
const LONGEST: Duration = Duration::from_secs(20);

/// Modelos que dividem os mesmos limites.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub name: String,
    models: Vec<String>,
    /// (nome, porcentagem usada, quando zera)
    pub limits: Vec<(&'static str, f32, Option<f64>)>,
}

impl Group {
    pub fn rows(&self) -> Vec<(String, f32, String)> {
        self.limits.iter().map(|(name, used, resets)| crate::settings::limit_row(name, *used, *resets)).collect()
    }
}

#[derive(Default)]
pub struct Quota {
    pub groups: Vec<Group>,
    /// a última consulta não deu certo
    pub failed: bool,
    asked: Option<Instant>,
    busy: bool,
}

impl Quota {
    /// O grupo do modelo em uso; sem saber qual é, o primeiro (os modelos da casa).
    pub fn of(&self, model: &str) -> Option<&Group> {
        // "Gemini Carbon · high" e "gemini-carbon-high" são o mesmo
        let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
        let model = plain(model);
        self.groups.iter().find(|g| g.models.iter().any(|m| model.starts_with(&plain(m)))).or(self.groups.first())
    }

    /// O que dizer enquanto não há número nenhum.
    pub fn note(&self) -> Option<&'static str> {
        match (self.groups.is_empty(), self.failed && !self.busy) {
            (false, _) => None,
            (true, true) => Some("Couldn't read the account usage."),
            (true, false) => Some("Reading the account usage…"),
        }
    }
}

/// "2026-12-26T19:12:42Z" em segundos desde 1970.
fn seconds(t: &str) -> Option<f64> {
    let part = |r: std::ops::Range<usize>| t.get(r)?.parse::<i64>().ok();
    if !t.ends_with('Z') {
        return None;
    }
    let (y, m, d) = (part(0..4)?, part(5..7)?, part(8..10)?);
    // o ano começa em março, para o dia a mais de fevereiro ficar no fim
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 1 - 719468;
    Some((days * 86400 + part(11..13)? * 3600 + part(14..16)? * 60 + part(17..19)?) as f64)
}

fn parse(out: &[u8]) -> Option<Vec<Group>> {
    let v: Value = serde_json::from_slice(out).ok()?;
    let groups: Vec<Group> = v["command"]["data"]["groups"]
        .as_array()?
        .iter()
        .filter_map(|g| {
            let list = g["description"].as_str().and_then(|d| d.split_once(':')).map_or("", |(_, l)| l);
            let limit = |name, window: &str| {
                let b = g["buckets"].as_array()?.iter().find(|b| b["window"] == window)?;
                let used = 100. * (1. - b["remaining_fraction"].as_f64()?.clamp(0., 1.));
                Some((name, used as f32, b["reset_time"].as_str().and_then(seconds)))
            };
            let limits: Vec<_> = [limit("Session", "5h"), limit("Week", "weekly")].into_iter().flatten().collect();
            (!limits.is_empty()).then(|| Group {
                name: g["name"].as_str().unwrap_or_default().into(),
                models: list.split(',').map(|m| m.trim().to_string()).filter(|m| !m.is_empty()).collect(),
                limits,
            })
        })
        .collect();
    (!groups.is_empty()).then_some(groups)
}

fn ask() -> Option<Vec<Group>> {
    let mut child = Command::new("agy")
        .args(["usage", "--json"])
        .current_dir(std::env::home_dir()?)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    // a resposta é pequena: cabe no pipe sem ninguém lendo
    while child.try_wait().ok()?.is_none() {
        if start.elapsed() > LONGEST {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    parse(&child.wait_with_output().ok()?.stdout)
}

impl MelvenApp {
    /// Busca o uso de novo, no máximo uma vez por minuto. Os outros agentes não precisam.
    pub fn refresh_quota(&mut self, agent: &str, cx: &mut Context<Self>) {
        let q = &mut self.quota;
        if agent != "gemini" || q.busy || (!q.failed && q.asked.is_some_and(|t| t.elapsed() < AGAIN)) {
            return;
        }
        q.busy = true;
        q.asked = Some(Instant::now());
        let task = cx.background_spawn(async move { ask() });
        cx.spawn(async move |this, cx| {
            let got = task.await;
            let _ = this.update(cx, |me, cx| {
                me.quota.busy = false;
                me.quota.failed = got.is_none();
                if let Some(groups) = got {
                    me.quota.groups = groups;
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Quota, parse, seconds};

    const OUT: &str = r#"{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[
        {"name":"Gemini Models","description":"Models within this group: Gemini Neon, Gemini Carbon, Orchestrator (Neon)","buckets":[
            {"window":"weekly","remaining_fraction":0.75,"reset_time":"2026-12-26T19:12:42Z"},
            {"window":"5h","remaining_fraction":0.5,"reset_time":"2026-12-25T10:36:24Z"}]},
        {"name":"Claude and GPT models","description":"Models within this group: Claude Opus 5.5","buckets":[
            {"window":"weekly","remaining_fraction":1},{"window":"5h","remaining_fraction":1}]}]}}}"#;

    #[test]
    fn what_is_left_becomes_what_was_used() {
        let q = Quota { groups: parse(OUT.as_bytes()).unwrap(), ..Default::default() };
        let mine = q.of("Gemini Carbon · high").unwrap();
        assert_eq!(mine.limits, [("Session", 50., Some(1798194984.)), ("Week", 25., Some(1798312362.))]);
        assert_eq!(q.of("Claude Opus 5.5 (Low)").unwrap().limits, [("Session", 0., None), ("Week", 0., None)]);
        assert_eq!(q.of("claude-opus-5-5-low").unwrap().name, "Claude and GPT models");
        assert_eq!(q.of("Default").unwrap().name, "Gemini Models");
    }

    #[test]
    fn a_strange_answer_is_no_answer() {
        for out in ["", "not json", "{}", r#"{"command":{"data":{"groups":[]}}}"#] {
            assert!(parse(out.as_bytes()).is_none(), "{out}");
        }
        assert_eq!(seconds("1970-01-01T00:00:00Z"), Some(0.));
        assert_eq!(seconds("2024-02-29T12:00:00Z"), Some(1709208000.));
        assert_eq!(seconds("amanhã"), None);
    }
}
