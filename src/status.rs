//! Uso do Claude (contexto, sessão e semana), pela mesma informação que o Claude Code
//! manda para a barra de status. O app guarda uma cópia e chama a barra da pessoa em seguida.
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// Onde o Claude compacta a conversa dentro do Melven.
pub const COMPACT_AT: u64 = 400_000;

fn dir() -> PathBuf {
    crate::store::data_dir().join("status")
}

/// Um texto que o shell lê como uma palavra só, sem executar nada dele.
pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// O `statusLine` da pessoa, com o comando trocado por um que antes guarda a cópia.
fn wrap(mine: Option<&Value>, file: &Path) -> Value {
    let (file, tmp) = (file.display().to_string(), file.with_extension("tmp").display().to_string());
    let mut line = mine.filter(|v| v["command"].is_string()).cloned().unwrap_or(json!({ "type": "command" }));
    let mut command =
        format!("i=$(cat); printf %s \"$i\" > {} && mv {} {}", quote(&tmp), quote(&tmp), quote(&file));
    if let Some(own) = line["command"].as_str() {
        command += &format!("; printf %s \"$i\" | {{ {own}\n}}");
    }
    line["command"] = command.into();
    line
}

/// Opções para abrir o Claude: o corte do contexto e a cópia do uso. Não muda os arquivos da pessoa.
pub fn claude_args(cwd: &str, session: &str) -> Vec<String> {
    let mut args = vec!["--autocompact".into(), COMPACT_AT.to_string()];
    if std::fs::create_dir_all(dir()).is_ok() {
        // a mais específica vale, como no Claude Code
        let home = std::env::home_dir().unwrap_or_default();
        let mine = [
            Path::new(cwd).join(".claude/settings.local.json"),
            Path::new(cwd).join(".claude/settings.json"),
            home.join(".claude/settings.json"),
        ]
        .iter()
        .filter_map(|p| serde_json::from_slice::<Value>(&std::fs::read(p).ok()?).ok())
        .map(|v| v["statusLine"].clone())
        .find(|v| !v.is_null());
        let line = wrap(mine.as_ref(), &dir().join(format!("{session}.json")));
        args.extend(["--settings".into(), json!({ "statusLine": line }).to_string()]);
    }
    args
}

/// Apaga cópias de conversas sem uso há uma semana.
pub fn sweep() {
    for entry in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        let old = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if old.is_some_and(|t| t > Duration::from_secs(7 * 86400)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[derive(Clone, Default)]
struct Seen {
    /// tamanho do contexto do modelo, por conversa
    sizes: HashMap<String, u64>,
    /// (porcentagem, quando zera) da sessão e da semana, da cópia mais nova que tem os dois
    limits: Option<Value>,
}

fn read(dir: &Path) -> Seen {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort();
    let mut seen = Seen::default();
    for (_, path) in files.into_iter().rev() {
        let Some(v) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { continue };
        let id = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if let Some(size) = v["context_window"]["context_window_size"].as_u64() {
            seen.sizes.insert(id, size);
        }
        let limit = |k: &str| {
            let l = &v["rate_limits"][k];
            Some(json!([l["used_percentage"].as_f64()?, l["resets_at"].as_f64()?]))
        };
        if seen.limits.is_none()
            && let (Some(five), Some(week)) = (limit("five_hour"), limit("seven_day"))
        {
            seen.limits = Some(json!({ "5h": five, "7d": week }));
        }
    }
    seen
}

/// Relido no máximo uma vez por segundo, mesmo com a tela redesenhando.
fn latest() -> Seen {
    static LAST: LazyLock<Mutex<Option<(Instant, Seen)>>> = LazyLock::new(Default::default);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_ref().is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(1)) {
        *last = Some((Instant::now(), read(&dir())));
    }
    last.as_ref().map(|(_, s)| s.clone()).unwrap_or_default()
}

/// Tokens que cabem antes de compactar: o corte, ou o tamanho do modelo se for menor.
pub fn window(session: Option<&str>) -> u64 {
    session.and_then(|s| latest().sizes.get(s).copied()).map_or(COMPACT_AT, |size| size.min(COMPACT_AT))
}

pub fn limits() -> Option<Value> {
    latest().limits
}

#[cfg(test)]
mod tests {
    use super::{read, wrap};
    use serde_json::json;
    use std::io::Write;

    #[test]
    fn keeps_a_copy_and_still_runs_the_persons_bar() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("uma 'conversa'.json");
        let sent = r#"{"a":"x \"y\" $HOME","context_window":{"context_window_size":1000000},
            "rate_limits":{"five_hour":{"used_percentage":43,"resets_at":10},"seven_day":{"used_percentage":31,"resets_at":20}}}"#;
        let run = |line: serde_json::Value| {
            let mut sh = std::process::Command::new("sh")
                .args(["-c", line["command"].as_str().unwrap()])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            sh.stdin.take().unwrap().write_all(sent.as_bytes()).unwrap();
            String::from_utf8(sh.wait_with_output().unwrap().stdout).unwrap()
        };
        let mine = json!({ "type": "command", "command": "cat | tr a-z A-Z # barra", "refreshInterval": 1 });
        let line = wrap(Some(&mine), &file);
        assert_eq!(line["refreshInterval"], 1);
        assert_eq!(run(line), sent.to_uppercase());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), sent);
        assert_eq!(run(wrap(None, &file)), "");
        let seen = read(tmp.path());
        assert_eq!(seen.sizes["uma 'conversa'"], 1_000_000);
        assert_eq!(seen.limits.unwrap(), json!({ "5h": [43.0, 10.0], "7d": [31.0, 20.0] }));
    }
}
