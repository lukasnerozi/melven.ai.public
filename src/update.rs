//! Versão nova do Melven: o aviso na barra do topo, o download e a troca do AppImage.
//! O app pergunta ao GitHub qual é a última versão publicada, sem mandar nada da pessoa. Só baixa e só
//! reinicia quando ela clica. Sem internet, fica quieto.
//!
//! A versão nova fica ao lado do AppImage, escondida, até o "Restart". A antiga continua guardada até a
//! nova ficar um tempo aberta: se a nova cair antes disso, a antiga volta.
use crate::ds::{self, Ds, Variant, button, ds, icon};
use crate::whatsnew::{now, version};
use crate::{MelvenApp, Popup, toast};
use gpui_kit::component::StyledExt;
use gpui_kit::*;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const API: &str = "https://api.github.com/repos/lukasnerozi/melven.ai.public/releases/latest";
const PAGE: &str = "https://github.com/lukasnerozi/melven.ai.public/releases";
/// O app termina de abrir antes da primeira pergunta.
const FIRST: Duration = Duration::from_secs(5);
const EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// Não deu para perguntar.
const AGAIN: Duration = Duration::from_secs(60 * 60);
/// Aberta por este tempo, a versão nova está boa e a antiga pode sair.
const SETTLED: Duration = Duration::from_secs(10);
/// Muito acima do tamanho de hoje (30 MB): só para um número errado não encher o disco.
const MOST: u64 = 500_000_000;
const WIDE: f32 = 300.;

/// O que o `AppRun` passa: o endereço do AppImage. Não é uma variável porque os agentes a herdariam.
pub const FROM: &str = "--appimage=";
/// A versão nova não abriu, e esta voltou.
pub const BACK: &str = "--update-failed";

/// Espera o app terminar e abre a versão nova. Se ela cair antes de apagar a antiga, a antiga volta.
const SWAP: &str = r#"n=0
while kill -0 "$3" 2>/dev/null && [ $n -lt 300 ]; do sleep 0.1; n=$((n + 1)); done
"$1" && exit
[ -e "$2" ] && mv -f "$2" "$1" && exec "$1" --update-failed"#;

static APPIMAGE: OnceLock<PathBuf> = OnceLock::new();

/// Tira dos argumentos o que veio do `AppRun`.
pub fn take_args(args: &mut Vec<String>) {
    if let Some(path) = args.iter().find_map(|a| a.strip_prefix(FROM))
        && let Ok(path) = Path::new(path).canonicalize()
        && path.is_file()
    {
        let _ = APPIMAGE.set(path);
    }
    args.retain(|a| !a.starts_with(FROM));
}

/// O arquivo ao lado do AppImage, escondido e com o nome dele.
fn beside(file: &Path, what: &str) -> PathBuf {
    file.with_file_name(format!(".{}.{what}", file.file_name().unwrap_or_default().to_string_lossy()))
}

#[derive(Clone, Debug, PartialEq)]
struct Release {
    version: String,
    url: String,
    size: u64,
    sha256: String,
}

/// A resposta do GitHub, se ela tem um arquivo para este computador que dê para conferir.
fn read(v: &Value, page: &str) -> Option<Release> {
    let tag = v["tag_name"].as_str()?;
    let number = tag.strip_prefix('v').unwrap_or(tag);
    version(number)?;
    let end = format!("-{}.AppImage", std::env::consts::ARCH);
    let file = v["assets"].as_array()?.iter().find(|a| a["name"].as_str().is_some_and(|n| n.ends_with(&end)))?;
    let url = file["browser_download_url"].as_str().filter(|u| u.starts_with(&format!("{page}/download/")))?;
    let sha256 = file["digest"].as_str()?.strip_prefix("sha256:")?.to_lowercase();
    let size = file["size"].as_u64().filter(|s| (1..=MOST).contains(s))?;
    (sha256.len() == 64).then(|| Release { version: number.into(), url: url.into(), size, sha256 })
}

/// De onde vêm as versões. Só o programa de desenvolvimento aceita outro endereço, para os testes.
fn source() -> (String, String) {
    match std::env::var("MELVEN_RELEASES") {
        Ok(base) if cfg!(debug_assertions) => (format!("{base}/latest"), base),
        _ => (API.into(), PAGE.into()),
    }
}

fn net() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(12)).timeout_read(Duration::from_secs(30)).build()
}

/// `Ok(None)`: esta já é a última.
fn check() -> Result<Option<Release>, String> {
    let (api, page) = source();
    let answer = net().get(&api).set("Accept", "application/vnd.github+json").call().map_err(|e| e.to_string())?;
    let v: Value = answer.into_json().map_err(|e| e.to_string())?;
    Ok(read(&v, &page).filter(|r| version(&r.version) > Some(now())))
}

fn hex(sum: Sha256) -> String {
    sum.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Ela já foi baixada, e a pessoa fechou o app sem reiniciar por aqui.
fn already(file: &Path, want: &Release) -> bool {
    let kept = beside(file, "update");
    let mine = |a: &Path, b: &Path| Some(a.symlink_metadata().ok()?.uid() == b.metadata().ok()?.uid());
    mine(&kept, file) == Some(true)
        && std::fs::File::open(&kept).is_ok_and(|f| fetch(f, &mut std::io::sink(), want, &|_| {}).is_ok())
}

/// Copia conferindo o tamanho e a soma: um arquivo pela metade ou trocado não passa.
fn fetch(mut from: impl Read, to: &mut impl Write, want: &Release, say: &dyn Fn(f32)) -> Result<(), String> {
    let (mut sum, mut done, mut buf) = (Sha256::new(), 0u64, vec![0; 64 * 1024]);
    let mut told = Instant::now();
    loop {
        let n = from.read(&mut buf).map_err(|e| format!("The download stopped: {e}"))?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > want.size {
            break;
        }
        sum.update(&buf[..n]);
        to.write_all(&buf[..n]).map_err(|e| format!("Couldn't save the file: {e}"))?;
        if told.elapsed().as_millis() > 100 {
            told = Instant::now();
            say(done as f32 / want.size as f32);
        }
    }
    if done != want.size || hex(sum) != want.sha256 {
        return Err("The file didn't arrive whole. Try again.".into());
    }
    Ok(())
}

fn download(file: &Path, want: &Release, say: &dyn Fn(f32)) -> Result<(), String> {
    let folder = file.parent().ok_or("The folder of the app was not found.")?;
    // na mesma pasta, para a troca ser de uma vez só; some sozinho se algo der errado
    let mut part = tempfile::Builder::new()
        .prefix(".melven-")
        .tempfile_in(folder)
        .map_err(|e| format!("Couldn't write to {}: {e}", folder.display()))?;
    let answer = net().get(&want.url).call().map_err(|e| match e {
        ureq::Error::Status(n, _) => format!("GitHub answered {n}."),
        ureq::Error::Transport(_) => "There is no connection.".into(),
    })?;
    fetch(answer.into_reader(), &mut part, want, say)?;
    let save = |e: std::io::Error| format!("Couldn't save the file: {e}");
    part.as_file().set_permissions(std::fs::Permissions::from_mode(0o755)).map_err(save)?;
    part.as_file().sync_all().map_err(save)?;
    part.persist(beside(file, "update")).map_err(|e| save(e.error))?;
    Ok(())
}

/// Guarda a versão antiga e põe a nova no lugar dela, com o mesmo nome: os atalhos continuam valendo.
fn swap(file: &Path) -> std::io::Result<()> {
    let old = beside(file, "previous");
    let _ = std::fs::remove_file(&old);
    if std::fs::hard_link(file, &old).is_err() {
        std::fs::copy(file, &old)?;
    }
    std::fs::rename(beside(file, "update"), file)
}

/// Abre a versão nova assim que o processo `pid` terminar.
fn reopen(file: &Path, pid: u32) -> std::io::Result<()> {
    let mut sh = Command::new("/bin/sh");
    sh.args(["-c", SWAP, "melven-update"]).arg(file).arg(beside(file, "previous")).arg(pid.to_string());
    for name in crate::cache::GIVE_BACK {
        sh.env_remove(name);
    }
    sh.process_group(0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(|_| ())
}

#[derive(Clone, Default, PartialEq)]
enum Step {
    #[default]
    None,
    Found,
    /// quanto já veio, de 0 a 1
    Loading(f32),
    Ready,
}

#[derive(Default)]
pub struct Update {
    step: Step,
    release: Option<Release>,
    /// o fechamento em andamento é para trocar de versão
    restart: bool,
}

enum News {
    Part(f32),
    End(Result<(), String>),
}

impl MelvenApp {
    /// Ao abrir o app, e depois uma vez por dia.
    pub fn watch_updates(&mut self, cx: &mut Context<Self>) {
        if std::env::args().any(|a| a == BACK) {
            self.toasts.error(format!("The new version didn't open. You are back on Melven {}.", env!("CARGO_PKG_VERSION")));
        }
        if let Some(file) = APPIMAGE.get() {
            cx.background_spawn(async move {
                smol::Timer::after(SETTLED).await;
                let _ = std::fs::remove_file(beside(file, "previous"));
            })
            .detach();
        }
        cx.spawn(async move |this, cx| {
            let mut wait = FIRST;
            loop {
                smol::Timer::after(wait).await;
                let found = cx.background_spawn(async {
                    let found = check()?;
                    let ready = found.as_ref().zip(APPIMAGE.get()).is_some_and(|(r, file)| already(file, r));
                    Ok::<_, String>((found, ready))
                });
                let found = found.await;
                wait = if found.is_ok() { EVERY } else { AGAIN };
                let alive = this.update(cx, |me, cx| {
                    let Ok((Some(release), ready)) = found else { return };
                    // no meio de um download, ou com uma pronta, fica a que já está
                    if matches!(me.update.step, Step::None | Step::Found) {
                        me.update.step = if ready { Step::Ready } else { Step::Found };
                        me.update.release = Some(release);
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn download_update(&mut self, cx: &mut Context<Self>) {
        let Some(release) = self.update.release.clone().filter(|_| self.update.step == Step::Found) else { return };
        // não veio do AppImage: não há arquivo para trocar
        let Some(file) = APPIMAGE.get() else {
            self.popup = Popup::None;
            cx.open_url(&format!("{PAGE}/latest"));
            return cx.notify();
        };
        self.toasts.retry();
        self.update.step = Step::Loading(0.);
        cx.notify();
        let (tx, rx) = smol::channel::unbounded();
        std::thread::spawn(move || {
            let end = download(file, &release, &|part| {
                let _ = tx.send_blocking(News::Part(part));
            });
            let _ = tx.send_blocking(News::End(end));
        });
        cx.spawn(async move |this, cx| {
            while let Ok(news) = rx.recv().await {
                let alive = this.update(cx, |me, cx| {
                    me.update.step = match news {
                        News::Part(part) => Step::Loading(part),
                        News::End(Ok(())) => Step::Ready,
                        News::End(Err(e)) => {
                            me.toasts.slip(format!("Couldn't download the new version. {e}"));
                            Step::Found
                        }
                    };
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn restart_updated(&mut self, cx: &mut Context<Self>) {
        self.popup = Popup::None;
        if !self.voices.is_empty() || self.dialling.is_some() {
            return self.toast(toast::Kind::Warning, "End the call before you restart", None, cx);
        }
        // com algo não salvo, pergunta antes; quem cancela e fecha o app depois não reinicia
        let quit = self.may_quit(cx);
        self.update.restart = true;
        if quit {
            cx.quit();
        }
        cx.notify();
    }

    /// Fechar o app do jeito comum não troca de versão.
    pub fn no_restart(&mut self) {
        self.update.restart = false;
    }

    /// O app está fechando.
    pub fn finish_update(&mut self) {
        let Some(file) = APPIMAGE.get().filter(|_| self.update.restart) else { return };
        if let Err(e) = swap(file).and_then(|()| reopen(file, std::process::id())) {
            eprintln!("could not change to the new version: {e}");
        }
    }

    /// O botão da barra do topo e o cartão dele. Só existe quando há versão nova.
    pub fn render_update(&self, cx: &mut Context<Self>) -> Option<Div> {
        let release = self.update.release.as_ref().filter(|_| self.update.step != Step::None)?;
        let d = ds(cx);
        let open = self.popup == Popup::Update;
        let label = match self.update.step {
            Step::Loading(part) => format!("{:.0}%", part * 100.),
            Step::Ready => "Restart".into(),
            _ => "Update".into(),
        };
        let hover = if d.dark { d.meter_track } else { d.divider };
        let chip = div()
            .id("update")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(24.))
            .px(px(8.))
            .rounded(px(8.))
            .bg(if open { hover } else { d.surface_muted })
            .hover(move |s| s.bg(hover))
            .cursor_pointer()
            .text_size(px(12.))
            .line_height(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(d.text_primary)
            .child(icon("download", 14., d.text_primary))
            .child(label)
            // a barra não deve arrastar a janela
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, _, cx| {
                this.popup = if this.popup == Popup::Update { Popup::None } else { Popup::Update };
                cx.notify();
            }));
        let card = self.fx.show("update", open, 130).map(|t| {
            let _shade = ds::faded(t);
            deferred(self.update_card(release, &d, cx).opacity(t)).with_priority(1)
        });
        Some(div().relative().flex_none().ml(px(4.)).child(chip).children(card))
    }

    fn update_card(&self, release: &Release, d: &Ds, cx: &mut Context<Self>) -> Stateful<Div> {
        let number = &release.version;
        let (title, text) = match self.update.step {
            Step::Loading(_) => (format!("Downloading Melven {number}"), "You can keep working.".into()),
            Step::Ready if !self.running.is_empty() => (format!("Melven {number} is ready"), "An agent is still working. Restarting stops it.".into()),
            Step::Ready => (format!("Melven {number} is ready"), "Restart to use it. Your chats stay saved.".into()),
            _ => (format!("Melven {number} is available"), format!("You have {}.", env!("CARGO_PKG_VERSION"))),
        };
        let page = format!("{PAGE}/tag/v{number}");
        let foot = match self.update.step {
            Step::Loading(part) => div()
                .mt(px(20.))
                .mb(px(6.))
                .h(px(4.))
                .rounded(px(2.))
                .bg(d.meter_track)
                .overflow_hidden()
                .child(div().h_full().w(relative(part.clamp(0., 1.))).rounded(px(2.)).bg(d.text_primary)),
            _ => {
                let ready = self.update.step == Step::Ready;
                let (other, main) = if ready { ("Later", "Restart") } else { ("What's new", "Update") };
                div()
                    .h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .mt(px(16.))
                    .child(button("update-other", other, None, Variant::Secondary, d).on_click(cx.listener(move |this, _, _, cx| {
                        if !ready {
                            cx.open_url(&page);
                        }
                        this.popup = Popup::None;
                        cx.notify();
                    })))
                    .child(button("update-main", main, None, Variant::Primary, d).on_click(cx.listener(move |this, _, _, cx| {
                        if ready { this.restart_updated(cx) } else { this.download_update(cx) }
                    })))
            }
        };
        div()
            .id("update-card")
            .absolute()
            .top(px(28.))
            .left_0()
            .w(px(WIDE))
            .p(px(16.))
            .rounded(px(16.))
            .bg(d.surface_raised)
            .shadow(d.shadow_menu())
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .v_flex()
            .text_size(px(14.))
            .line_height(px(20.))
            .child(div().font_weight(FontWeight::MEDIUM).text_color(d.text_strong).child(title))
            .child(div().mt(px(2.)).text_color(d.text_secondary).child(text))
            .child(foot)
    }
}

#[cfg(test)]
mod tests {
    use super::{BACK, PAGE, Release, already, beside, fetch, hex, read, reopen, swap};
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, Instant};

    fn sum(bytes: &[u8]) -> String {
        hex(Sha256::new_with_prefix(bytes))
    }

    fn release(bytes: &[u8]) -> Release {
        Release { version: "9.0.0".into(), url: String::new(), size: bytes.len() as u64, sha256: sum(bytes) }
    }

    #[test]
    fn reads_only_a_release_it_can_check() {
        let name = format!("Melven-9.1.0-{}.AppImage", std::env::consts::ARCH);
        let answer = |tag: &str, url: &str, digest: Value| {
            json!({"tag_name": tag, "assets": [
                {"name": format!("{name}.sha256"), "browser_download_url": url, "size": 90, "digest": digest},
                {"name": name, "browser_download_url": url, "size": 30, "digest": digest},
            ]})
        };
        let (url, good) = (format!("{PAGE}/download/v9.1.0/{name}"), json!(format!("sha256:{}", sum(b"a"))));
        let got = read(&answer("v9.1.0", &url, good.clone()), PAGE).unwrap();
        assert_eq!((got.version.as_str(), got.size), ("9.1.0", 30));
        for bad in [
            answer("nightly", &url, good.clone()),
            answer("v9.1.0", "https://example.com/Melven.AppImage", good.clone()),
            answer("v9.1.0", &url, Value::Null),
            answer("v9.1.0", &url, json!("sha256:abc")),
            json!({"tag_name": "v9.1.0", "assets": []}),
            json!({"message": "API rate limit exceeded"}),
        ] {
            assert_eq!(read(&bad, PAGE), None);
        }
    }

    #[test]
    fn a_broken_download_is_refused() {
        let want = release(b"the new version");
        let get = |bytes: &[u8]| {
            let mut out = vec![];
            fetch(bytes, &mut out, &want, &|_| {}).map(|()| out)
        };
        assert_eq!(get(b"the new version").unwrap(), b"the new version");
        for bad in [&b"the new ver"[..], b"the bad version", b"the new version and more", b""] {
            assert!(get(bad).is_err());
        }
    }

    /// Um "AppImage" de mentira: um script que anota que abriu.
    fn app(path: &Path, body: &str) {
        std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Troca de versão com `body` como a nova, e devolve o que as duas anotaram.
    fn change(body: &str, done: &str) -> (tempfile::TempDir, PathBuf, String) {
        let dir = tempfile::tempdir().unwrap();
        let (file, log) = (dir.path().join("My Melven.AppImage"), dir.path().join("log"));
        app(&file, &format!("echo \"old $1\" >> '{}'", log.display()));
        app(&beside(&file, "update"), &body.replace("LOG", &format!("'{}'", log.display())));
        swap(&file).unwrap();
        assert!(!beside(&file, "update").exists() && beside(&file, "previous").exists());
        let mut running = Command::new("sleep").arg("0.3").spawn().unwrap();
        reopen(&file, running.id()).unwrap();
        // só abre depois que o app antigo termina
        assert!(!log.exists());
        running.wait().unwrap();
        let start = Instant::now();
        let read = || std::fs::read_to_string(&log).unwrap_or_default();
        while !read().ends_with(done) && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let said = read();
        (dir, file, said)
    }

    #[test]
    fn the_new_version_opens_after_the_old_one_closes() {
        let (_dir, file, said) = change("echo new >> LOG", "new\n");
        assert_eq!(said, "new\n");
        assert!(std::fs::read_to_string(&file).unwrap().contains("echo new"));
    }

    #[test]
    fn the_old_version_comes_back_if_the_new_one_falls() {
        let (_dir, file, said) = change("echo new >> LOG; exit 1", "failed\n");
        assert_eq!(said, format!("new\nold {BACK}\n"));
        assert!(std::fs::read_to_string(&file).unwrap().contains("echo \"old"));
        assert!(!beside(&file, "previous").exists());
    }

    #[test]
    fn a_version_already_downloaded_is_checked_again() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Melven.AppImage");
        std::fs::write(&file, "old").unwrap();
        let want = release(b"new");
        assert!(!already(&file, &want));
        std::fs::write(beside(&file, "update"), "new").unwrap();
        assert!(already(&file, &want));
        std::fs::write(beside(&file, "update"), "bad").unwrap();
        assert!(!already(&file, &want));
    }
}
