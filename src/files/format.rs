//! Formatar o arquivo aberto com o programa que o projeto ou a máquina já tem. Só roda a pedido:
//! a configuração de um formatador pode executar código do projeto.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Depois disso o formatador é encerrado.
const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Prettier,
    Rustfmt,
    Ruff,
    Gofmt,
}

/// Um formatador que serve para o arquivo.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Tool {
    kind: Kind,
    bin: PathBuf,
    /// a pasta de onde ele é chamado, para achar a configuração do projeto
    home: PathBuf,
}

fn kind(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    Some(match ext.as_str() {
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "json" | "jsonc" | "css" | "scss" | "less" | "html"
        | "htm" | "vue" | "md" | "markdown" | "yaml" | "yml" => Kind::Prettier,
        "rs" => Kind::Rustfmt,
        "py" | "pyi" => Kind::Ruff,
        "go" => Kind::Gofmt,
        _ => return None,
    })
}

/// As pastas do arquivo até a raiz do repositório ou, sem um, até a do projeto: nada de fora dele é executado.
fn folders<'a>(path: &'a Path, root: &Path) -> Vec<&'a Path> {
    let all: Vec<&Path> = path.ancestors().skip(1).collect();
    let end = all.iter().position(|d| d.join(".git").exists()).or_else(|| all.iter().position(|d| *d == root));
    all[..end.map_or(0, |i| i + 1)].to_vec()
}

fn installed(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).filter(|d| d.is_absolute()).map(|d| d.join(name)).find(|p| p.is_file())
}

/// O formatador deste arquivo: o do projeto primeiro, depois o da máquina.
pub(super) fn find(path: &Path, root: &Path) -> Option<Tool> {
    let kind = kind(path)?;
    let dirs = folders(path, root);
    let (name, inside): (_, &[&str]) = match kind {
        Kind::Prettier => ("prettier", &["node_modules/.bin/prettier"]),
        Kind::Ruff => ("ruff", &[".venv/bin/ruff", "venv/bin/ruff"]),
        Kind::Rustfmt => ("rustfmt", &[]),
        Kind::Gofmt => ("gofmt", &[]),
    };
    for dir in &dirs {
        if let Some(bin) = inside.iter().map(|i| dir.join(i)).find(|p| p.is_file()) {
            return Some(Tool { kind, bin, home: dir.to_path_buf() });
        }
    }
    let home = if kind == Kind::Prettier { root } else { path.parent()? };
    Some(Tool { kind, bin: installed(name)?, home: home.into() })
}

/// A edição do Rust no `Cargo.toml` mais próximo, ou no do workspace dele.
fn edition(path: &Path, root: &Path) -> String {
    let given = |dir: &&Path| {
        let text = std::fs::read_to_string(dir.join("Cargo.toml")).ok()?;
        let line = text.lines().map(str::trim).find(|l| l.starts_with("edition"))?;
        let (name, value) = line.split_once('=')?;
        let value = value.split('#').next()?.trim().trim_matches(['"', '\'']);
        (name.trim() == "edition" && value.len() == 4 && value.bytes().all(|b| b.is_ascii_digit())).then(|| value.to_string())
    };
    folders(path, root).iter().find_map(given).unwrap_or("2021".into())
}

/// O texto formatado; o arquivo no disco não muda.
pub(super) fn run(tool: &Tool, path: &Path, root: &Path, text: &str) -> Result<String, String> {
    let mut c = Command::new(&tool.bin);
    match tool.kind {
        Kind::Prettier => c.arg("--stdin-filepath").arg(path),
        // o rustup baixaria a versão do projeto que faltasse
        Kind::Rustfmt => c.args(["--emit", "stdout", "--edition", &edition(path, root)]).env("RUSTUP_AUTO_INSTALL", "0"),
        Kind::Ruff => c.args(["format", "--stdin-filename"]).arg(path).arg("-"),
        Kind::Gofmt => &mut c,
    };
    let out = crate::run::finish(c.current_dir(&tool.home), text, PATIENCE)?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        let line = why.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("the formatter failed");
        return Err(line.trim_start_matches("error: ").chars().take(200).collect());
    }
    let new = String::from_utf8(out.stdout).map_err(|_| "its answer was not text")?;
    if new.trim().is_empty() && !text.trim().is_empty() {
        return Err("it returned an empty file".into());
    }
    Ok(new)
}

/// Só o trecho que muda entre os dois textos: onde fica no antigo, e o que entra no lugar.
pub(super) fn difference<'a>(old: &str, new: &'a str) -> (std::ops::Range<usize>, &'a str) {
    let mut from = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(from) || !new.is_char_boundary(from) {
        from -= 1;
    }
    let mut tail = old[from..].bytes().rev().zip(new[from..].bytes().rev()).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(old.len() - tail) || !new.is_char_boundary(new.len() - tail) {
        tail -= 1;
    }
    (from..old.len() - tail, &new[from..new.len() - tail])
}

#[cfg(test)]
mod tests {
    use super::{Kind, Tool, difference, edition, find, run};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    fn script(path: &Path, body: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn the_formatter_of_the_project_comes_first_and_none_from_outside() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("app");
        fs::create_dir_all(root.join("src")).unwrap();
        let file = root.join("src/a.ts");
        // fora do projeto: não vale
        let outside = tmp.path().join("node_modules/.bin/prettier");
        script(&outside, "cat");
        assert!(find(&file, &root).is_none_or(|t| t.bin != outside));
        let own = root.join("node_modules/.bin/prettier");
        script(&own, "cat");
        let tool = find(&file, &root).unwrap();
        assert_eq!((tool.bin, tool.home), (own, root.clone()));
        assert!(find(&root.join("a.png"), &root).is_none());
    }

    #[test]
    fn a_failure_never_becomes_the_text() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, bin) = (tmp.path(), tmp.path().join("node_modules/.bin/prettier"));
        let file = root.join("a.css");
        let go = |body: &str| {
            script(&bin, body);
            let tool = Tool { kind: Kind::Prettier, bin: bin.clone(), home: root.into() };
            loop {
                let done = run(&tool, &file, root, "a{}");
                // outro teste abriu um programa enquanto o arquivo era escrito, e ainda o segura
                if !done.as_ref().is_err_and(|e| e.contains("Text file busy")) {
                    break done;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        assert_eq!(go("tr a b"), Ok("b{}".into()));
        assert_eq!(go("echo; echo error: linha 3 >&2; exit 2"), Err("linha 3".into()));
        assert!(go("cat > /dev/null").is_err());
    }

    #[test]
    fn rust_follows_the_edition_of_the_project() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, file) = (tmp.path(), tmp.path().join("one/src/a.rs"));
        fs::create_dir_all(root.join("one/src")).unwrap();
        assert_eq!(edition(&file, root), "2021");
        fs::write(root.join("Cargo.toml"), "[workspace.package]\nedition = \"2024\" # nova\n").unwrap();
        fs::write(root.join("one/Cargo.toml"), "[package]\nedition.workspace = true\n").unwrap();
        assert_eq!(edition(&file, root), "2024");
        fs::write(root.join("one/Cargo.toml"), "[package]\nedition = \"2018\"\n").unwrap();
        assert_eq!(edition(&file, root), "2018");
    }

    #[test]
    fn only_what_changed_is_replaced() {
        let check = |old: &str, new: &str| {
            let (at, with) = difference(old, new);
            assert_eq!(format!("{}{with}{}", &old[..at.start], &old[at.end..]), new);
            (at, with.to_string())
        };
        assert_eq!(check("fn a(){ }\n", "fn a() { }\n"), (6..6, " ".into()));
        assert_eq!(check("igual", "igual"), (5..5, String::new()));
        check("aaa", "aa");
        check("é", "ê");
        check("", "x");
        check("a\n\n\nb", "a\n\nb");
    }
}
