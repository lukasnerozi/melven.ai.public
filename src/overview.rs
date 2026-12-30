//! O Overview: a página que cada pessoa monta pedindo cartões a um agente, numa conversa.
//! O agente devolve uma receita (`recipe`), pedida em `ask`; quem desenha é sempre o app (`draw`).
mod ask;
mod curve;
mod draw;
mod fit;
mod make;
mod quotes;
pub mod recipe;
pub mod sheet;

use crate::ds::{self, Variant, button, ds, icon};
use crate::store::{Store, fresh_id, now};
use crate::workspaces::home::headline;
use crate::MelvenApp;
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use make::Make;
use recipe::{Recipe, SIZES};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::time::{Duration, Instant};

const FILE: &str = "overview.json";
const GAP: f32 = 14.;
const NO_PDF: &str = "Only Claude reads PDFs here. Choose Claude, or attach a spreadsheet or a photo.";
/// Sugestões para quem ainda não tem nenhum cartão.
const IDEAS: [&str; 4] = ["Dollar, Bitcoin, PETR4 and VALE3 today", "How much of each agent I have used, and when it resets", "A savings goal", "My spending this month by category"];

/// Uma fala da conversa que fez o cartão.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Said {
    pub me: bool,
    pub text: String,
    /// o que foi anexado; o conteúdo só vai no pedido em que entrou
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Card {
    pub id: String,
    pub recipe: Recipe,
    #[serde(default)]
    pub talk: Vec<Said>,
    /// quem foi escolhido na janela ("claude opus"): é ele que pesquisa os preços na internet
    #[serde(default)]
    pub maker: String,
}

/// O uso de um agente: nome do prazo, porcentagem e quando zera.
type Usage = Vec<(String, f32, String)>;

#[derive(Default)]
pub struct Overview {
    /// a página está à vista (no lugar dos recentes)
    pub shown: bool,
    cards: Vec<Card>,
    make: Option<Make>,
    /// o que foi fechado sem salvar, para continuar depois
    kept: Option<Make>,
    /// a última janela, para a saída
    last: Option<Make>,
    input: Option<(Entity<TextareaState>, Subscription)>,
    /// quem monta, na lista de `ask::makers`
    maker: usize,
    makers: Vec<ask::Maker>,
    usage: RefCell<Option<(Instant, [Usage; 2])>>,
    ticking: bool,
    /// os preços a caminho, por `Asset::key`
    fetching: std::collections::HashSet<String>,
    /// o aviso de que um anexo não cabe inteiro
    short: Option<String>,
    /// a rolagem suave da página e a da prévia ou dos valores, na janela de criar
    wheel: crate::wheel::Wheel,
    side_wheel: crate::wheel::Wheel,
}

impl Overview {
    /// Os cartões guardados e, se o arquivo não pôde ser lido, o aviso. O arquivo com defeito fica guardado ao lado.
    pub fn load(store: &Store) -> (Self, Option<String>) {
        let path = store.dir().join(FILE);
        let (mut cards, mut bad) = (vec![], None);
        match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<Vec<Card>>(&bytes) {
                Ok(all) => cards = all,
                Err(_) => {
                    let aside = path.with_extension(format!("broken-{}.json", now() as u64));
                    let _ = std::fs::copy(&path, &aside);
                    bad = Some(format!("Couldn't read your Overview cards. The file was kept as {}", aside.display()));
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => bad = Some(format!("Couldn't read your Overview cards. {e}")),
        }
        // um cartão que esta versão não sabe desenhar não pode derrubar a página
        cards.iter_mut().for_each(|c| c.recipe.tidy());
        (Self { cards, ..Default::default() }, bad)
    }

    /// As imagens que as conversas dos cartões mostram.
    pub fn pictures(&self) -> std::collections::HashSet<std::path::PathBuf> {
        self.cards.iter().flat_map(|c| &c.talk).flat_map(|s| &s.files).map(Into::into).collect()
    }

    /// A janela de criar está aberta.
    pub fn making(&self) -> bool {
        self.make.is_some()
    }
}

fn maker_key(m: &ask::Maker) -> String {
    format!("{} {}", m.0, m.1).trim_end().into()
}

fn span(size: &str) -> usize {
    SIZES.iter().position(|s| *s == size).unwrap_or(0) + 1
}

/// "Monday, December 28".
fn today() -> String {
    static DAY: std::sync::Mutex<Option<(u64, String)>> = std::sync::Mutex::new(None);
    let mut day = DAY.lock().unwrap_or_else(|e| e.into_inner());
    // muda no máximo de hora em hora, qualquer que seja o fuso inteiro
    let hour = now() as u64 / 900;
    if day.as_ref().is_none_or(|d| d.0 != hour) {
        let out = std::process::Command::new("date").env("LC_ALL", "C").arg("+%A, %B %-d").output();
        *day = Some((hour, out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()));
    }
    day.as_ref().map(|d| d.1.clone()).unwrap_or_default()
}

impl MelvenApp {
    pub fn show_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_home(window, cx);
        self.overview.shown = true;
        if self.overview.makers.is_empty() {
            self.overview.makers = ask::makers();
        }
        if self.overview.input.is_none() {
            let input = cx.new(|cx| TextareaState::new(window, cx).placeholder("What do you want to see?").auto_grow(1, 5).submit_on_enter(true));
            let typing = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::PressEnter { shift: false, .. } => this.ask_card(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            });
            self.overview.input = Some((input, typing));
        }
        if self.overview.cards.is_empty()
            && let Some((input, _)) = &self.overview.input
        {
            input.clone().update(cx, |s, cx| s.focus(window, cx));
        }
        if self.uses_quota() {
            self.refresh_quota("gemini", cx);
        }
        // o tempo que falta e o uso andam sozinhos
        if !self.overview.ticking {
            self.overview.ticking = true;
            cx.spawn(async move |this, cx| {
                loop {
                    smol::Timer::after(Duration::from_secs(30)).await;
                    let on = this.update(cx, |this, cx| {
                        let on = this.at_overview();
                        if on {
                            if this.uses_quota() {
                                this.refresh_quota("gemini", cx);
                            }
                            cx.notify();
                        }
                        this.overview.ticking = on;
                        on
                    });
                    if !matches!(on, Ok(true)) {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.notify();
    }

    /// O campo à vista é o de pedir um cartão.
    pub fn asking_card(&self) -> bool {
        self.overview.making() || self.at_overview()
    }

    fn given(&self) -> &[std::path::PathBuf] {
        self.attached.get(crate::attach::CARD).map_or(&[], Vec::as_slice)
    }

    /// Vê se os anexos cabem inteiros no pedido.
    pub fn measure_given(&mut self, cx: &mut Context<Self>) {
        self.overview.short = None;
        let files = self.given().to_vec();
        if files.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let same = files.clone();
            let short = smol::unblock(move || sheet::gather(&files).ok().and_then(|g| g.short())).await;
            let _ = this.update(cx, |this, cx| {
                if this.given() == same {
                    this.overview.short = short;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn at_overview(&self) -> bool {
        self.overview.shown && self.current.is_none() && self.side.project.is_none() && self.workspace.is_none()
    }

    /// Algum cartão mostra o uso do Antigravity, que é preciso perguntar.
    fn uses_quota(&self) -> bool {
        let making = self.overview.make.as_ref().map(|m| &m.recipe);
        self.overview.cards.iter().map(|c| &c.recipe).chain(making).any(|r| r.blocks.iter().any(|b| b.kind == "usage" && b.agents.iter().any(|a| a == "gemini")))
    }

    /// O lugar na lista de quem um cartão guardou, se ainda estiver instalado. Os de antes da 0.79 ficam com o primeiro.
    fn maker_at(&self, kept: &str) -> Option<usize> {
        self.overview.makers.iter().position(|m| maker_key(m) == kept)
    }

    /// Quem pesquisa na internet para este cartão ou, sem ele, para o que está sendo feito: o escolhido na janela.
    fn searcher(&self, card: Option<&str>) -> Option<ask::Maker> {
        let at = card.map_or(self.overview.maker, |id| self.card_title(id).and_then(|c| self.maker_at(&c.maker)).unwrap_or(0));
        self.overview.makers.get(at).or(self.overview.makers.first()).copied()
    }

    /// Busca de novo os preços de um cartão da página ou, sem ele, do que está sendo feito.
    fn refresh_card(&mut self, card: Option<&str>, cx: &mut Context<Self>) {
        let recipe = match card {
            Some(id) => self.card_title(id).map(|c| c.recipe.clone()),
            None => self.overview.make.as_ref().map(|m| m.recipe.clone()),
        };
        if let Some(r) = recipe {
            let who = self.searcher(card);
            if who.is_none() && r.assets().any(|(a, _)| a.from == "web") {
                self.toasts.error("Install Claude, Codex or Antigravity to look up these prices on the web".to_string());
            }
            self.fetch_quotes(&r, who, cx);
        }
    }

    fn save_cards(&mut self) {
        if let Err(e) = self.store.write(FILE, &self.overview.cards) {
            self.toasts.error(format!("Couldn't save your Overview cards. {e}"));
        }
    }

    pub fn card_title(&self, id: &str) -> Option<&Card> {
        self.overview.cards.iter().find(|c| c.id == id)
    }

    pub fn move_card(&mut self, id: &str, by: isize, cx: &mut Context<Self>) {
        let all = &mut self.overview.cards;
        let Some(at) = all.iter().position(|c| c.id == id) else { return };
        let to = at as isize + by;
        if (0..all.len() as isize).contains(&to) {
            all.swap(at, to as usize);
            self.save_cards();
            cx.notify();
        }
    }

    /// O cartão pode ir para trás e para a frente?
    pub fn card_room(&self, id: &str) -> (bool, bool) {
        let all = &self.overview.cards;
        all.iter().position(|c| c.id == id).map_or((false, false), |i| (i > 0, i + 1 < all.len()))
    }

    pub fn delete_card(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(at) = self.overview.cards.iter().position(|c| c.id == id) else { return };
        let card = self.overview.cards.remove(at);
        self.save_cards();
        let text = format!("“{}” deleted", card.recipe.title);
        self.toast(crate::toast::Kind::Info, text, Some(crate::toast::Act::Card(at, Box::new(card))), cx);
    }

    pub fn undo_card(&mut self, at: usize, card: Card, cx: &mut Context<Self>) {
        let at = at.min(self.overview.cards.len());
        self.overview.cards.insert(at, card);
        self.save_cards();
        cx.notify();
    }

    /// O uso do Claude e do Codex, relido no máximo a cada 10 s.
    fn card_usage(&self, agent: &str) -> Usage {
        if agent == "gemini" {
            return self.quota.groups.first().map(|g| g.rows()).unwrap_or_default();
        }
        let mut known = self.overview.usage.borrow_mut();
        if known.as_ref().is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(10)) {
            *known = Some((Instant::now(), ["claude", "codex"].map(crate::settings::usage)));
        }
        known.as_ref().map(|(_, u)| u[usize::from(agent == "codex")].clone()).unwrap_or_default()
    }

    /// O campo de pedir, com quem monta e o botão de enviar.
    fn render_ask(&self, cx: &mut Context<Self>) -> Option<Div> {
        let d = ds(cx);
        let (input, _) = self.overview.input.as_ref()?;
        let empty = input.read(cx).value().trim().is_empty() && self.given().is_empty();
        let busy = self.overview.make.as_ref().is_some_and(|m| m.busy.is_some());
        let send = if busy {
            ds::send_button("card-stop", "stop", true, &d).on_click(cx.listener(|this, _, _, cx| this.stop_card(cx)))
        } else {
            ds::send_button("card-send", "send", !empty && !self.overview.makers.is_empty(), &d).on_click(cx.listener(|this, _, window, cx| this.ask_card(window, cx)))
        };
        let me = cx.weak_entity();
        let line = div()
                .h_flex()
                .items_end()
                .gap(px(8.))
                .child(self.render_attach_button(cx))
                .child(div().flex_1().min_w_0().py(px(6.)).child(Textarea::new(input).appearance(false).with_size(gpui_kit::component::Size::XSmall).px(px(0.)).py(px(0.)).text_size(px(14.)).line_height(px(20.))
                    .on_paste(move |item, _, cx| me.update(cx, |me, cx| me.paste_attachment(item, cx)).unwrap_or(false))))
                .child(send);
        let attached = self.render_attached(crate::attach::CARD, cx);
        // quem recebe o que está anexado, antes de enviar
        let note = attached.is_some().then(|| {
            let who = self.overview.makers.get(self.overview.maker).or(self.overview.makers.first());
            let (warn, text) = match who {
                Some(m) if m.0 != "claude" && self.given().iter().any(|p| sheet::is_pdf(p)) => (true, NO_PDF.to_string()),
                _ => (false, format!("{} will read what you attach.", who.map_or("The agent", |m| m.2))),
            };
            let short = self.overview.short.iter().filter(|_| !warn).map(|s| div().text_color(d.warning).child(s.clone()));
            div().v_flex().px(px(8.)).pb(px(8.)).text_size(px(12.)).line_height(px(16.)).text_color(if warn { d.warning } else { d.text_secondary }).child(text).children(short)
        });
        Some(div().v_flex().flex_none().p(px(8.)).rounded(px(14.)).bg(d.surface_raised).shadow(d.shadow_surface()).children(attached.map(|a| div().pt(px(6.)).child(a))).children(note).child(line))
    }

    /// Quem monta o cartão.
    fn render_maker(&self, cx: &mut Context<Self>) -> Div {
        let d = ds(cx);
        let all = self.overview.makers.clone();
        if all.is_empty() {
            return div().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child("Install Claude, Codex or Antigravity to make cards");
        }
        let names: Vec<&str> = all.iter().map(|m| m.2).collect();
        let look = move |i: usize| all.get(i).map(|m| ds::agent_logo(m.0, true, &d));
        self.select("card-maker", &names, self.overview.maker.min(names.len() - 1), look, |this, i, _, _| this.overview.maker = i, cx)
    }

    pub fn render_overview(&self, width: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        let head = div()
            .h_flex()
            .flex_none()
            .items_start()
            .gap(px(12.))
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(headline(format!("{}, {}", ds::greeting(now()), self.name), &d))
                    .child(div().truncate().text_size(px(13.)).line_height(px(20.)).text_color(d.text_secondary).child(today())),
            )
            .when(!self.overview.cards.is_empty(), |s| {
                s.child(button("new-card", "New card", Some("plus"), Variant::Primary, &d).on_click(cx.listener(|this, _, window, cx| this.new_card(window, cx))))
            });
        let page = crate::workspaces::home::page().gap(px(22.)).child(head);
        if self.overview.cards.is_empty() {
            return page.child(self.render_first(cx)).into_any_element();
        }
        let cols = if width < 700. { 2 } else { 3 };
        let one = (width - GAP * (cols - 1) as f32) / cols as f32;
        let sizes: Vec<usize> = self.overview.cards.iter().map(|c| span(&c.recipe.size)).collect();
        let mut grid = div().id("overview").v_flex().flex_1().min_h_0().overflow_y_scroll().px(px(12.)).pb(px(24.)).pt(px(2.));
        let cards = sizes.iter().enumerate().map(|(i, n)| {
            let n = (*n).min(cols);
            let wide = one * n as f32 + GAP * (n - 1) as f32;
            (n, self.render_card(i, wide, window, cx).min_h_full().into_any_element())
        });
        let cards = cards.collect();
        grid = grid.child(fit::Fit { cards, cols, one });
        // a rolagem suave cobre a área à vista, e não o conteúdo, que anda
        page.child(div().relative().v_flex().flex_1().min_h_0().mx(px(-12.)).child(self.overview.wheel.layer()).child(grid)).into_any_element()
    }

    fn render_card(&self, i: usize, wide: f32, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let d = ds(cx);
        let card = &self.overview.cards[i];
        let what = crate::sidebar::menu::What::Card(card.id.clone());
        let open = self.popup == crate::Popup::SideMenu && self.side.menu.as_ref().is_some_and(|m| m.is_on(&what));
        let group = SharedString::from(format!("card-{i}"));
        let w2 = what.clone();
        let dots = crate::sidebar::small_button(("card-menu", i).into(), "dots", &d)
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| this.open_side_menu(w2.clone(), false, e.position() + point(px(-12.), px(12.)), cx)));
        let id = card.id.clone();
        self.draw_card(("card", i).into(), &card.recipe, wide, Some(&card.id), window, cx)
            .group(group.clone())
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| this.open_side_menu(what.clone(), false, e.position, cx)))
            .children(self.render_status(Some(&card.id), &card.recipe, cx))
            .children(self.render_refresh(Some(&card.id), &card.recipe, cx).map(|b| div().absolute().right(px(38.)).top(px(15.)).child(b)))
            .child(div().absolute().right(px(10.)).top(px(15.)).when(!open, |s| s.opacity(0.).group_hover(group, |s| s.opacity(1.))).child(dots))
            .when(card.recipe.missing() > 0, |s| {
                let n = card.recipe.missing();
                s.child(
                    div()
                        .id(("card-missing", i))
                        .flex_none()
                        .cursor_pointer()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(d.text_secondary)
                        .hover(move |s| s.text_color(d.text_primary))
                        .child(if n == 1 { "Type 1 missing number".to_string() } else { format!("Type {n} missing numbers") })
                        .on_click(cx.listener(move |this, _, window, cx| this.edit_card(&id, true, window, cx))),
                )
            })
    }

    /// A página de quem ainda não tem cartões: só a pergunta.
    fn render_first(&self, cx: &mut Context<Self>) -> Div {
        let d = ds(cx);
        let hover = d.hover;
        // com a janela aberta o campo é o dela
        let ask = if self.overview.making() { None } else { self.render_ask(cx) };
        let maker = (!self.overview.making()).then(|| self.render_maker(cx));
        let ideas = IDEAS.iter().enumerate().map(|(i, idea)| {
            div()
                .id(("idea", i))
                .h_flex()
                .items_center()
                .gap(px(8.))
                .h(px(36.))
                .px(px(10.))
                .rounded(px(10.))
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .text_size(px(14.))
                .line_height(px(20.))
                .text_color(d.text_primary)
                .child(icon("plus", 14., d.icon_default))
                .child(*idea)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some((input, _)) = &this.overview.input {
                        input.clone().update(cx, |s, cx| {
                            s.set_value(*idea, window, cx);
                            s.focus(window, cx);
                        });
                    }
                }))
        });
        let area = div().v_flex().flex_1().min_h_0().items_center().justify_center().pb(px(80.));
        let area = area.child(
            div()
                .v_flex()
                .w_full()
                .max_w(px(560.))
                .gap(px(14.))
                .child(
                    div()
                        .v_flex()
                        .gap(px(4.))
                        .child(div().text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::MEDIUM).text_color(d.text_primary).child("Make this page yours"))
                        .child(div().text_size(px(14.)).line_height(px(20.)).text_color(d.text_secondary).child("Say what you want to see and an agent builds the card.")),
                )
                .children(ask)
                .child(div().v_flex().mx(px(-10.)).children(ideas))
                .children(maker),
        );
        if self.overview.making() { area } else { self.takes_files(area, cx) }
    }

    /// As teclas da página e da janela. Diz se a tecla já foi resolvida, para ninguém mais usá-la.
    pub fn overview_key(&mut self, key: &str, mods: Modifiers, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.overview.making() {
            if key == "escape" {
                if self.popup == crate::Popup::Attach {
                    self.popup = crate::Popup::None;
                } else if !self.selects.close() {
                    self.close_card(window, cx);
                }
                cx.notify();
                cx.stop_propagation();
            }
            return true;
        }
        if !self.at_overview() || self.popup != crate::Popup::None || self.home.asking() || self.searching(window, cx) || mods.modified() {
            return false;
        }
        let writing = self.overview.input.as_ref().is_some_and(|(i, _)| i.read(cx).focus_handle(cx).is_focused(window));
        match key {
            "escape" if self.selects.close() => cx.notify(),
            "n" if !writing && !self.overview.cards.is_empty() => {
                self.new_card(window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
        true
    }

    /// Guarda o cartão da janela: novo no fim, ou no lugar do que se mudou.
    fn keep_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = &self.overview.make else { return };
        if m.busy.is_some() || m.recipe.blocks.is_empty() {
            return;
        }
        if m.recipe.check().is_err() {
            return self.toast(crate::toast::Kind::Warning, "Every row needs its own name", None, cx);
        }
        let (recipe, talk) = (m.recipe.clone(), m.talk.clone());
        let maker = self.searcher(None).as_ref().map(maker_key).unwrap_or_default();
        match m.card.as_ref().and_then(|id| self.overview.cards.iter_mut().find(|c| c.id == *id)) {
            Some(c) => (c.recipe, c.talk, c.maker) = (recipe, talk, maker),
            None => self.overview.cards.push(Card { id: fresh_id("card"), recipe, talk, maker }),
        }
        self.save_cards();
        self.overview.last = self.overview.make.take();
        self.overview.kept = None;
        self.focus.focus(window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Card, FILE, Overview, Said, Store, recipe};

    #[test]
    fn a_broken_file_is_kept_aside() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::load(tmp.path().into()).unwrap();
        assert!(Overview::load(&store).1.is_none());
        let card = Card { id: "a".into(), recipe: recipe::tests::assets(), talk: vec![Said { me: true, text: "oi".into(), files: vec![] }], maker: "claude opus".into() };
        store.write(FILE, &vec![card]).unwrap();
        let (o, bad) = Overview::load(&store);
        assert!(bad.is_none() && o.cards[0].recipe.title == "Meus ativos");
        std::fs::write(tmp.path().join(FILE), "[{").unwrap();
        let (o, bad) = Overview::load(&store);
        assert!(o.cards.is_empty() && bad.is_some());
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains("broken")).count(), 1);
    }
}
