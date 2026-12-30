//! Uso da conta no Codex (sessão de 5h e semana). A cada resposta ele grava, na própria conversa,
//! quanto já foi usado: vale a anotação mais nova entre as últimas conversas mexidas.
use serde_json::{Value, json};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// O fim do arquivo basta: a anotação vem em toda resposta.
const END: u64 = 512 * 1024;

fn files(dir: &Path, depth: u8, out: &mut Vec<(SystemTime, PathBuf)>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() && depth > 0 {
            files(&e.path(), depth - 1, out);
        } else if kind.is_file()
            && e.path().extension().is_some_and(|x| x == "jsonl")
            && let Some(at) = e.metadata().ok().and_then(|m| m.modified().ok())
        {
            out.push((at, e.path()));
        }
    }
}

/// (hora da anotação, limites) da última que o arquivo tem.
fn last(path: &Path) -> Option<(String, Value)> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(END))).ok()?;
    let mut buf = vec![];
    f.read_to_end(&mut buf).ok()?;
    String::from_utf8_lossy(&buf).lines().rev().filter(|l| l.contains("\"rate_limits\"")).find_map(|l| {
        let v: Value = serde_json::from_str(l).ok()?;
        let r = &v["payload"]["rate_limits"];
        // alguns modelos têm limites só deles
        if r["limit_id"].as_str().is_some_and(|id| id != "codex") {
            return None;
        }
        let mut out = json!({});
        for w in [&r["primary"], &r["secondary"]] {
            let key = match w["window_minutes"].as_u64() {
                Some(300) => "5h",
                Some(10080) => "7d",
                _ => continue,
            };
            out[key] = json!([w["used_percent"].as_f64()?, w["resets_at"].as_f64()?]);
        }
        (!out.as_object()?.is_empty()).then(|| (v["timestamp"].as_str().unwrap_or("").to_string(), out))
    })
}

fn newest(dir: &Path) -> Option<Value> {
    let mut all = vec![];
    files(dir, 3, &mut all);
    all.sort_by_key(|a| std::cmp::Reverse(a.0));
    all.iter().take(8).filter_map(|(_, p)| last(p)).max_by(|a, b| a.0.cmp(&b.0)).map(|(_, v)| v)
}

/// Relido no máximo a cada 5 s, e fora da tela: quem desenha recebe o último que se sabe.
pub fn limits() -> Option<Value> {
    static KNOWN: LazyLock<Mutex<(Option<Instant>, Option<Value>)>> = LazyLock::new(Default::default);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let first = known.0.is_none();
    if known.0.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
        known.0 = Some(Instant::now());
        let read = || newest(&std::env::home_dir()?.join(".codex/sessions"));
        if first {
            known.1 = read();
        } else {
            std::thread::spawn(move || {
                let new = read();
                KNOWN.lock().unwrap_or_else(|e| e.into_inner()).1 = new;
            });
        }
    }
    known.1.clone()
}

#[cfg(test)]
mod tests {
    use super::newest;
    use serde_json::json;

    #[test]
    fn the_newest_note_wins() {
        let tmp = tempfile::tempdir().unwrap();
        let day = tmp.path().join("2026/12/28");
        std::fs::create_dir_all(&day).unwrap();
        let note = |at: &str, id: &str, used: f64| {
            json!({"timestamp": at, "payload": {"type": "token_count", "rate_limits": {"limit_id": id,
                "primary": {"used_percent": used, "window_minutes": 300, "resets_at": 10},
                "secondary": {"used_percent": 31.0, "window_minutes": 10080, "resets_at": 20}}}})
            .to_string()
        };
        assert_eq!(newest(tmp.path()), None);
        std::fs::write(day.join("b.jsonl"), format!("{}\n{}\n{{\"x\":1}}\n", note("2026-12-28T10", "codex", 5.), note("2026-12-28T12", "codex", 9.))).unwrap();
        std::fs::write(day.join("a.jsonl"), format!("{}\n{}\n", note("2026-12-28T11", "codex", 7.), note("2026-12-28T13", "outro", 99.))).unwrap();
        assert_eq!(newest(tmp.path()).unwrap(), json!({"5h": [9.0, 10.0], "7d": [31.0, 20.0]}));
    }
}
