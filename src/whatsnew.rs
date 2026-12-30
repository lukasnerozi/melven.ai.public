//! O que mudou, numa janela que abre uma vez depois de atualizar, só com o que a pessoa ainda não viu.
//! O texto é `assets/release-notes.json`, o mesmo do site e da página de versões do GitHub, e vai dentro
//! do app: nada é buscado na internet. A última versão vista fica em `release-notes.json`, na pasta de dados.
use crate::ds::{self, Variant, button, ds};
use crate::{MelvenApp, Popup};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::*;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

const FILE: &str = "release-notes.json";
/// Todas as versões. Passa a ser a página do site quando ele estiver no ar.
const ALL: &str = "https://melven.vercel.app/release-notes";
/// Quantas linhas cabem em "Also new": o resto fica na página.
const LINES: usize = 5;
/// O app termina de abrir antes da janela.
const WAIT: Duration = Duration::from_millis(700);
const WIDE: f32 = 480.;
const TALL: f32 = 236.;

pub(crate) type Version = (u32, u32, u32);

#[derive(Deserialize)]
struct Note {
    version: String,
    date: String,
    title: String,
    text: String,
    #[serde(default)]
    photo: String,
    new: Vec<String>,
}

/// A mais nova primeiro.
static NOTES: LazyLock<Vec<Note>> = LazyLock::new(|| serde_json::from_str(include_str!("../assets/release-notes.json")).unwrap_or_default());

/// O nome da foto e ela nos dois temas, clara e escura.
type Photo = (&'static str, [Arc<Image>; 2]);

/// Só as das versões que podem abrir a janela: as antigas ficam no site.
static PHOTOS: LazyLock<Vec<Photo>> = LazyLock::new(|| {
    let made = |bytes: &[u8]| Arc::new(Image::from_bytes(ImageFormat::Webp, bytes.to_vec()));
    vec![("card", [made(include_bytes!("../assets/notes/card-light.webp")), made(include_bytes!("../assets/notes/card-dark.webp"))])]
});

#[derive(Serialize, Deserialize)]
struct Seen {
    seen: String,
}

pub(crate) fn version(text: &str) -> Option<Version> {
    let mut parts = text.split('.').map(|p| p.parse().ok());
    let all = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(all)
}

/// "2026-12-29" vira "December 29, 2026".
fn date(iso: &str) -> String {
    const MONTHS: [&str; 12] =
        ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let parts: Vec<usize> = iso.split('-').filter_map(|p| p.parse().ok()).collect();
    match parts[..] {
        [year, month @ 1..=12, day] => format!("{} {day}, {year}", MONTHS[month - 1]),
        _ => iso.into(),
    }
}

/// O que a janela mostra: a novidade principal e as outras linhas.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    version: String,
    date: String,
    title: String,
    text: String,
    photo: String,
    lines: Vec<String>,
}

/// `seen`: a última versão vista. `None`: já usava o Melven antes de ele guardar isso, e vê só a mais nova.
fn unseen(notes: &[Note], seen: Option<Version>, now: Version) -> Option<Shown> {
    // versão só com correções não abre janela
    let mut fresh = notes.iter().filter(|n| !n.new.is_empty() && version(&n.version).is_some_and(|v| v <= now && seen.is_none_or(|s| v > s)));
    let first = fresh.next()?;
    // quem pulou versões vê tudo numa janela só: das outras, a novidade principal de cada uma
    let older = fresh.filter(|_| seen.is_some()).map(|n| n.title.clone());
    let mut lines: Vec<String> = older.collect();
    lines.truncate(LINES - 1);
    let room = LINES - lines.len();
    lines.splice(0..0, first.new.iter().take(room).cloned());
    Some(Shown {
        version: first.version.clone(),
        date: date(&first.date),
        title: first.title.clone(),
        text: first.text.clone(),
        photo: first.photo.clone(),
        lines,
    })
}

pub(crate) fn now() -> Version {
    version(env!("CARGO_PKG_VERSION")).unwrap_or_default()
}

#[derive(Default)]
pub struct WhatsNew {
    shown: Option<Shown>,
    /// na tela agora; ao fechar, por qualquer caminho, fica marcado como visto
    open: bool,
    /// a foto ainda ocupa a placa de vídeo
    held: bool,
}

impl MelvenApp {
    /// Ao abrir o app: vê se há novidade para esta pessoa.
    pub fn offer_news(&mut self, cx: &mut Context<Self>) {
        let seen = std::fs::read(self.store.dir().join(FILE)).ok();
        let seen = seen.and_then(|b| serde_json::from_slice::<Seen>(&b).ok()).and_then(|s| version(&s.seen));
        // acabou de instalar: tudo é novo, não há o que contar
        let fresh = seen.is_none() && self.store.projects.is_empty() && self.store.chats.is_empty();
        self.whatsnew.shown = if fresh { None } else { unseen(&NOTES, seen, now()) };
        if self.whatsnew.shown.is_none() {
            // quem voltou para uma versão antiga continua com a mais nova já vista
            if seen.is_none_or(|s| s < now()) {
                self.news_seen();
            }
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WAIT).await;
            let _ = this.update(cx, |me, cx| {
                // no meio de outra coisa, fica para a próxima vez que o app abrir
                let busy = me.popup != Popup::None || me.home.asking() || !me.voices.is_empty() || me.dialling.is_some();
                if !busy && me.input.read(cx).value().is_empty() {
                    me.whatsnew.open = true;
                    me.popup = Popup::WhatsNew;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Pedida pela pessoa, no About: a mais nova, mesmo já vista.
    pub fn show_news(&mut self, cx: &mut Context<Self>) {
        self.whatsnew.shown = unseen(&NOTES, None, now());
        if self.whatsnew.shown.is_some() {
            self.whatsnew.open = true;
            self.popup = Popup::WhatsNew;
        }
        cx.notify();
    }

    fn news_seen(&mut self) {
        if let Err(e) = self.store.write(FILE, &Seen { seen: env!("CARGO_PKG_VERSION").into() }) {
            self.toasts.error(format!("Couldn't save the release notes as seen. {e}"));
        }
    }

    pub fn render_whatsnew(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.popup == Popup::WhatsNew;
        if self.whatsnew.open && !open {
            self.whatsnew.open = false;
            self.news_seen();
        }
        let Some(fade) = self.fx.show("whatsnew", open, 130) else {
            if std::mem::take(&mut self.whatsnew.held) {
                for photo in PHOTOS.iter().flat_map(|(_, pair)| pair) {
                    photo.clone().remove_asset(cx);
                }
            }
            return None;
        };
        let lift = self.fx.show("whatsnew-card", open, 200).unwrap_or(0.);
        let shown = self.whatsnew.shown.clone()?;
        let _shade = ds::faded(fade);
        let d = ds(cx);
        let close = |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
            this.popup = Popup::None;
            cx.notify();
        };
        let photo = PHOTOS.iter().find(|(name, _)| *name == shown.photo).map(|(_, pair)| pair[d.dark as usize].clone());
        self.whatsnew.held |= photo.is_some();
        let bare = photo.is_none();
        let list = shown.lines.iter().map(|line| {
            div()
                .h_flex()
                .items_start()
                .gap(px(8.))
                .mt(px(6.))
                .text_size(px(14.))
                .line_height(px(20.))
                .text_color(d.text_on_muted)
                .child(div().flex_none().size(px(4.)).mt(px(8.)).rounded_full().bg(d.text_secondary))
                .child(div().flex_1().min_w_0().child(line.clone()))
        });
        let content = div()
            .relative()
            .v_flex()
            .flex_none()
            .children(photo.map(|p| {
                div().relative().flex_none().w_full().h(px(TALL)).child(img(p).size_full().rounded_t(px(16.)).object_fit(ObjectFit::Cover))
            }))
            .child(
                div()
                    .absolute()
                    .top(px(12.))
                    .right(px(12.))
                    .rounded(px(8.))
                    .when(!bare, |s| s.bg(d.surface))
                    .child(ds::icon_button("whatsnew-close", "close", false, &d).on_click(cx.listener(close))),
            )
            .child(
                div()
                    .v_flex()
                    .pt(px(20.))
                    .px(px(24.))
                    .pb(px(24.))
                    .child(div().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(format!("Melven {} · {}", shown.version, shown.date)))
                    .child(div().mt(px(4.)).text_size(px(20.)).line_height(px(28.)).font_weight(FontWeight::MEDIUM).text_color(d.text_strong).child(shown.title))
                    .child(div().mt(px(6.)).text_size(px(14.)).line_height(px(20.)).text_color(d.text_on_muted).child(shown.text))
                    .child(div().mt(px(20.)).mb(px(2.)).text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).text_color(d.text_strong).child("Also new"))
                    .children(list)
                    .child(
                        div()
                            .h_flex()
                            .justify_between()
                            .mt(px(24.))
                            .child(button("whatsnew-all", "All release notes", Some("globe"), Variant::Ghost, &d).ml(px(-8.)).on_click(|_, _, cx| cx.open_url(ALL)))
                            .child(button("whatsnew-ok", "Got it", None, Variant::Primary, &d).on_click(cx.listener(close))),
                    ),
            );
        Some(crate::dialog_bare(WIDE, content, cx.listener(close), (fade, lift), &d))
    }
}

#[cfg(test)]
mod tests {
    use super::{LINES, NOTES, Note, PHOTOS, TALL, WIDE, date, now, unseen, version};

    fn note(version: &str, new: usize) -> Note {
        let new = (0..new).map(|i| format!("{version} line {i}")).collect();
        Note { version: version.into(), date: "2026-01-02".into(), title: format!("Title {version}"), text: String::new(), photo: String::new(), new }
    }

    #[test]
    fn only_what_is_new_in_a_single_window() {
        let notes = [note("0.10.0", 7), note("0.9.1", 0), note("0.9.0", 2), note("0.8.0", 1)];
        let see = |seen, now| unseen(&notes, seen, now);
        let one = see(Some((0, 9, 0)), (0, 10, 0)).unwrap();
        assert_eq!((one.version.as_str(), one.lines.len(), one.date.as_str()), ("0.10.0", LINES, "January 2, 2026"));
        // já viu, ou voltou para uma versão antiga
        assert_eq!(see(Some((0, 10, 0)), (0, 10, 0)), None);
        assert_eq!(see(Some((0, 10, 0)), (0, 9, 1)), None);
        // só correções: não incomoda
        assert_eq!(see(Some((0, 9, 0)), (0, 9, 1)), None);
        // pulou versões: uma janela, e a novidade de cada uma das outras
        let many = see(Some((0, 7, 0)), (0, 10, 3)).unwrap();
        assert_eq!(many.lines, ["0.10.0 line 0", "0.10.0 line 1", "0.10.0 line 2", "Title 0.9.0", "Title 0.8.0"]);
        // sem registro: só a mais nova, e nunca uma que ainda não está instalada
        let first = see(None, (0, 9, 5)).unwrap();
        assert_eq!((first.version.as_str(), first.lines.len()), ("0.9.0", 2));
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(version("0.10.0") > version("0.9.9"));
        for bad in ["", "1", "1.2", "1.2.x", "1.2.3.4"] {
            assert_eq!(version(bad), None);
        }
    }

    #[test]
    fn the_notes_in_the_app_are_whole() {
        assert!(!NOTES.is_empty());
        let versions: Vec<_> = NOTES.iter().map(|n| version(&n.version).unwrap()).collect();
        assert!(versions.windows(2).all(|w| w[0] > w[1]), "a mais nova vem primeiro");
        assert!(versions[0] <= now(), "nota de uma versão que ainda não existe");
        assert!(NOTES.iter().all(|n| date(&n.date) != n.date && !n.title.is_empty()));
        let first = NOTES.iter().find(|n| !n.new.is_empty()).unwrap();
        let (_, pair) = PHOTOS.iter().find(|(name, _)| *name == first.photo).expect("a foto da mais nova vai no app");
        for photo in pair {
            let made = image::load_from_memory(photo.bytes()).unwrap();
            assert!((made.width() as f32 / made.height() as f32 - WIDE / TALL).abs() < 0.02);
        }
    }
}
