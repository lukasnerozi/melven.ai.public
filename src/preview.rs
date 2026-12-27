//! O que é página, onde ela fica e o que muda com ela; a página viva está em `live.rs`.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

pub fn is_page(path: &Path) -> bool {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase());
    ext.is_some_and(|e| ["html", "htm", "svg"].contains(&e.as_str()))
}

/// Última mudança na página ou no que costuma vir com ela (CSS, JS, imagens), na pasta e nas de dentro.
pub fn stamp(page: &Path) -> Option<SystemTime> {
    fn walk(dir: &Path, depth: usize, left: &mut usize, best: &mut Option<SystemTime>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if *left == 0 {
                return;
            }
            *left -= 1;
            let (path, name) = (e.path(), e.file_name().to_string_lossy().to_lowercase());
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                if depth > 0 && !name.starts_with('.') && name != "node_modules" && name != "target" {
                    walk(&path, depth - 1, left, best);
                }
            } else if ["css", "js", "mjs", "json", "svg", "png", "jpg", "jpeg", "webp", "gif", "woff2"]
                .contains(&name.rsplit('.').next().unwrap_or(""))
            {
                *best = (*best).max(e.metadata().and_then(|m| m.modified()).ok());
            }
        }
    }
    let mut best = page.metadata().and_then(|m| m.modified()).ok();
    if let Some(dir) = page.parent() {
        walk(dir, 2, &mut 1000, &mut best);
    }
    best
}

pub fn url(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

/// Abre no navegador padrão (um SVG pelo sistema abriria no visualizador de imagens).
pub fn browse(path: &Path) -> bool {
    let Ok(out) = Command::new("xdg-settings").args(["get", "default-web-browser"]).output() else { return false };
    let app = String::from_utf8_lossy(&out.stdout).trim().to_string();
    !app.is_empty() && Command::new("gtk-launch").arg(app).arg(url(path)).status().is_ok_and(|s| s.success())
}

pub fn chrome() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    ["google-chrome-stable", "google-chrome", "chromium", "chromium-browser", "brave-browser"]
        .iter()
        .find_map(|name| std::env::split_paths(&path).map(|dir| dir.join(name)).find(|p| p.is_file()))
}

#[cfg(test)]
mod tests {
    use super::{is_page, stamp, url};
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    #[test]
    fn names_and_dates() {
        assert_eq!(url(Path::new("/a b/ç#?.html")), "file:///a%20b/%C3%A7%23%3F.html");
        assert!(is_page(Path::new("a.HTML")) && is_page(Path::new("a.svg")) && !is_page(Path::new("a.md")));
        let tmp = tempfile::tempdir().unwrap();
        let page = tmp.path().join("a.html");
        std::fs::write(&page, "").unwrap();
        std::fs::create_dir(tmp.path().join("css")).unwrap();
        let css = std::fs::File::create(tmp.path().join("css/a.css")).unwrap();
        let later = SystemTime::now() + Duration::from_secs(60);
        css.set_modified(later).unwrap();
        assert_eq!(stamp(&page), Some(later));
    }
}
