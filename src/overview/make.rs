//! A janela de criar e mudar um cartão: a conversa de um lado; do outro, a prévia e os números.
use super::recipe::{Recipe, SIZES, typed};
use super::{NO_PDF, Said, ask, quotes, sheet, span};
use crate::MelvenApp;
use crate::reveal::Reveal;
use crate::ds::{self, Ds, Variant, button, ds, icon_button};
use gpui_kit::component::StyledExt;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

const WIDE: f32 = 980.;
const TALL: f32 = 620.;
const SIDE: f32 = 380.;
/// Onde começam os números dos anexos da conversa, longe dos do chat.
const SENT: usize = 9_000_000;

/// Uma casa da tabela: (tabela, linha, coluna) e o campo dela.
struct Cell {
    at: (usize, usize, usize),
    field: Entity<InputState>,
    _typing: Subscription,
}

#[derive(Default)]
pub struct Make {
    /// o cartão que está sendo mudado; sem ele, é um novo
    pub card: Option<String>,
    pub recipe: Recipe,
    pub talk: Vec<Said>,
    /// o agente está montando; ligar para tudo
    pub busy: Option<Arc<AtomicBool>>,
    /// a aba dos números
    values: bool,
    cells: Vec<Cell>,
    dirty: bool,
    /// o campo da chave da brapi, quando alguma ação precisa dela
    key: Option<(Entity<InputState>, Subscription)>,
    scroll: ScrollHandle,
    /// a rolagem suave da conversa; no infinito, acompanha o fim
    glide: ds::Glide,
    /// a última resposta, que entra palavra por palavra
    reveal: RefCell<Option<Reveal>>,
    /// quando o pedido saiu
    asked: Option<Instant>,
}

impl Make {
    fn of(card: Option<String>, recipe: Recipe, talk: Vec<Said>, dirty: bool) -> Self {
        let mut m = Self::default();
        (m.card, m.recipe, m.talk, m.dirty) = (card, recipe, talk, dirty);
        m
    }

    fn empty(&self) -> bool {
        self.recipe.blocks.is_empty()
    }
}

impl Drop for Make {
    fn drop(&mut self) {
        if let Some(stop) = &self.busy {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

fn tab(id: &'static str, text: &'static str, on: bool, d: &Ds) -> Stateful<Div> {
    let strong = d.text_primary;
    div()
        .id(id)
        .px(px(10.))
        .h(px(24.))
        .flex()
        .items_center()
        .rounded(px(7.))
        .text_size(px(12.))
        .line_height(px(16.))
        .cursor_pointer()
        .map(|s| if on { s.bg(d.surface_raised).text_color(d.text_strong).shadow(d.shadow_line()) } else { s.text_color(d.text_secondary).hover(move |s| s.text_color(strong)) })
        .child(text)
}

/// O fim da conversa, em cima ou embaixo.
fn edge(angle: f32, d: &Ds) -> Div {
    let back = d.surface;
    div().absolute().left_0().right_0().h(px(18.)).bg(linear_gradient(angle, linear_color_stop(back, 0.), linear_color_stop(back.opacity(0.), 1.)))
}

fn tabs(d: &Ds) -> Div {
    div().h_flex().flex_none().gap(px(2.)).p(px(2.)).rounded(px(9.)).bg(d.surface_muted)
}

impl MelvenApp {
    pub fn new_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_make(None, false, window, cx);
    }

    pub fn edit_card(&mut self, id: &str, values: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open_make(Some(id.into()), values, window, cx);
    }

    fn open_make(&mut self, card: Option<String>, values: bool, window: &mut Window, cx: &mut Context<Self>) {
        let kept = self.overview.kept.take().filter(|k| k.card == card);
        let mut make = kept.unwrap_or_else(|| {
            let old = card.as_deref().and_then(|id| self.card_title(id));
            let (recipe, talk) = old.map(|c| (c.recipe.clone(), c.talk.clone())).unwrap_or_default();
            Make::of(card, recipe, talk, false)
        });
        // volta a quem cuida deste cartão
        if let Some(c) = make.card.as_deref().and_then(|id| self.card_title(id)) {
            self.overview.maker = self.maker_at(&c.maker).unwrap_or(0);
        }
        make.values = values && !make.recipe.tables.is_empty();
        // já abre no fim, sem deslizar até lá
        make.scroll.scroll_to_bottom();
        make.glide.to.set(f32::INFINITY);
        self.overview.make = Some(make);
        self.make_cells(window, cx);
        self.focus_ask(window, cx);
        cx.notify();
    }

    pub(crate) fn focus_ask(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((input, _)) = &self.overview.input {
            let changing = self.overview.make.as_ref().is_some_and(|m| !m.empty());
            input.clone().update(cx, |s, cx| {
                s.set_placeholder(if changing { "Ask for a change" } else { "What do you want to see?" }, window, cx);
                s.focus(window, cx)
            });
        }
    }

    /// Fecha sem salvar. O que mudou fica guardado até a janela abrir de novo.
    pub(super) fn close_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_card(cx);
        self.forget_given();
        if let Some(m) = self.overview.make.take() {
            if m.dirty {
                self.overview.kept = Some(Make::of(m.card.clone(), m.recipe.clone(), m.talk.clone(), true));
            }
            self.overview.last = Some(m);
        }
        self.focus_ask(window, cx);
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Os anexos que não foram enviados saem do campo com a conversa.
    fn forget_given(&mut self) {
        self.attached.remove(crate::attach::CARD);
        self.prune_thumbs();
        self.overview.short = None;
        if self.popup == crate::Popup::Attach {
            self.popup = crate::Popup::None;
        }
    }

    fn start_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_card(cx);
        self.forget_given();
        self.overview.make = Some(Make::default());
        self.focus_ask(window, cx);
        cx.notify();
    }

    pub(super) fn stop_card(&mut self, cx: &mut Context<Self>) {
        if let Some(stop) = self.overview.make.as_mut().and_then(|m| m.busy.take()) {
            stop.store(true, Ordering::Relaxed);
            cx.notify();
        }
    }

    /// Manda o que está escrito ao agente escolhido.
    pub(super) fn ask_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((input, _)) = &self.overview.input else { return };
        let input = input.clone();
        let mut text = input.read(cx).value().trim().to_string();
        let mut files = self.given().to_vec();
        // só o caminho de um arquivo, escrito à mão, também é um anexo
        let typed = sheet::paths(&text);
        if !typed.is_empty() {
            text.clear();
            files.extend(typed.into_iter().filter(|p| !files.contains(p)).collect::<Vec<_>>());
        }
        let maker = self.overview.makers.get(self.overview.maker).or(self.overview.makers.first()).copied();
        let Some((agent, model, _)) = maker.filter(|_| !text.is_empty() || !files.is_empty()) else { return };
        if agent != "claude" && files.iter().any(|p| sheet::is_pdf(p)) {
            return self.toast(crate::toast::Kind::Warning, NO_PDF, None, cx);
        }
        if self.overview.make.is_none() {
            // da página vazia, um pedido novo; o que ficou sem salvar continua dali
            self.open_make(None, false, window, cx);
        }
        let Some(m) = &mut self.overview.make else { return };
        if m.busy.is_some() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        m.busy = Some(stop.clone());
        // o que ele devolver toma o lugar das tabelas: até lá, ninguém digita nelas
        m.values = false;
        m.dirty = true;
        m.talk.push(Said { me: true, text, files: files.iter().map(|p| p.display().to_string()).collect() });
        m.asked = Some(Instant::now());
        *m.reveal.borrow_mut() = None;
        m.glide.to.set(f32::INFINITY);
        input.update(cx, |s, cx| s.set_value("", window, cx));
        let (talk, now) = (m.talk.clone(), (!m.empty()).then(|| m.recipe.clone()));
        let mine = stop.clone();
        let task = cx.background_spawn(async move {
            let given = sheet::gather(&files)?;
            ask::ask(agent, model, &talk, now.as_ref(), &given, &stop)
        });
        self.forget_given();
        cx.spawn_in(window, async move |this, cx| {
            let got = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // parado, ou de uma janela que já fechou
                let Some(m) = this.overview.make.as_mut().filter(|m| m.busy.as_ref().is_some_and(|b| Arc::ptr_eq(b, &mine))) else { return };
                m.busy = None;
                let text = match got {
                    Ok(made) => {
                        if let Some(r) = made.recipe {
                            m.recipe = r;
                        }
                        made.reply
                    }
                    Err(e) => e,
                };
                m.talk.push(Said { me: false, text, files: vec![] });
                *m.reveal.borrow_mut() = Some(Reveal::new(0));
                let new = m.recipe.clone();
                this.make_cells(window, cx);
                this.focus_ask(window, cx);
                // os que usam o plano da pessoa só com um clique
                this.fetch_quotes(&new, None, cx);
                if this.uses_quota() {
                    this.refresh_quota("gemini", cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Um campo para cada casa que a pessoa pode escrever.
    fn make_cells(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = &self.overview.make else { return };
        let mut spots = vec![];
        for (t, table) in m.recipe.tables.iter().enumerate() {
            for r in 0..table.rows.len() {
                spots.extend((0..table.columns.len()).filter(|c| !table.fills(r, *c) && table.columns[*c].formula.trim().is_empty()).map(|c| ((t, r, c), table.text(r, c).to_string())));
            }
        }
        let cells = spots
            .into_iter()
            .map(|(at, text)| {
                let field = cx.new(|cx| InputState::new(window, cx).default_value(text).placeholder(if at.2 == 0 { "Name" } else { "0" }));
                let typing = cx.subscribe_in(&field, window, move |this, field, e: &InputEvent, _, cx| {
                    if matches!(e, InputEvent::Change) {
                        let text = field.read(cx).value().to_string();
                        this.type_cell(at, &text);
                        cx.notify();
                    }
                });
                Cell { at, field, _typing: typing }
            })
            .collect();
        let keyed = m.recipe.assets().any(|(a, _)| quotes::needs_key(a));
        let key = keyed.then(|| {
            let saved = self.brapi_key().is_some();
            let field = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(if saved { "Saved. Paste another to replace it" } else { "Paste your key" }));
            let typing = cx.subscribe_in(&field, window, |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::PressEnter { .. } => this.save_key(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            });
            (field, typing)
        });
        if let Some(m) = &mut self.overview.make {
            m.cells = cells;
            m.key = key;
        }
    }

    /// Leva ao campo da chave da brapi, na aba dos números.
    pub(super) fn ask_key(&mut self, card: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = card {
            self.edit_card(id, true, window, cx);
        }
        let Some(m) = self.overview.make.as_mut().filter(|m| m.busy.is_none()) else { return };
        m.values = true;
        if let Some((field, _)) = &m.key {
            field.clone().update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    fn save_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((field, _)) = self.overview.make.as_ref().and_then(|m| m.key.as_ref()) else { return };
        let field = field.clone();
        let text = field.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.keep_brapi_key(&text, cx);
        if self.brapi_key().as_deref() == Some(text.as_str()) {
            field.update(cx, |s, cx| {
                s.set_value("", window, cx);
                s.set_placeholder("Saved. Paste another to replace it", window, cx);
            });
            // vale também para os cartões que já estão na página
            let all: Vec<Recipe> = self.overview.cards.iter().map(|c| c.recipe.clone()).chain(self.overview.make.as_ref().map(|m| m.recipe.clone())).collect();
            for r in all.iter().filter(|r| r.assets().any(|(a, _)| quotes::needs_key(a))) {
                self.fetch_quotes(r, None, cx);
            }
        }
    }

    fn type_cell(&mut self, (t, r, c): (usize, usize, usize), text: &str) {
        let Some(m) = &mut self.overview.make else { return };
        m.dirty = true;
        if c == 0 { m.recipe.rename_row(t, r, text) } else { m.recipe.set(t, r, c, typed(text)) }
    }

    fn add_row(&mut self, t: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = &mut self.overview.make else { return };
        let Some(table) = m.recipe.tables.get_mut(t).filter(|t| t.rows.len() < 200) else { return };
        table.rows.push(vec![String::new(); table.columns.len()]);
        let at = (t, table.rows.len() - 1, 0);
        m.dirty = true;
        self.make_cells(window, cx);
        if let Some(c) = self.overview.make.as_ref().and_then(|m| m.cells.iter().find(|c| c.at == at)) {
            c.field.clone().update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    fn drop_row(&mut self, t: usize, r: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = &mut self.overview.make else { return };
        if m.recipe.needs_row(t, r) {
            return self.toast(crate::toast::Kind::Warning, "The card uses this row. Ask for a change to take it out.", None, cx);
        }
        m.recipe.tables[t].drop_row(r);
        m.dirty = true;
        self.make_cells(window, cx);
        cx.notify();
    }

    pub fn render_make(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.overview.make.is_some();
        let fade = self.fx.show("make", open, 130)?;
        let lift = self.fx.show("make-card", open, 200).unwrap_or(0.);
        let m = self.overview.make.as_ref().or(self.overview.last.as_ref())?;
        let d = ds(cx);
        let _shade = ds::faded(fade);
        let view = ds::inside(window);
        let tall = (view.1 - 80.).min(TALL);
        let wide = (view.0 - 32.).min(WIDE);
        let content = div()
            .h_flex()
            .items_stretch()
            .h(px(tall))
            .child(self.render_talk(m, cx))
            .child(self.render_stage(m, wide - SIDE, window, cx));
        let content = self
            .takes_files(content, cx)
            // o clique fora fecha o menu do "+"
            .when(self.popup == crate::Popup::Attach, |s| {
                let shut = cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.popup = crate::Popup::None;
                    cx.notify();
                });
                s.child(deferred(div().id("card-shut").absolute().inset_0().occlude().on_click(shut)).with_priority(2))
            });
        // o clique fora não fecha: seria fácil perder a conversa
        Some(crate::dialog_bare(wide, content, |_, _, _| {}, (fade, lift), &d))
    }

    /// A rodinha na conversa da janela, com o mesmo deslize do chat.
    fn wheel_talk(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let Some(m) = &self.overview.make else { return };
        let max = f32::from(m.scroll.max_offset().y).abs();
        let delta = f32::from(event.delta.pixel_delta(px(ds::WHEEL_LINE)).y);
        if delta == 0. {
            return;
        }
        let to = (m.glide.to.get().min(max) - delta).clamp(0., max);
        if event.delta.precise() {
            // touchpad: já vem contínuo, acompanha o dedo
            m.glide.jump(to);
            m.scroll.set_offset(point(px(0.), px(-to)));
        }
        m.glide.to.set(if to >= max - 1. { f32::INFINITY } else { to });
        cx.stop_propagation();
        cx.notify();
    }

    fn render_talk(&self, m: &Make, cx: &mut Context<Self>) -> Div {
        m.glide.follow(&m.scroll, &self.fx);
        let d = ds(cx);
        let logo = self.overview.makers.get(self.overview.maker).map_or("claude", |k| k.0);
        let mut list = div().id("card-lines").v_flex().w_full().gap(px(14.)).pt(px(18.)).pb(px(18.)).on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| this.wheel_talk(e, cx)));
        if m.talk.is_empty() {
            list = list.child(
                div().text_size(px(14.)).line_height(px(20.)).text_color(d.text_secondary).child("Say what you want to see: a goal, your spending, what your agents are doing."),
            );
        }
        for (i, s) in m.talk.iter().enumerate() {
            let text = div().text_size(px(14.)).line_height(px(20.)).text_color(d.text_primary);
            let mut reveal = m.reveal.borrow_mut();
            let text = match reveal.as_mut().filter(|_| !s.me && i + 1 == m.talk.len()) {
                Some(r) => {
                    let (shown, done) = r.visible(&s.text, Instant::now());
                    if !done {
                        self.fx.keep_going();
                    }
                    // a quebra na frente dá ao fade um texto para continuar
                    text.child(crate::media::markdown(("card-md", i), format!("\n{shown}"), cx).stream_fade(true))
                }
                None if s.me => text.child(s.text.clone()),
                None => text.child(crate::media::markdown(("card-md", i), s.text.clone(), cx)),
            };
            if !s.files.is_empty() {
                list = list.child(self.render_sent(SENT + i, &s.files, 140., cx).w_full().flex_none());
            }
            if s.me && s.text.is_empty() {
                continue;
            }
            list = list.child(if s.me {
                div().h_flex().flex_none().justify_end().child(text.max_w(px(290.)).px(px(13.)).py(px(8.)).rounded(px(14.)).bg(d.surface_muted))
            } else {
                div().flex_none().child(text)
            });
        }
        if m.busy.is_some() {
            list = list.child(
                div()
                    .h_flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .child(ds::agent_logo(logo, true, &d))
                    .child(
                        div()
                            .h_flex()
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .text_color(d.text_secondary)
                            .child(crate::steps::shimmer("card-shimmer", "Building the card", &d))
                            .children(m.asked.map(|t| format!(" · {}", crate::steps::time(t.elapsed().as_secs())))),
                    ),
            );
        }
        let again = m.card.is_none() && !m.talk.is_empty();
        div()
            .v_flex()
            .flex_none()
            .w(px(SIDE))
            .p(px(20.))
            .border_r_1()
            .border_color(d.divider)
            .child(
                div()
                    .h_flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .child(div().flex_1().text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::MEDIUM).text_color(d.text_strong).child(if m.card.is_some() { "Edit card" } else { "New card" }))
                    .when(again, |s| {
                        let el = icon_button("card-again", "reload", false, &d).on_click(cx.listener(|this, _, window, cx| {
                            this.tip_over = None;
                            this.start_over(window, cx)
                        }));
                        s.child(self.tip(el, "card-again", "Start over", ds::Side::Bottom, cx))
                    })
                    .child(self.render_maker(cx).w(px(172.))),
            )
            .child(
                div()
                    .relative()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(div().id("card-talk").flex_1().min_h_0().overflow_y_scroll().track_scroll(&m.scroll).child(list))
                    // o texto some na cor do fundo antes de encostar no título e no campo
                    .child(edge(180., &d).top_0())
                    .child(edge(0., &d).bottom_0()),
            )
            .children(self.render_ask(cx))
    }

    fn render_stage(&self, m: &Make, wide: f32, window: &Window, cx: &mut Context<Self>) -> Div {
        let d = ds(cx);
        let has = !m.empty();
        let views = tabs(&d)
            .child(tab("card-view", "Preview", !m.values, &d).on_click(cx.listener(|this, _, _, cx| {
                if let Some(m) = &mut this.overview.make {
                    m.values = false;
                }
                cx.notify();
            })))
            .child(tab("card-values", "Values", m.values, &d).on_click(cx.listener(|this, _, _, cx| {
                if let Some(m) = this.overview.make.as_mut().filter(|m| m.busy.is_none()) {
                    m.values = true;
                }
                cx.notify();
            })));
        let sizes = tabs(&d).children(SIZES.iter().zip(["card-small", "card-medium", "card-large"]).zip(["Small", "Medium", "Large"]).map(|((size, id), name)| {
            tab(id, name, m.recipe.size == *size, &d).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(m) = this.overview.make.as_mut().filter(|m| m.busy.is_none()) {
                    (m.recipe.size, m.dirty) = (size.to_string(), true);
                }
                cx.notify();
            }))
        }));
        let head = div()
            .h_flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .p(px(16.))
            .when(has && !m.recipe.tables.is_empty(), |s| s.child(views))
            .when(has && !m.values, |s| s.child(sizes))
            .child(div().flex_1())
            .child(icon_button("card-close", "close", false, &d).on_click(cx.listener(|this, _, window, cx| this.close_card(window, cx))));
        let body = if !has {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(14.))
                .text_color(d.text_secondary)
                .child(if m.busy.is_some() { "" } else { "The card shows up here" })
                .into_any_element()
        } else if m.values {
            self.render_values(m, window, cx).into_any_element()
        } else {
            let room = wide - 48.;
            // do tamanho que terá na página, até onde cabe
            let real: f32 = [310., 634., 958.][span(&m.recipe.size) - 1];
            div()
                .id("card-stage")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    div()
                        .min_h_full()
                        .p(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            self.draw_card("card-preview".into(), &m.recipe, real.min(room), None, window, cx)
                                .children(self.render_status(None, &m.recipe, cx))
                                .children(self.render_refresh(None, &m.recipe, cx).filter(|_| m.busy.is_none()).map(|b| div().absolute().right(px(10.)).top(px(15.)).child(b)))
                                .when(m.busy.is_some(), |s| s.opacity(0.5)),
                        ),
                )
                .into_any_element()
        };
        let missing = m.recipe.missing();
        let note = match missing {
            _ if m.values => "Numbers you type here don't go to the agent. Row names do.".to_string(),
            0 => String::new(),
            1 => "1 number is missing. Type it in Values.".into(),
            n => format!("{n} numbers are missing. Type them in Values."),
        };
        let save = button("card-save", if m.card.is_some() { "Save" } else { "Add card" }, None, Variant::Primary, &d);
        let ready = has && m.busy.is_none();
        div()
            .v_flex()
            .flex_1()
            .min_w_0()
            // os cantos da janela
            .rounded_r(px(16.))
            .bg(d.surface_side)
            .child(head)
            .child(div().relative().v_flex().flex_1().min_h_0().child(self.overview.side_wheel.layer()).child(body))
            .when(has, |s| {
                s.child(
                    div()
                        .h_flex()
                        .flex_none()
                        .items_center()
                        .gap(px(12.))
                        .p(px(16.))
                        .child(div().flex_1().min_w_0().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(note))
                        .child(if ready { save.on_click(cx.listener(|this, _, window, cx| this.keep_card(window, cx))) } else { save.opacity(0.4).cursor_default() }),
                )
            })
    }

    /// As tabelas do cartão, para digitar.
    fn render_values(&self, m: &Make, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let d = ds(cx);
        let mut all = div().id("card-tables").v_flex().flex_1().min_h_0().gap(px(24.)).px(px(24.)).py(px(8.)).overflow_y_scroll();
        for (t, table) in m.recipe.tables.iter().enumerate() {
            let head = div().h_flex().gap(px(8.)).pb(px(6.)).children(table.columns.iter().map(|c| {
                let unit = if c.unit.is_empty() { c.label.clone() } else { format!("{} ({})", c.label, c.unit) };
                div().flex_1().min_w_0().truncate().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(unit)
            }));
            let mut rows = div().v_flex().gap(px(6.));
            for r in 0..table.rows.len() {
                let mut line = div().h_flex().items_center().gap(px(8.));
                for (c, col) in table.columns.iter().enumerate() {
                    let cell = m.cells.iter().find(|x| x.at == (t, r, c));
                    line = line.child(match cell {
                        Some(cell) => div()
                            .flex_1()
                            .min_w_0()
                            .h(px(32.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .rounded(px(10.))
                            .bg(d.surface)
                            .shadow(d.shadow_surface())
                            .child(Input::new(&cell.field).appearance(false).w_full().h(px(20.)).p_0().text_size(px(14.))),
                        // uma conta: só se lê
                        None => div().flex_1().min_w_0().truncate().px(px(10.)).text_size(px(14.)).line_height(px(20.)).text_color(d.text_secondary).child(
                            table.cell(r, c).map_or("—".into(), |v| super::recipe::show(v, &col.unit)),
                        ),
                    });
                }
                rows = rows.child(line.child(icon_button(SharedString::from(format!("row-{t}-{r}")), "close", true, &d).on_click(cx.listener(move |this, _, window, cx| this.drop_row(t, r, window, cx)))));
            }
            all = all.child(
                div()
                    .v_flex()
                    .flex_none()
                    .when(m.recipe.tables.len() > 1, |s| s.child(div().pb(px(10.)).text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).text_color(d.text_primary).child(table.label.clone())))
                    .child(head.pr(px(32.)))
                    .child(rows)
                    .child(
                        div().h_flex().pt(px(8.)).child(
                            button(("add-row", t), "Add row", Some("plus"), Variant::Quiet, &d)
                                .on_click(cx.listener(move |this, _, window, cx| this.add_row(t, window, cx))),
                        ),
                    ),
            );
        }
        all.children(m.key.as_ref().map(|(field, _)| {
            let empty = field.read(cx).value().trim().is_empty();
            let save = button("key-save", "Save key", None, Variant::Secondary, &d);
            div()
                .v_flex()
                .flex_none()
                .gap(px(8.))
                .pb(px(8.))
                .child(div().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).text_color(d.text_primary).child("brapi key"))
                .child(
                    div().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(
                        "Free, for stocks other than PETR4, VALE3, ITUB4 and MGLU3. It stays on this computer and only goes to brapi.",
                    ),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().min_w_0().child(ds::field_box("brapi-key", field, window, cx)))
                        .child(if empty { save.opacity(0.4).cursor_default() } else { save.on_click(cx.listener(|this, _, window, cx| this.save_key(window, cx))) })
                        .child(button("key-page", "Get a key", None, Variant::Quiet, &d).on_click(|_, _, cx| cx.open_url(quotes::KEY_PAGE))),
                )
        }))
    }
}
