//! Imagens do computador citadas numa resposta: aparecem logo abaixo do texto.
use crate::MelvenApp;
use crate::ds::ds;
use gpui_kit::component::StyledExt;
use gpui_kit::component::text::{TextView, TextViewState, TextViewStyle};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

const MAX: usize = 6;
/// Maior lado guardado na memória e a largura máxima na tela.
const SIDE: u32 = 1280;
const WIDE: f32 = 610.;

/// Texto em markdown sem buscar imagens da internet: no lugar delas fica a descrição.
pub fn markdown(id: impl Into<ElementId>, text: impl Into<SharedString>, cx: &App) -> TextView {
    dress(TextView::markdown(id, text), cx)
}

/// Como `markdown`, com o texto já preparado guardado por quem chama: sair da tela não o perde.
pub fn kept(state: &Entity<TextViewState>, cx: &App) -> TextView {
    dress(TextView::new(state), cx)
}

fn dress(view: TextView, cx: &App) -> TextView {
    let d = ds(cx);
    // tabela como os cartões do design system: só linhas horizontais, cabeçalho pequeno
    let style = TextViewStyle {
        table: StyleRefinement::default().bg(d.surface).rounded(px(12.)).border_color(d.hairline()),
        table_head: StyleRefinement::default()
            .bg(d.surface_muted.opacity(0.6))
            .text_color(d.text_secondary)
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM),
        table_cell: StyleRefinement::default().px(px(14.)).py(px(8.)).border_color(gpui_kit::transparent_black()),
        code_block: StyleRefinement::default().overflow_hidden(),
        ..Default::default()
    };
    view.selectable(true)
        .style(style)
        .on_link_click(open_link)
        .image_source(|_| {
            ImageSource::from(|_: &mut Window, _: &mut App| Some(Err(ImageCacheError::Asset("local only".into()))))
        })
        .code_block_actions(|block, _, _| CopyCode { code: block.code(), lang: block.lang() })
}

/// Canto do card de código: a linguagem e o botão de copiar, só com o mouse no card.
#[derive(IntoElement)]
struct CopyCode {
    code: SharedString,
    lang: Option<SharedString>,
}

impl RenderOnce for CopyCode {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        const CARD: &str = "code-card";
        let d = ds(cx);
        // conta os cliques: só o último apaga o "copiado"
        let copied = window.use_keyed_state("copied", cx, |_, _| (false, 0usize));
        let done = copied.read(cx).0;
        let code = self.code;
        let button = crate::ds::icon_button("copy-code", if done { "check" } else { "copy" }, true, &d)
            // o clique não começa uma seleção de texto
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(code.trim_end_matches('\n').to_string()));
                let turn = copied.update(cx, |c, cx| {
                    *c = (true, c.1 + 1);
                    cx.notify();
                    c.1
                });
                let copied = copied.downgrade();
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(std::time::Duration::from_millis(1600)).await;
                    let _ = copied.update(cx, |c, cx| {
                        if c.1 == turn {
                            c.0 = false;
                            cx.notify();
                        }
                    });
                })
                .detach();
            });
        // a biblioteca só dá o canto: esta área sobra para todos os lados e o card a corta
        // (`overflow_hidden` no estilo), então passar o mouse nela é passar no card
        div().group(CARD).absolute().top(px(-8.)).right(px(-8.)).size(px(8000.)).child(
            div()
                .absolute()
                .top(px(8.))
                .right(px(8.))
                .h_flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(8.))
                .bg(d.surface_raised)
                .opacity(0.)
                .group_hover(CARD, |s| s.opacity(1.))
                .children(self.lang.filter(|l| !l.is_empty()).map(|lang| {
                    div().pl(px(8.)).text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(lang)
                }))
                .child(button),
        )
    }
}

/// Quem abre os links do texto.
pub struct Links(pub WeakEntity<crate::MelvenApp>);
impl Global for Links {}

fn open_link(url: &SharedString, click: &ClickEvent, window: &mut Window, cx: &mut App) {
    let app = cx.try_global::<Links>().and_then(|l| l.0.upgrade());
    match app {
        Some(app) => app.update(cx, |app, cx| app.open_link(url, click.modifiers().control, window, cx)),
        None => cx.open_url(url),
    }
}

/// Caminhos de imagem que existem, na ordem em que aparecem no texto.
fn find(text: &str, cwd: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = vec![];
    for line in text.lines() {
        let low = line.to_ascii_lowercase();
        for ext in [".png", ".jpg", ".jpeg", ".webp"] {
            for (at, _) in low.match_indices(ext) {
                let end = at + ext.len();
                if low[end..].starts_with(|c: char| c.is_alphanumeric()) {
                    continue;
                }
                // o nome pode ter espaço: tenta primeiro o que está entre crases, parênteses ou aspas
                let starts = ['`', '(', '"', '\'', '<'].iter().filter_map(|c| line[..at].rfind(*c).map(|i| i + 1));
                let word = line[..at].rfind([' ', '\t', '*', '[', '(', '`']).map_or(0, |i| i + 1);
                let found = starts.chain([word]).filter_map(|s| resolve(&line[s..end], cwd)).next();
                if let Some(path) = found.filter(|p| !out.contains(p)) {
                    out.push(path);
                }
            }
        }
    }
    // o laço vai por extensão: volta para a ordem do texto
    out.sort_by_key(|p| p.file_name().and_then(|n| text.find(n.to_str()?)).unwrap_or(usize::MAX));
    out.truncate(MAX);
    out
}

fn resolve(raw: &str, cwd: &Path) -> Option<PathBuf> {
    let raw = raw.strip_prefix("file://").unwrap_or(raw).replace("%20", " ");
    if raw.contains("://") {
        return None;
    }
    let path = match raw.strip_prefix("~/") {
        Some(rest) => std::env::home_dir()?.join(rest),
        None => cwd.join(&raw),
    };
    path.is_file().then_some(path)
}

pub(crate) fn load(path: &Path) -> Option<(Arc<Image>, (f32, f32))> {
    let picture = crate::picture::open(path).ok()?;
    let picture = if picture.width().max(picture.height()) > SIDE {
        picture.resize(SIDE, SIDE, image::imageops::FilterType::Triangle)
    } else {
        picture
    };
    let size = (picture.width() as f32, picture.height() as f32);
    let png = crate::picture::png(&picture).ok()?;
    Some((Arc::new(Image::from_bytes(ImageFormat::Png, png)), size))
}

/// Quantas imagens já foram lidas: quem guarda a tela pronta sabe que precisa refazer.
pub static READY: AtomicUsize = AtomicUsize::new(0);

/// Tira do texto o `![nome](caminho)` das imagens que aparecem logo abaixo dele.
pub fn without_pictures(text: String, cwd: &str) -> String {
    if !text.contains("![") {
        return text;
    }
    let (mut out, mut rest) = (String::new(), text.as_str());
    while let Some(at) = rest.find("![") {
        let (before, tag) = rest.split_at(at);
        out.push_str(before);
        let path = tag.find("](").and_then(|open| Some((open + 2, open + 2 + tag[open + 2..].find(')')?)));
        let shown = path.filter(|&(a, b)| !tag[..b].contains('\n') && !find(&tag[..=b], Path::new(cwd)).is_empty() && a < b);
        let end = shown.map_or(2, |(_, b)| b + 1);
        if shown.is_none() {
            out.push_str(&tag[..end]);
        }
        rest = &tag[end..];
    }
    out + rest
}

/// O texto cita imagens do computador? Vale depois de `render_media`, que as procura.
pub fn cites(text: &str, cwd: &str) -> bool {
    let found = FOUND.lock().unwrap_or_else(|e| e.into_inner());
    found.get(&(PathBuf::from(cwd), text.to_string())).is_some_and(|l| !l.is_empty())
}

type Loaded = Option<(Arc<Image>, (f32, f32))>;
/// texto e pasta -> imagens citadas; caminho -> imagem (`None` = carregando ou ilegível)
type Found = HashMap<(PathBuf, String), Vec<PathBuf>>;
static FOUND: LazyLock<Mutex<Found>> = LazyLock::new(Default::default);
static LOADED: LazyLock<Mutex<HashMap<PathBuf, Loaded>>> = LazyLock::new(Default::default);

/// Memória das imagens já abertas (sem compactação) que o GPUI guarda para desenhar.
const OPEN_BYTES: usize = 64 * 1024 * 1024;

/// As imagens abertas e quando cada uma foi desenhada. Ao passar do limite saem as mais antigas; o PNG
/// fica, então a imagem volta sem reler o arquivo, que pode nem existir mais.
#[derive(Default)]
struct Open {
    all: HashMap<PathBuf, (Arc<Image>, usize, Instant)>,
    /// já há uma limpeza marcada
    waiting: bool,
}
static OPEN: LazyLock<Mutex<Open>> = LazyLock::new(Default::default);

impl Open {
    fn bytes(&self) -> usize {
        self.all.values().map(|v| v.1).sum()
    }

    /// Uma imagem vai ser desenhada. Diz se é hora de marcar uma limpeza.
    fn touch(&mut self, path: &Path, image: &Arc<Image>, bytes: usize, now: Instant, limit: usize) -> bool {
        let new = self.all.insert(path.into(), (image.clone(), bytes, now)).is_none();
        new && !self.waiting && self.bytes() > limit && {
            self.waiting = true;
            true
        }
    }

    /// Tira as mais antigas, desenhadas antes de `since`, até caber no limite.
    fn trim(&mut self, since: Instant, limit: usize) -> Vec<Arc<Image>> {
        self.waiting = false;
        let mut old: Vec<_> = self.all.iter().filter(|(_, v)| v.2 < since).map(|(p, v)| (v.2, p.clone())).collect();
        old.sort();
        let (mut bytes, mut out) = (self.bytes(), vec![]);
        for (_, path) in old {
            if bytes <= limit {
                break;
            }
            if let Some((image, size, _)) = self.all.remove(&path) {
                bytes -= size;
                out.push(image);
            }
        }
        out
    }
}

/// Anota o uso de uma imagem e, passando do limite, solta as que saíram de vista.
fn keep_open(path: &Path, image: &Arc<Image>, bytes: usize, cx: &mut Context<MelvenApp>) {
    let now = Instant::now();
    if !OPEN.lock().unwrap_or_else(|e| e.into_inner()).touch(path, image, bytes, now, OPEN_BYTES) {
        return;
    }
    cx.spawn(async move |this, cx| {
        // espera a rolagem passar, e desenha de novo: o que está à vista é o que for usado depois disto
        cx.background_executor().timer(Duration::from_millis(700)).await;
        let since = Instant::now();
        let _ = this.update(cx, |_, cx| cx.notify());
        cx.background_executor().timer(Duration::from_millis(300)).await;
        let out = OPEN.lock().unwrap_or_else(|e| e.into_inner()).trim(since, OPEN_BYTES);
        cx.update(|cx| out.into_iter().for_each(|image| image.remove_asset(cx)));
    })
    .detach();
}

impl MelvenApp {
    pub(crate) fn render_media(&self, id: usize, text: &str, cwd: &str, tall: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let paths = FOUND
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry((cwd.into(), text.into()))
            .or_insert_with(|| find(text, Path::new(cwd)))
            .clone();
        Some(div().mt(px(8.)).child(self.render_pictures(id, paths, tall, cx)?).into_any_element())
    }

    /// Imagens do computador, uma embaixo da outra; um clique abre a original.
    pub(crate) fn render_pictures(&self, id: usize, paths: Vec<PathBuf>, tall: f32, cx: &mut Context<Self>) -> Option<Div> {
        let d = ds(cx);
        // numa coluna estreita, uma imagem larga encolhe em vez de sair cortada
        let mut row = div().v_flex().max_w_full().gap(px(8.));
        let mut any = false;
        for (n, path) in paths.into_iter().enumerate() {
            let mut loaded = LOADED.lock().unwrap_or_else(|e| e.into_inner());
            let Some(state) = loaded.get(&path) else {
                loaded.insert(path.clone(), None);
                cx.spawn(async move |this, cx| {
                    let file = path.clone();
                    let picture = smol::unblock(move || load(&file)).await;
                    LOADED.lock().unwrap_or_else(|e| e.into_inner()).insert(path, picture);
                    READY.fetch_add(1, Ordering::Relaxed);
                    let _ = this.update(cx, |this, cx| {
                        // a resposta cresceu: quem está no fim continua no fim
                        this.follow_end();
                        cx.notify();
                    });
                })
                .detach();
                continue;
            };
            let Some((picture, (w, h))) = state.clone() else { continue };
            drop(loaded);
            any = true;
            // medindo escondida: basta o tamanho, sem abrir a imagem
            let hidden = self.measuring.get();
            if !hidden {
                keep_open(&path, &picture, (w * h * 4.) as usize, cx);
            }
            let scale = (WIDE / w).min(tall / h).min(1.);
            row = row.child(
                div()
                    .id(("media", id * 100 + n))
                    // a altura sai desta largura: com `w_full` sobrava um vazio embaixo
                    .w(px(w * scale))
                    .max_w_full()
                    .aspect_ratio(w / h)
                    .rounded(px(12.))
                    .shadow(d.shadow_surface())
                    .cursor_pointer()
                    .on_click(move |_, _, cx| cx.open_with_system(&path))
                    .when(!hidden, |s| s.child(img(picture).size_full().rounded(px(12.)).object_fit(ObjectFit::Contain))),
            );
        }
        any.then_some(row)
    }
}

#[cfg(test)]
mod tests {
    use super::{Open, find, without_pictures};
    use gpui_kit::{Image, ImageFormat};
    use std::path::Path;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    #[test]
    fn old_pictures_leave_and_the_ones_in_view_stay() {
        let (mut open, start) = (Open::default(), Instant::now());
        let picture = |n: u8| Arc::new(Image::from_bytes(ImageFormat::Png, vec![n]));
        let at = |s: u64| start + Duration::from_secs(s);
        let mut asked = vec![];
        for n in 0..5u8 {
            asked.push(open.touch(Path::new(&n.to_string()), &picture(n), 10, at(n as u64), 30));
        }
        // passou do limite na quarta; a limpeza é marcada uma vez só
        assert_eq!(asked, [false, false, false, true, false]);
        // a mais antiga voltou à vista
        open.touch(Path::new("0"), &picture(0), 10, at(5), 30);
        assert_eq!(open.trim(at(4), 30).len(), 2);
        let mut left: Vec<_> = open.all.keys().map(|p| p.display().to_string()).collect();
        left.sort();
        assert_eq!(left, ["0", "3", "4"]);
        // todas à vista: ninguém sai, mesmo acima do limite
        assert!(open.trim(at(0), 5).is_empty());
        // e a próxima limpeza pode ser marcada
        assert!(open.touch(Path::new("9"), &picture(9), 10, at(6), 30));
    }

    #[test]
    fn a_shown_picture_leaves_the_text() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.png"), "").unwrap();
        let clean = |t: &str| without_pictures(t.into(), tmp.path().to_str().unwrap());
        assert_eq!(clean("Veja ![Grama 512 × 512](a.png) aqui."), "Veja  aqui.");
        assert_eq!(clean("![x](sumiu.png) ![y](a.png)"), "![x](sumiu.png) ");
        assert_eq!(clean("![aberto\nfim"), "![aberto\nfim");
    }

    #[test]
    fn finds_only_images_that_exist() {
        let tmp = tempfile::tempdir().unwrap();
        for name in ["a.png", "com espaço.jpg", "sub/b.webp", "c.JPG"] {
            let file = tmp.path().join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        }
        let full = tmp.path().join("a.png").display().to_string();
        let text = format!(
            "Veja `com espaço.jpg` e **sub/b.webp**.\n- ![x]({full}), de novo {full}\n(c.JPG) https://x.com/a.png sumiu.png a.pngx"
        );
        let names: Vec<_> =
            find(&text, tmp.path()).iter().map(|p| p.file_name().unwrap().to_str().unwrap().to_string()).collect();
        assert_eq!(names, ["com espaço.jpg", "b.webp", "a.png", "c.JPG"]);
    }
}
