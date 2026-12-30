//! Imagens e arquivos anexados à mensagem: o "+" do campo, o Ctrl+V, as miniaturas e o que vai para o agente.
use crate::ds::{self, ds, icon};
use crate::{Popup, MelvenApp, menu_item, store};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::*;
use gpui_kit::*;
use crate::cache::{Cache, Stamp, stamp};
use std::time::{Instant, Duration};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// O texto de uma mensagem que só tem imagem.
pub const ONLY: &str = "[image]";
/// Os anexos do pedido de um cartão do Overview, que não é um chat.
pub const CARD: &str = "overview-card";
/// Maior arquivo de texto que cabe numa mensagem para um modelo local.
const TEXT_MAX: u64 = 200_000;

/// Onde ficam as cópias das imagens de um chat. São apagadas com ele.
pub fn dir(chat: &str) -> PathBuf {
    root().join(chat)
}

fn root() -> PathBuf {
    store::data_dir().join("attachments")
}

pub fn is_picture(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp")
}

/// Os caminhos, se o texto colado é só uma lista de imagens que existem.
fn picture_paths(text: &str) -> Vec<PathBuf> {
    let paths = text.trim().lines().map(|l| {
        let l = l.trim();
        let path = l.strip_prefix("file://").map_or(PathBuf::from(l), |l| PathBuf::from(l.replace("%20", " ")));
        (path.is_absolute() && is_picture(&path) && path.is_file()).then_some(path)
    });
    paths.collect::<Option<Vec<_>>>().unwrap_or_default()
}

/// Apaga as cópias de chats que não existem mais e as que nenhum cartão mostra (`used` são as que mostram).
/// As de menos de um dia podem ser de outra janela.
pub fn sweep(chats: std::collections::HashSet<std::ffi::OsString>, used: std::collections::HashSet<PathBuf>) {
    let old = |e: &std::fs::DirEntry| e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|d| d.as_secs() > 86_400));
    for entry in std::fs::read_dir(dir(CARD)).into_iter().flatten().flatten() {
        if old(&entry) && !used.contains(&entry.path()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    for entry in std::fs::read_dir(root()).into_iter().flatten().flatten() {
        if entry.file_name() == CARD || chats.contains(&entry.file_name()) {
            continue;
        }
        if old(&entry) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Guarda a imagem na pasta do chat. O nome não tem espaço: o Antigravity só reconhece caminhos assim.
fn keep(dir: &Path, bytes: &[u8]) -> Result<PathBuf, String> {
    let ext = match image::guess_format(bytes) {
        Ok(image::ImageFormat::Png) => "png",
        Ok(image::ImageFormat::Jpeg) => "jpg",
        Ok(image::ImageFormat::WebP) => "webp",
        _ => return Err("Couldn't open this file as an image. Try PNG, JPG or WebP.".into()),
    };
    let fail = |e: std::io::Error| format!("Couldn't attach the image. {e}");
    std::fs::create_dir_all(dir).map_err(fail)?;
    let at = (store::now() * 1e6) as u64;
    let path = (0..).map(|n| dir.join(format!("{:x}.{ext}", at + n))).find(|p| !p.exists()).unwrap_or_default();
    std::fs::write(&path, bytes).map_err(fail)?;
    Ok(path)
}

/// O texto que vai para o agente: os arquivos que não são imagem vão como caminhos no fim.
pub fn wire(text: &str, files: &[String]) -> String {
    let paths: Vec<&str> = files.iter().filter(|f| !is_picture(Path::new(f))).map(String::as_str).collect();
    match (text.is_empty(), paths.is_empty()) {
        (true, true) if !files.is_empty() => ONLY.into(),
        (_, true) => text.into(),
        (true, false) => format!("Attached files:\n{}", paths.join("\n")),
        (false, false) => format!("{text}\n\nAttached files:\n{}", paths.join("\n")),
    }
}

/// Tira as marcas das imagens que os agentes põem na frente do texto: "[Image #1] texto".
pub fn untag(t: &str) -> String {
    let mut rest = t.trim();
    let own = root();
    loop {
        if let Some((n, after)) = rest.strip_prefix("[Image #").and_then(|r| r.split_once(']'))
            && n.chars().all(|c| c.is_ascii_digit())
        {
            rest = after.trim_start();
            continue;
        }
        // o agente não reconheceu a imagem e o caminho ficou no texto
        let word = rest.split_whitespace().next().unwrap_or("");
        if !word.is_empty() && Path::new(word).starts_with(&own) {
            rest = rest[word.len()..].trim_start();
            continue;
        }
        break;
    }
    if rest.is_empty() { ONLY.into() } else { rest.into() }
}

/// O texto de um arquivo, para um modelo local, que não abre arquivos sozinho.
pub fn read_text(path: &Path) -> Option<String> {
    let small = path.metadata().is_ok_and(|m| m.is_file() && m.len() <= TEXT_MAX);
    small.then(|| std::fs::read_to_string(path).ok()).flatten()
}

type Thumb = Option<Arc<Image>>;
const BUDGET: usize = 32 * 1024 * 1024;
static DECODERS: smol::lock::Semaphore = smol::lock::Semaphore::new(2);

struct Preview {
    image: Thumb,
    stamp: Option<Stamp>,
    side: u32,
    checked: Instant,
    loading: bool,
}

pub(crate) struct Thumbs(std::cell::RefCell<Cache<Preview>>);

impl Default for Thumbs {
    fn default() -> Self { Self(std::cell::RefCell::new(Cache::new(BUDGET))) }
}

impl MelvenApp {
    pub(crate) fn prune_thumbs(&mut self) {
        let active: std::collections::HashSet<_> = self.attached.values().flatten().map(PathBuf::as_path).collect();
        self.thumbs.0.get_mut().retain(|path| active.contains(path));
    }

    fn thumb(&self, path: &Path, side: u32, cx: &mut Context<Self>) -> Thumb {
        let mut all = self.thumbs.0.borrow_mut();
        let (previous, old) = if let Some(t) = all.get(path) {
            if t.loading || (t.side == side && t.checked.elapsed() < Duration::from_secs(2)) {
                return t.image.clone();
            }
            t.loading = true;
            (t.image.clone(), (t.side == side).then_some(t.stamp))
        } else {
            all.put(path.into(), Preview {
                image: None, stamp: None, side, checked: Instant::now(), loading: true,
            }, 0);
            (None, None)
        };
        let path = path.to_path_buf();
        cx.spawn(async move |this, cx| {
            let _permit = DECODERS.acquire().await;
            if !this.update(cx, |me, _| me.thumbs.0.get_mut().get(&path).is_some()).unwrap_or(false) {
                return;
            }
            let file = path.clone();
            let (current, png) = smol::unblock(move || {
                let current = stamp(&file);
                let png = (Some(current) != old).then(|| crate::picture::thumbnail_at(&file, side).ok());
                (current, png)
            }).await;
            let _ = this.update(cx, |me, cx| {
                let cache = me.thumbs.0.get_mut();
                let Some(slot) = cache.get(&path) else { return };
                slot.loading = false;
                slot.checked = Instant::now();
                if let Some(png) = png {
                    let bytes = png.as_ref().map_or(0, |b| b.len() + 4 * (side as usize).pow(2));
                    let image = png.map(|b| Arc::new(Image::from_bytes(ImageFormat::Png, b)));
                    cache.put(path, Preview { image, stamp: current, side, checked: Instant::now(), loading: false }, bytes);
                    cx.notify();
                }
            });
        }).detach();
        previous
    }

    /// De quem são os anexos agora: do cartão, no Overview, ou do chat aberto.
    fn attach_spot(&self) -> Option<String> {
        if self.asking_card() { Some(CARD.into()) } else { self.current.clone() }
    }

    fn focus_attached(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking_card() {
            self.focus_ask(window, cx);
        } else {
            self.input.update(cx, |s, cx| s.focus(window, cx));
        }
    }

    /// Ctrl+V no campo: uma imagem ou arquivos copiados viram anexos. Texto segue o caminho normal.
    pub fn paste_attachment(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.attach_spot() else { return false };
        let files: Vec<PathBuf> = item
            .entries
            .iter()
            .filter_map(|e| if let ClipboardEntry::ExternalPaths(p) = e { Some(p.0.to_vec()) } else { None })
            .flatten()
            .collect();
        if !files.is_empty() {
            self.attach(id, files, false, cx);
            return true;
        }
        if let Some(text) = item.text().filter(|t| !t.trim().is_empty()) {
            // uma imagem copiada no gerenciador de arquivos chega como o caminho dela
            let card = id == CARD;
            // no cartão, o caminho de qualquer arquivo: ali o agente não abriria
            let pictures = if card { crate::overview::sheet::paths(&text) } else { picture_paths(&text) };
            let any = !pictures.is_empty();
            if any {
                self.attach(id, pictures, !card, cx);
            }
            return any;
        }
        let Some(picture) = item.entries.iter().find_map(|e| if let ClipboardEntry::Image(i) = e { Some(i) } else { None }) else {
            return false;
        };
        match keep(&dir(&id), &picture.bytes) {
            Ok(path) => self.attached.entry(id).or_default().push(path),
            Err(e) => self.toasts.error(e),
        }
        cx.notify();
        true
    }

    /// Abre o seletor de arquivos do sistema.
    fn choose_attachments(&mut self, pictures: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = Popup::None;
        self.focus_attached(window, cx);
        cx.notify();
        let Some(id) = self.attach_spot() else { return };
        let ask = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(if pictures { "Load image" } else { "Attach file" }.into()),
        });
        cx.spawn(async move |this, cx| {
            let result = ask.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok(Some(paths))) => this.attach(id, paths, pictures, cx),
                // fechou o seletor sem escolher
                Ok(Ok(None)) | Err(_) => {}
                Ok(Err(e)) => {
                    this.toasts.error(format!("Couldn't open the file picker. {e}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Anexa ao chat: as imagens são copiadas, os outros arquivos ficam onde estão.
    fn attach(&mut self, id: String, paths: Vec<PathBuf>, pictures: bool, cx: &mut Context<Self>) {
        let local = self.store.get(&id).is_some_and(|c| c.agent == "ollama");
        let card = id == CARD;
        let folder = dir(&id);
        cx.spawn(async move |this, cx| {
            let done = smol::unblock(move || {
                let one = |p: PathBuf| match () {
                    _ if pictures || is_picture(&p) => {
                        std::fs::read(&p).map_err(|e| format!("Couldn't attach the image. {e}")).and_then(|b| keep(&folder, &b))
                    }
                    _ if !p.is_file() => Err("Only files can be attached, not folders.".into()),
                    _ if card => crate::overview::sheet::gather(std::slice::from_ref(&p)).map(|_| p),
                    _ if local && read_text(&p).is_none() => {
                        Err("Local models only take images and text files up to 200 KB.".into())
                    }
                    _ => Ok(p),
                };
                paths.into_iter().map(one).collect::<Vec<Result<PathBuf, String>>>()
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                // o chat pode ter sido apagado enquanto isso
                if !card && this.store.get(&id).is_none() {
                    return;
                }
                for one in done {
                    match one {
                        Ok(p) => {
                            let all = this.attached.entry(id.clone()).or_default();
                            if !all.contains(&p) {
                                all.push(p);
                            }
                        }
                        Err(e) => this.toasts.error(e),
                    }
                }
                if card {
                    this.measure_given(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn attach_dropped(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.attach_spot().filter(|_| !paths.is_empty()) else { return };
        self.attach(id, paths, false, cx);
        self.focus_attached(window, cx);
    }

    /// Faz de `area` um lugar onde se soltam arquivos, com o aviso por cima enquanto um passa nela.
    pub fn takes_files(&self, area: Div, cx: &mut Context<Self>) -> Div {
        let d = ds(cx);
        let note = div()
            .h_flex()
            .items_center()
            .gap(px(8.))
            .h(px(40.))
            .px(px(16.))
            .rounded(px(12.))
            .bg(d.surface_raised)
            .shadow(d.shadow_menu())
            .text_size(px(14.))
            .text_color(d.text_primary)
            .child(icon("plus", 16., d.icon_default))
            .child("Drop to attach");
        area.relative()
            .on_drop(cx.listener(|this, p: &ExternalPaths, window, cx| this.attach_dropped(p.paths().to_vec(), window, cx)))
            .on_drop(cx.listener(|this, p: &Dragged, window, cx| this.attach_dropped(vec![p.0.clone()], window, cx)))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .p(px(8.))
                    .opacity(0.)
                    .drag_over::<ExternalPaths>(|s, _, _, _| s.opacity(1.))
                    .drag_over::<Dragged>(|s, _, _, _| s.opacity(1.))
                    .child(
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(16.))
                            .bg(d.surface.opacity(0.8))
                            .border_1()
                            .border_color(d.text_subtle)
                            .child(note),
                    ),
            )
    }

    /// O ✕ da miniatura. A cópia sai; um arquivo da pessoa nunca é tocado.
    fn detach_file(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.attach_spot() else { return };
        if let Some(all) = self.attached.get_mut(&id) {
            all.retain(|p| p != path);
        }
        self.prune_thumbs();
        if path.starts_with(root()) {
            let _ = std::fs::remove_file(path);
        }
        self.fx.forget(&format!("attached-{}", path.display()));
        self.focus_attached(window, cx);
        self.measure_given(cx);
        cx.notify();
    }

    /// As miniaturas dentro do campo, acima do texto.
    pub fn render_attached(&self, chat: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let all = self.attached.get(chat).filter(|a| !a.is_empty())?;
        let d = ds(cx);
        let mut row = div().h_flex().flex_wrap().gap(px(10.)).px(px(8.)).pt(px(2.)).pb(px(12.));
        // Reserva o PNG e o RGBA de cada imagem, inclusive em colagens grandes.
        let side = ((BUDGET / 10 / all.len()) as f64).sqrt().clamp(16., 192.) as u32;
        for (i, path) in all.iter().enumerate() {
            let t = self.fx.show(&format!("attached-{}", path.display()), true, 130).unwrap_or(1.);
            let (open, gone) = (path.clone(), path.clone());
            let body = if is_picture(path) {
                let picture = (i < 2048).then(|| self.thumb(path, side, cx)).flatten();
                div().size(px(56.)).flex().items_center().justify_center().map(|el| match picture {
                    Some(p) => el.child(img(p).size_full().rounded(px(10.)).object_fit(ObjectFit::Cover)),
                    None => el.child(icon("image", 18., d.icon_default)),
                })
            } else {
                file_card(path, &d).h(px(56.))
            };
            let hover = d.action_hover;
            row = row.child(
                div()
                    .relative()
                    .flex_none()
                    .opacity(t)
                    .child(
                        body.id(("attached", i))
                            .rounded(px(10.))
                            .bg(d.surface_muted)
                            .shadow(d.shadow_surface())
                            .cursor_pointer()
                            .on_click(move |_, _, cx| cx.open_with_system(&open)),
                    )
                    .child(
                        // a posição fica por fora: a dica põe `relative` no botão
                        div().absolute().top(px(-6.)).right(px(-6.)).child(div()
                            .id(("detach", i))
                            .size(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(d.action)
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .child(icon("close", 10., d.on_action))
                            .map(|el| self.tip(el, &format!("detach-{i}"), "Remove", ds::Side::Top, cx))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.tip_over = None;
                                this.detach_file(&gone, window, cx)
                            }))),
                    ),
            );
        }
        Some(row.into_any_element())
    }

    /// O "+" do campo e o menu dele.
    pub fn render_attach_button(&self, cx: &mut Context<Self>) -> Div {
        let d = ds(cx);
        let open = self.popup == Popup::Attach;
        let hover = d.hover;
        let button = ds::icon_button("attachbtn", "plus", false, &d)
            .when(open, |s| s.bg(hover))
            .map(|el| if open { el } else { self.tip(el, "attach", "Add image or file", ds::Side::Top, cx) })
            .on_click(cx.listener(|this, _, _, cx| {
                this.tip_over = None;
                this.popup = if this.popup == Popup::Attach { Popup::None } else { Popup::Attach };
                cx.notify();
            }));
        let mut wrap = div().relative().flex_none().child(button);
        if let Some(t) = self.fx.show("attach", open, 130) {
            let _shade = ds::faded(t);
            let d = ds(cx);
            let item = |id: &'static str, glyph: &str, label: &'static str| {
                menu_item(id, &d).child(icon(glyph, 16., d.icon_default)).child(div().flex_1().whitespace_nowrap().child(label))
            };
            let list = div()
                .absolute()
                .left_0()
                // abre para cima: entra subindo 4px
                .bottom(px(40. - 4. * (1. - t)))
                .w(px(248.))
                .p(px(6.))
                .rounded(px(14.))
                .bg(d.surface_raised)
                .shadow(d.shadow_menu())
                .occlude()
                .opacity(t)
                .child(
                    item("attach-image", "image", "Load image from computer")
                        .on_click(cx.listener(|this, _, window, cx| this.choose_attachments(true, window, cx))),
                )
                .child(
                    item("attach-file", "file", "Attach file")
                        .on_click(cx.listener(|this, _, window, cx| this.choose_attachments(false, window, cx))),
                );
            // na janela do cartão, por cima dela
            wrap = wrap.child(deferred(list).with_priority(if self.overview.making() { 3 } else { 1 }));
        }
        wrap
    }

    /// Os anexos de uma mensagem enviada, em cima do balão dela.
    pub fn render_sent(&self, id: usize, files: &[String], tall: f32, cx: &mut Context<Self>) -> Div {
        let d = ds(cx);
        let (pictures, others): (Vec<PathBuf>, Vec<PathBuf>) = files.iter().map(PathBuf::from).partition(|p| is_picture(p));
        let many = pictures.len() > 1;
        let cards = others.into_iter().enumerate().map(|(n, p)| {
            file_card(&p, &d)
                .id(("sent-file", id * 100 + n))
                .h(px(40.))
                .rounded(px(12.))
                .bg(d.surface_muted)
                .cursor_pointer()
                .on_click(move |_, _, cx| cx.open_with_system(&p))
        });
        div()
            .v_flex()
            .items_end()
            .gap(px(6.))
            // várias ficam menores, lado a lado
            .children(self.render_pictures(id, pictures, if many { tall.min(140.) } else { tall }, cx).map(|row| {
                row.when(many, |s| s.flex_row().flex_wrap().justify_end())
            }))
            .children(cards.collect::<Vec<_>>())
    }
}

/// Um arquivo da lista do painel, sendo arrastado.
pub struct Dragged(pub PathBuf);

/// O que acompanha o mouse enquanto ele é arrastado.
pub struct Ghost(PathBuf, Point<Pixels>);

impl Dragged {
    /// `at` é onde a linha foi pega: o cartão fica junto do mouse, e não do começo dela.
    pub fn ghost(&self, at: Point<Pixels>, cx: &mut App) -> Entity<Ghost> {
        let path = self.0.clone();
        cx.new(|_| Ghost(path, at))
    }
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let d = ds(cx);
        let card = file_card(&self.0, &d).h(px(32.)).rounded(px(10.)).bg(d.surface_raised).shadow(d.shadow_menu());
        div().pl(self.1.x + px(12.)).pt(self.1.y + px(8.)).child(card)
    }
}

/// Ícone e nome de um arquivo anexado.
fn file_card(path: &Path, d: &ds::Ds) -> Div {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    div()
        .h_flex()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .max_w(px(220.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(d.text_primary)
        .child(icon("file", 16., d.icon_default))
        .child(div().min_w_0().truncate().child(name))
}

#[cfg(test)]
mod tests {
    use super::{ONLY, keep, untag, wire};

    #[test]
    fn the_agents_marks_leave_the_text() {
        assert_eq!(untag("[Image #1]  Que cor é?"), "Que cor é?");
        assert_eq!(untag("[Image #1][Image #12] a [Image #3]"), "a [Image #3]");
        assert_eq!(untag("[Image #1]"), ONLY);
        assert_eq!(untag("[Image #x] a"), "[Image #x] a");
        assert_eq!(untag(&format!("{} Que cor é?", super::dir("c").join("a.png").display())), "Que cor é?");
        assert_eq!(untag("/tmp/outra.png e"), "/tmp/outra.png e");
    }

    #[test]
    fn pictures_go_apart_and_files_go_as_paths() {
        let f = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(wire("oi", &[]), "oi");
        assert_eq!(wire("oi", &f(&["/a.PNG"])), "oi");
        assert_eq!(wire("", &f(&["/a.png"])), ONLY);
        assert_eq!(wire("oi", &f(&["/a.png", "/b c.pdf"])), "oi\n\nAttached files:\n/b c.pdf");
        assert_eq!(wire("", &f(&["/b.pdf"])), "Attached files:\n/b.pdf");
    }

    #[test]
    fn only_real_pictures_are_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let mut png = std::io::Cursor::new(vec![]);
        image::RgbImage::new(2, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let (a, b) = (keep(tmp.path(), png.get_ref()).unwrap(), keep(tmp.path(), png.get_ref()).unwrap());
        assert!(a != b && a.extension().unwrap() == "png" && a.exists() && b.exists());
        assert!(keep(tmp.path(), b"texto").is_err());
        let (x, y) = (a.display(), b.display());
        assert_eq!(super::picture_paths(&format!("{x}\nfile://{y}\n")), [a.clone(), b.clone()]);
        assert!(super::picture_paths(&format!("veja {x}")).is_empty() && super::picture_paths(&format!("{x}\noi")).is_empty());
    }
}
