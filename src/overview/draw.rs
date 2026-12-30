//! O desenho de um cartão. Toda cor, letra e medida sai daqui e do `ds`: a receita só diz quais peças usar.
use super::{curve, quotes};
use super::recipe::{Block, Column, Recipe, Table, show};
use crate::MelvenApp;
use crate::ds::{self, Ds, ds, icon};
use crate::sidebar::Sign;
use gpui_kit::component::StyledExt;
use gpui_kit::component::chart::AreaChart;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Quantas linhas uma lista ou as barras mostram antes do "and 3 more".
const LINES: usize = 8;

fn accent() -> Hsla {
    rgb(0x5b8def).into()
}

/// A cor de um tom, nos tons do design system; `None` é a de sempre.
fn paint(tone: &str, d: &Ds) -> Option<Hsla> {
    Some(match tone {
        "red" => d.danger_text,
        "green" => crate::services::green(d),
        "yellow" => d.warning,
        "blue" => accent(),
        "orange" => rgb(if d.dark { 0xfb923c } else { 0xea580c }).into(),
        "cyan" => rgb(if d.dark { 0x35cdee } else { 0x0e9fc4 }).into(),
        "pink" => rgb(if d.dark { 0xf472b6 } else { 0xdb2777 }).into(),
        "purple" => rgb(if d.dark { 0xc084fc } else { 0x9333ea }).into(),
        _ => return None,
    })
}

/// As cores de um gráfico.
#[derive(Clone, Copy)]
pub(super) struct Ink {
    /// a cor pedida, na peça ou no cartão
    pub asked: Option<Hsla>,
    /// onde o degradê termina, se a pessoa quis duas cores
    pub end: Option<Hsla>,
    /// o degradê embaixo da linha. Sem pedido, só no tema escuro
    pub under: bool,
    /// o degradê foi pedido
    on: bool,
    /// a força do degradê embaixo da linha e a espessura dela, se pedidas
    strength: Option<f32>,
    stroke: Option<f32>,
}

impl Ink {
    fn new(r: &Recipe, b: &Block, d: &Ds) -> Self {
        let on = b.shade == "on";
        let asked = |v: f64| (v > 0.).then_some(v as f32);
        Self { asked: paint(&b.tone, d).or(paint(&r.color, d)), end: paint(&b.fade, d), under: on || (b.shade.is_empty() && d.dark), on, strength: asked(b.strength).map(|v| v / 100.), stroke: asked(b.stroke) }
    }

    pub fn top(&self, usual: f32) -> f32 {
        if self.under { self.strength.unwrap_or(usual) } else { 0. }
    }

    pub fn thick(&self, usual: f32) -> f32 {
        self.stroke.unwrap_or(usual)
    }

    fn color(&self) -> Hsla {
        self.asked.unwrap_or(accent())
    }

    /// Uma barra, lisa se ninguém pediu degradê. `angle`: para onde ela cresce.
    fn bar(&self, angle: f32) -> Background {
        let c = self.color();
        let (from, to) = match self.end {
            Some(end) => (c, end),
            None if self.on => (c.opacity(0.35), c),
            None => return c.into(),
        };
        linear_gradient(angle, linear_color_stop(from, 0.), linear_color_stop(to, 1.))
    }
}

/// Verde para cima, vermelho para baixo.
pub(super) fn up_down(v: f64, d: &Ds) -> Hsla {
    match v {
        v if v > 0.005 => crate::services::green(d),
        v if v < -0.005 => d.danger_text,
        _ => d.text_secondary,
    }
}

/// "+0.52%".
pub(super) fn signed(v: f64) -> String {
    let v = (v * 100.).round() / 100.;
    format!("{}{}", if v > 0. { "+" } else { "" }, show(v, "%"))
}

const GLOW: (u32, u32) = (360, 200);

/// Uma luz radial da cor do cartão, que some antes de chegar às bordas. Guardada por cor.
fn glow(color: Hsla, percent: u8) -> std::sync::Arc<RenderImage> {
    use std::{cell::RefCell, collections::HashMap, sync::Arc};
    thread_local! {
        static READY: RefCell<HashMap<(u32, u8), Arc<RenderImage>>> = Default::default();
    }
    let c = Rgba::from(color);
    let byte = |v: f32| (v * 255.).round() as u8;
    let (r, g, b) = (byte(c.r), byte(c.g), byte(c.b));
    let key = (u32::from_be_bytes([0, r, g, b]), percent);
    let most = percent as f32 / 100.;
    READY.with_borrow_mut(|all| {
        all.entry(key)
            .or_insert_with(|| {
                let mut dice = 7u32;
                let art = image::RgbaImage::from_fn(GLOW.0, GLOW.1, |x, y| {
                    // o centro fica no canto do ícone
                    let (dx, dy) = ((x as f32 - 40.) / (GLOW.0 as f32 - 40.), (y as f32 - 10.) / (GLOW.1 as f32 - 10.));
                    let far = (dx * dx + dy * dy).sqrt().min(1.);
                    let soft = (1. - far).powi(2) * (1. + 2. * far);
                    // um grão mínimo, para não aparecerem degraus
                    dice = dice.wrapping_mul(1664525).wrapping_add(1013904223);
                    let grain = (dice >> 16) as f32 / 65536. - 0.5;
                    let a = if soft > 0.004 { (soft * most * 255. + grain).round().max(0.) as u8 } else { 0 };
                    // o app desenha em BGRA
                    image::Rgba([b, g, r, a])
                });
                Arc::new(RenderImage::new(vec![image::Frame::new(art)]))
            })
            .clone()
    })
}

pub(super) fn small(text: impl Into<SharedString>, d: &Ds) -> Div {
    div().min_w_0().truncate().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(text.into())
}

fn row_text(text: impl Into<SharedString>, d: &Ds) -> Div {
    div().text_size(px(14.)).line_height(px(20.)).text_color(d.text_primary).child(text.into())
}

fn more(n: usize, d: &Ds) -> Option<Div> {
    (n > LINES).then(|| small(format!("and {} more", n - LINES), d))
}

/// Nos eixos: curto, para caber, com as casas que distinguem um traço do outro.
fn axis(v: f64, unit: &str, places: usize) -> String {
    let cut = |v: f64, end: &str| format!("{}{end}", format!("{v:.1}").trim_end_matches(".0"));
    let n = match v.abs() {
        a if a >= 1e6 => cut(v / 1e6, "M"),
        a if a >= 1e4 => cut(v / 1e3, "k"),
        _ => format!("{v:.places$}"),
    };
    if unit == "%" { n + "%" } else { n }
}

fn rank(s: &Sign) -> u8 {
    match s {
        Sign::Wait => 2,
        Sign::Work => 1,
        _ => 0,
    }
}

/// O anel de progresso, começando no alto.
fn ring(part: f32, side: f32, color: Hsla, track: Hsla) -> impl IntoElement {
    const THICK: f32 = 9.;
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let r = side / 2. - THICK / 2.;
            let c = b.center();
            let at = |t: f32| {
                let a = std::f32::consts::TAU * t - std::f32::consts::FRAC_PI_2;
                c + point(px(r * a.cos()), px(r * a.sin()))
            };
            let mut arc = |to: f32, color: Hsla| {
                let steps = (to * 96.).ceil().max(1.) as usize;
                let mut p = PathBuilder::stroke(px(THICK));
                p.move_to(at(0.));
                (1..=steps).for_each(|i| p.line_to(at(to * i as f32 / steps as f32)));
                if let Ok(p) = p.build() {
                    window.paint_path(p, color);
                }
                // as pontas redondas
                for t in [0., to] {
                    let half = px(THICK / 2.);
                    window.paint_quad(fill(Bounds::new(at(t) - point(half, half), size(px(THICK), px(THICK))), color).corner_radii(half));
                }
            };
            arc(1., track);
            if part > 0. {
                arc(part.min(1.), color);
            }
        },
    )
    .size(px(side))
}

impl MelvenApp {
    /// O cartão inteiro. `card`: qual é ele na página, onde os botões das peças funcionam; sem ele, é a prévia.
    pub(super) fn draw_card(&self, id: ElementId, r: &Recipe, wide: f32, card: Option<&str>, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let d = ds(cx);
        let live = card.is_some();
        let curved = r.blocks.iter().any(|b| b.kind == "curve");
        let mut el = div()
            .id(id.clone())
            .relative()
            .v_flex()
            .flex_none()
            .w(px(wide))
            .gap(px(14.))
            .p(px(18.))
            .rounded(px(16.))
            .bg(d.surface_raised)
            .shadow(d.shadow_surface())
            .when(curved && d.dark, |s| s.child(div().absolute().inset_0().child(curve::dots())))
            .when(r.glow && (d.dark || r.glow_light), |s| {
                let usual = if d.dark { 26. } else { 16. };
                let light = glow(paint(&r.color, &d).unwrap_or(accent()), if r.glow_strength > 0. { r.glow_strength } else { usual }.round() as u8);
                s.child(
                    div().absolute().top_0().left_0().right_0().bottom_0().overflow_hidden().child(
                        img(ImageSource::Render(light)).absolute().top_0().left_0().w(px((GLOW.0 as f32).min(wide))).h(px(GLOW.1 as f32)).object_fit(ObjectFit::Fill).rounded_tl(px(16.)),
                    ),
                )
            })
            .child(
                div()
                    .relative()
                    .h_flex()
                    .items_center()
                    .gap(px(8.))
                    .pr(px(if r.assets().next().is_some() { 56. } else { 28. }))
                    .when(!r.icon.is_empty(), |s| s.child(icon(&r.icon, 16., paint(&r.color, &d).unwrap_or(d.icon_default))))
                    .child(div().min_w_0().truncate().text_size(px(14.)).line_height(px(20.)).text_color(d.text_secondary).child(r.title.clone())),
            );
        let full = wide - 36.;
        let mut i = 0;
        while let Some(b) = r.blocks.get(i) {
            let name = |i: usize| SharedString::from(format!("{id}-{i}"));
            // a curva vai até as bordas, menos quando divide a linha
            let ink = |b: &Block| Ink::new(r, b, &d);
            // duas metades seguidas dividem a linha, se houver espaço
            if let Some(next) = r.blocks.get(i + 1).filter(|n| b.half && n.half && full > 420.) {
                let one = ((full - 24.) / 2.).floor();
                let side = |el: AnyElement| div().flex_none().w(px(one)).child(el);
                let mut draw = |i: usize, b: &Block| match b.kind.as_str() {
                    "curve" => self.draw_curve(name(i), r, i, one, false, card, ink(b), cx).into_any_element(),
                    _ => self.draw_block(name(i), r, b, one, live, window, cx),
                };
                let (left, right) = (draw(i, b), draw(i + 1, next));
                el = el.child(div().h_flex().items_start().gap(px(24.)).child(side(left)).child(side(right)));
                i += 2;
            } else if b.kind == "curve" {
                let end = i + 1 == r.blocks.len() && r.assets().next().is_none() && r.missing() == 0;
                let curve = self.draw_curve(name(i), r, i, full, true, card, ink(b), cx);
                // junto do título, e até o pé quando nada vem depois
                el = el.child(curve.when(i == 0, |s| s.mt(px(-10.))).when(end, |s| s.mb(px(-18.))));
                i += 1;
            } else {
                el = el.child(self.draw_block(name(i), r, b, full, live, window, cx));
                i += 1;
            }
        }
        el
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_block(&self, id: SharedString, r: &Recipe, b: &Block, wide: f32, live: bool, _window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        let label = (!b.label.trim().is_empty()).then(|| small(b.label.clone(), &d));
        let words = |v: Option<f64>| v.map_or("—".into(), |v| show(v, &b.unit));
        // a cor da peça, senão a do cartão, senão a de sempre
        let ink = Ink::new(r, b, &d);
        let color = ink.color();
        let tall = if b.tall > 0. { b.tall as f32 } else { 170. };
        match b.kind.as_str() {
            "number" => div()
                .v_flex()
                .gap(px(2.))
                .child(
                    div()
                        .truncate()
                        .text_size(px(30.))
                        .line_height(px(36.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if r.value(&b.value).is_none() { d.text_subtle } else { paint(&b.tone, &d).unwrap_or(d.text_strong) })
                        .child(words(r.value(&b.value))),
                )
                .children(label)
                .into_any_element(),
            "change" => {
                let change = r.value(&b.value).zip(r.value(&b.goal)).filter(|(_, was)| *was != 0.).map(|(v, was)| (v - was) / was.abs() * 100.);
                let color = up_down(change.unwrap_or(0.), &d);
                let text = change.map_or("—".into(), signed);
                div().h_flex().gap(px(6.)).child(row_text(text, &d).flex_none().text_color(color)).children(label).into_any_element()
            }
            "ring" => {
                let (v, goal) = (r.value(&b.value), r.value(&b.goal));
                let part = v.zip(goal).filter(|(_, g)| *g > 0.).map(|(v, g)| (v / g).clamp(0., 9.99) as f32);
                let of = v.is_some().then(|| format!("{} / {}", words(v), words(goal)));
                let mid = part.map_or("—".into(), |p| format!("{:.0}%", (p * 100.).floor()));
                div()
                    .v_flex()
                    .items_center()
                    .gap(px(12.))
                    .py(px(4.))
                    .child(
                        div()
                            .relative()
                            .size(px(120.))
                            .child(ring(part.unwrap_or(0.), 120., color, d.meter_track))
                            .child(div().absolute().inset_0().flex().items_center().justify_center().text_size(px(24.)).font_weight(FontWeight::MEDIUM).text_color(d.text_strong).child(mid)),
                    )
                    .child(div().v_flex().items_center().max_w_full().children(of.map(|t| row_text(t, &d).truncate())).children(label))
                    .into_any_element()
            }
            "text" => row_text(b.value.clone(), &d).text_color(d.text_on_muted).into_any_element(),
            "usage" => {
                let mut all = div().flex().flex_wrap().gap(px(18.)).children((!b.label.trim().is_empty()).then(|| small(b.label.clone(), &d).w_full()));
                let per = if wide < 420. { 1 } else { b.agents.len().min(3) };
                let one = (wide - 18. * (per - 1) as f32) / per as f32;
                for a in &b.agents {
                    let rows = self.card_usage(a);
                    let none = if a == "gemini" { self.quota.note().unwrap_or("No usage yet") } else { "Shows up after its next reply" };
                    let head = div().h_flex().items_center().gap(px(8.)).mb(px(8.)).child(ds::agent_logo(a, true, &d)).child(row_text(ds::agent_name(a).to_string(), &d));
                    let body = if rows.is_empty() {
                        small(none, &d)
                    } else {
                        div().v_flex().gap(px(10.)).children(rows.iter().map(|(n, p, note)| crate::settings::meter(n, *p, note, &d)))
                    };
                    all = all.child(div().v_flex().flex_none().w(px(one.floor())).child(head).child(body));
                }
                all.into_any_element()
            }
            "now" => self.draw_now(id, label, live, cx),
            "flow" => draw_flow(r.value(&b.value), r.value(&b.goal), &b.y, &b.unit, label, &d).into_any_element(),
            "history" => {
                let Some(t) = r.table(&b.table) else { return div().into_any_element() };
                let row = (0..t.rows.len()).find(|i| t.text(*i, 0) == b.value);
                let days = row.and_then(|i| t.quote(i)).map(|q| q.month()).unwrap_or_default();
                let unit = t.columns.iter().find(|c| c.live == "price").map_or(String::new(), |c| c.unit.clone());
                let column = |id: &str, label: &str| Column { id: id.into(), label: label.into(), ..Default::default() };
                let month = Table {
                    columns: vec![column("day", ""), column("price", &b.value)],
                    rows: days.iter().map(|(day, p)| vec![day.clone(), p.to_string()]).collect(),
                    ..Default::default()
                };
                div().v_flex().gap(px(8.)).children(label).child(draw_line(id, &month, &[1], (&unit, "No prices yet"), ink, tall, &d)).into_any_element()
            }
            kind => {
                let Some(t) = r.table(&b.table) else { return div().into_any_element() };
                let cols: Vec<usize> = b.y.iter().filter_map(|y| t.columns.iter().position(|c| c.id == *y)).collect();
                let unit = |c: usize| if b.unit.is_empty() { t.columns[c].unit.clone() } else { b.unit.clone() };
                let body = match kind {
                    "list" => {
                        // num cartão pequeno só cabem as duas últimas
                        let from = if wide < 340. { cols.len().saturating_sub(2) } else { 0 };
                        draw_list(t, &cols[from..], b.trend, ink.thick(1.5), &d)
                    }
                    "bars" => draw_bars(t, cols.first().copied().unwrap_or(0), &unit(cols.first().copied().unwrap_or(0)), ink, &d),
                    "donut" => draw_donut(t, cols.first().copied().unwrap_or(0), &unit(cols.first().copied().unwrap_or(0)), wide, &d),
                    "columns" => draw_columns(t, &cols, &unit(cols.first().copied().unwrap_or(0)), ink, wide, &d),
                    _ => draw_line(id, t, &cols, (&unit(cols.first().copied().unwrap_or(0)), "Needs at least two numbers"), ink, tall, &d),
                };
                div().v_flex().gap(px(8.)).children(label).child(body).into_any_element()
            }
        }
    }

    /// O botão de atualizar, ou o sinal de que os preços estão vindo. `card`: qual cartão da página; sem ele, o da prévia.
    pub(super) fn render_refresh(&self, card: Option<&str>, r: &Recipe, cx: &mut Context<Self>) -> Option<AnyElement> {
        r.assets().next()?;
        if self.fetching(r) {
            return Some(div().flex().size(px(26.)).items_center().justify_center().child(self.render_sign(Sign::Work, cx)).into_any_element());
        }
        let d = ds(cx);
        let key = SharedString::from(format!("card-refresh-{}", card.unwrap_or("make")));
        let id = card.map(String::from);
        let el = crate::sidebar::small_button(key.clone().into(), "reload", &d).on_click(cx.listener(move |this, _, _, cx| {
            this.tip_over = None;
            this.refresh_card(id.as_deref(), cx)
        }));
        let who = self.searcher(card).filter(|_| r.assets().any(|(a, _)| a.from == "web"));
        let tip = who.map_or("Refresh".into(), |m| format!("Refresh with a web search by {}", m.2));
        Some(self.tip(el, &key, tip, ds::Side::Bottom, cx).into_any_element())
    }

    /// A hora e a origem dos preços, no pé do cartão.
    pub(super) fn render_status(&self, card: Option<&str>, r: &Recipe, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = ds(cx);
        let (text, key) = quotes::status(r)?;
        let text = if self.fetching(r) { "Updating prices".to_string() } else { text };
        let foot = div().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(text);
        if !key {
            return Some(foot.into_any_element());
        }
        let strong = d.text_primary;
        let id = card.map(String::from);
        let el = foot.id(SharedString::from(format!("card-key-{}", card.unwrap_or("make")))).cursor_pointer().hover(move |s| s.text_color(strong));
        Some(el.on_click(cx.listener(move |this, _, window, cx| this.ask_key(id.as_deref(), window, cx))).into_any_element())
    }

    /// As conversas que trabalham, esperam ou terminaram.
    fn draw_now(&self, id: SharedString, label: Option<Div>, live: bool, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        let mut all: Vec<_> = self.store.chats.iter().filter_map(|c| Some((self.sign(&c.id).filter(|s| *s != Sign::Service)?, c))).collect();
        // quem espera a pessoa vem primeiro
        all.sort_by(|a, b| rank(&b.0).cmp(&rank(&a.0)).then(b.1.updated.total_cmp(&a.1.updated)));
        let hover = d.hover;
        let mut list = div().v_flex().children(label.map(|l| l.mb(px(4.))));
        if all.is_empty() {
            return list.child(row_text("No chat is working right now", &d).text_color(d.text_secondary)).into_any_element();
        }
        let n = all.len();
        for (i, (sign, c)) in all.into_iter().take(LINES).enumerate() {
            let chat = c.id.clone();
            let what = match sign {
                Sign::Wait => "Needs you",
                Sign::Work => "Working",
                _ => "New reply",
            };
            list = list.child(
                div()
                    .id(SharedString::from(format!("{id}-now-{i}")))
                    .h_flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(32.))
                    .px(px(8.))
                    .mx(px(-8.))
                    .rounded(px(8.))
                    .child(ds::agent_logo(&c.agent, true, &d))
                    .child(row_text(c.name(), &d).flex_1().min_w_0().truncate())
                    .child(self.render_sign(sign, cx))
                    .child(small(what, &d).flex_none())
                    .when(live, |s| s.cursor_pointer().hover(move |s| s.bg(hover)).on_click(cx.listener(move |this, _, window, cx| this.open_recent(&chat, window, cx)))),
            );
        }
        list.children(more(n, &d)).into_any_element()
    }
}

/// A linhazinha do último mês, da cor de para onde o preço foi.
fn spark(days: &[(String, f64)], thick: f32, d: &Ds) -> impl IntoElement + use<> {
    let all: Vec<f64> = days.iter().map(|x| x.1).collect();
    let (lo, hi) = all.iter().fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
    let color = all.first().zip(all.last()).map_or(d.text_secondary, |(a, b)| up_down((b / a - 1.) * 100., d));
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            if all.len() < 2 {
                return;
            }
            let mut p = PathBuilder::stroke(px(thick));
            for (i, v) in all.iter().enumerate() {
                let x = i as f32 / (all.len() - 1) as f32;
                let y = if hi > lo { 1. - ((v - lo) / (hi - lo)) as f32 } else { 0.5 };
                let at = b.origin + point(b.size.width * x, b.size.height * y);
                if i == 0 { p.move_to(at) } else { p.line_to(at) }
            }
            if let Ok(p) = p.build() {
                window.paint_path(p, color);
            }
        },
    )
    .w_full()
    .h(px(16.))
}

/// Entrou, saiu e o que sobrou.
fn draw_flow(came: Option<f64>, went: Option<f64>, names: &[String], unit: &str, label: Option<Div>, d: &Ds) -> Div {
    let most = came.unwrap_or(0.).abs().max(went.unwrap_or(0.).abs());
    let name = |i: usize| names.get(i).cloned().unwrap_or_default();
    let words = |v: Option<f64>| v.map_or("—".into(), |v| show(v, unit));
    let bar = |i: usize, v: Option<f64>, color: Hsla| {
        let part = v.filter(|_| most > 0.).map_or(0., |v| (v.abs() / most) as f32);
        div()
            .v_flex()
            .gap(px(5.))
            .child(div().h_flex().gap(px(12.)).child(row_text(name(i), d).flex_1().min_w_0().truncate()).child(row_text(words(v), d).flex_none()))
            .child(div().h(px(6.)).rounded(px(3.)).bg(d.meter_track).overflow_hidden().child(div().h_full().w(relative(part)).rounded(px(3.)).bg(color)))
    };
    let left = came.zip(went).map(|(a, b)| a - b);
    div()
        .v_flex()
        .gap(px(10.))
        .children(label)
        .child(bar(0, came, crate::services::green(d)))
        .child(bar(1, went, d.danger_text))
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(12.))
                .pt(px(8.))
                .border_t_1()
                .border_color(d.divider)
                .child(row_text(name(2), d).flex_1().min_w_0().truncate().text_color(d.text_secondary))
                .child(row_text(words(left), d).flex_none().font_weight(FontWeight::MEDIUM).text_color(if left.is_some_and(|v| v < 0.) { d.danger_text } else { d.text_strong })),
        )
}

/// As fatias da rosca: as maiores primeiro, e da sétima em diante juntas (sem nome).
fn slices(t: &Table, col: usize) -> Vec<(Option<usize>, f64)> {
    let mut all: Vec<_> = (0..t.rows.len()).filter_map(|r| Some((Some(r), t.cell(r, col).filter(|v| *v > 0.)?))).collect();
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    if all.len() > 7 {
        let rest = all.split_off(6).iter().map(|x| x.1).sum();
        all.push((None, rest));
    }
    all
}

fn draw_donut(t: &Table, col: usize, unit: &str, wide: f32, d: &Ds) -> Div {
    const SIDE: f32 = 128.;
    const THICK: f32 = 20.;
    let all = slices(t, col);
    let total: f64 = all.iter().map(|x| x.1).sum();
    let parts: Vec<(f32, Hsla)> = all.iter().enumerate().map(|(i, (_, v))| ((v / total) as f32, crate::chart::color(i))).collect();
    let track = d.meter_track;
    let art = canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let (c, r) = (b.center(), SIDE / 2. - THICK / 2.);
            let mut arc = |from: f32, to: f32, color: Hsla| {
                let steps = ((to - from) * 120.).ceil().max(1.) as usize;
                let mut p = PathBuilder::stroke(px(THICK));
                for i in 0..=steps {
                    let a = std::f32::consts::TAU * (from + (to - from) * i as f32 / steps as f32) - std::f32::consts::FRAC_PI_2;
                    let at = c + point(px(r * a.cos()), px(r * a.sin()));
                    if i == 0 { p.move_to(at) } else { p.line_to(at) }
                }
                if let Ok(p) = p.build() {
                    window.paint_path(p, color);
                }
            };
            if parts.is_empty() {
                arc(0., 1., track);
            }
            // um fio de espaço entre as fatias
            let gap = if parts.len() > 1 { 0.006 } else { 0. };
            let mut from = 0.;
            for (part, color) in &parts {
                if *part > gap {
                    arc(from + gap / 2., from + part - gap / 2., *color);
                }
                from += part;
            }
        },
    )
    .size(px(SIDE));
    let names = div().v_flex().flex_1().min_w_0().gap(px(6.)).children(all.iter().enumerate().map(|(i, (r, v))| {
        div()
            .h_flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_none().size(px(8.)).rounded_full().bg(crate::chart::color(i)))
            .child(row_text(r.map_or("Other".to_string(), |r| t.text(r, 0).to_string()), d).flex_1().min_w_0().truncate())
            .when(wide > 420., |s| s.child(row_text(show(*v, unit), d).flex_none().text_color(d.text_secondary)))
            .child(row_text(format!("{:.0}%", v / total * 100.), d).flex_none().w(px(40.)).text_right())
    }));
    let small_card = wide < 340.;
    div()
        .flex()
        .gap(px(20.))
        .map(|s| if small_card { s.flex_col().items_center() } else { s.items_center() })
        .child(div().flex_none().child(art))
        .child(if small_card { names.w_full() } else { names })
}

fn draw_columns(t: &Table, cols: &[usize], unit: &str, ink: Ink, wide: f32, d: &Ds) -> Div {
    const TALL: f32 = 130.;
    let n = t.rows.len().min(12);
    let from = t.rows.len() - n;
    let most = (from..t.rows.len()).flat_map(|r| cols.iter().filter_map(move |c| t.cell(r, *c))).fold(0., |a: f64, b| a.max(b.abs()));
    let two = cols.len() > 1;
    let tint = |i: usize| if i == 0 { ink.bar(0.) } else { d.text_subtle.into() };
    // o número em cima só quando cabe
    let each = wide / n.max(1) as f32;
    let words = !two && each > 60.;
    let bars = (from..t.rows.len()).map(|r| {
        div()
            .v_flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .child(div().h_flex().h(px(TALL + 20.)).w_full().items_end().justify_center().gap(px(3.)).children(cols.iter().enumerate().map(|(i, c)| {
                let v = t.cell(r, *c);
                let high = v.filter(|_| most > 0.).map_or(0., |v| (v.abs() / most) as f32 * TALL).max(2.);
                div()
                    .v_flex()
                    .items_center()
                    .gap(px(4.))
                    .when(words, |s| s.child(small(v.map_or("—".into(), |v| show(v, unit)), d).max_w(px(each - 4.))))
                    .child(div().w(px((each * if two { 0.3 } else { 0.5 }).clamp(4., 36.))).h(px(high)).rounded_t(px(4.)).bg(if v.is_some() { tint(i) } else { d.meter_track.into() }))
            })))
            .child(small(crate::chart::label(t.text(r, 0)), d).max_w_full())
    });
    let names = two.then(|| {
        div().h_flex().flex_wrap().gap(px(12.)).children(cols.iter().enumerate().map(|(i, c)| {
            div().h_flex().items_center().gap(px(6.)).child(div().size(px(8.)).rounded_full().bg(tint(i))).child(small(t.columns[*c].label.clone(), d))
        }))
    });
    div().v_flex().gap(px(8.)).child(div().h_flex().gap(px(4.)).children(bars)).children(names)
}

fn draw_list(t: &Table, cols: &[usize], trend: bool, thick: f32, d: &Ds) -> Div {
    // sem nenhum preço de um mês, a coluna nem aparece
    let trend = trend && (0..t.rows.len()).any(|r| t.quote(r).is_some_and(|q| q.days.len() > 1));
    let cell = |r: usize, c: usize| match t.cell(r, c) {
        Some(v) if t.columns[c].live == "change" => signed(v),
        Some(v) => show(v, &t.columns[c].unit),
        None if t.text(r, c).is_empty() => "—".into(),
        None => t.text(r, c).to_string(),
    };
    let head = cols.len() > 1;
    let last = cols.len().saturating_sub(1);
    // a primeira coluna fica com o espaço que sobra
    let slot = |r: usize, c: usize, i: usize| {
        let color = match t.cell(r, c).filter(|_| t.columns[c].live == "change") {
            Some(v) => up_down(v, d),
            None if i == last || !t.columns[c].live.is_empty() => d.text_primary,
            None => d.text_secondary,
        };
        div().flex_1().min_w_0().truncate().text_right().text_size(px(14.)).line_height(px(20.)).text_color(color).child(cell(r, c))
    };
    div()
        .v_flex()
        .when(head, |s| {
            s.child(
                div()
                    .h_flex()
                    .gap(px(12.))
                    .pb(px(4.))
                    .child(small(t.columns[0].label.clone(), d).flex_1())
                    .when(trend, |s| s.child(div().flex_none().w(px(56.))))
                    .children(cols.iter().map(|c| small(t.columns[*c].label.clone(), d).flex_1().text_right())),
            )
        })
        .children((0..t.rows.len().min(LINES)).map(|r| {
            div()
                .h_flex()
                .items_center()
                .gap(px(12.))
                .h(px(32.))
                .when(r > 0 || head, |s| s.border_t_1().border_color(d.hairline()))
                .child(row_text(t.text(r, 0).to_string(), d).flex_1().min_w_0().truncate())
                .when(trend, |s| s.child(div().flex_none().w(px(56.)).child(spark(t.quote(r).map(|q| q.month()).unwrap_or_default(), thick, d))))
                .children(cols.iter().enumerate().map(|(i, c)| slot(r, *c, i)))
        }))
        .children(more(t.rows.len(), d).map(|m| m.pt(px(6.))))
}

fn draw_bars(t: &Table, col: usize, unit: &str, ink: Ink, d: &Ds) -> Div {
    let all: Vec<(usize, Option<f64>)> = (0..t.rows.len()).map(|r| (r, t.cell(r, col))).collect();
    let most = all.iter().filter_map(|a| a.1).fold(0., |a: f64, b| a.max(b.abs()));
    div()
        .v_flex()
        .gap(px(10.))
        .children(all.iter().take(LINES).map(|(r, v)| {
            let part = v.filter(|_| most > 0.).map_or(0., |v| (v.abs() / most) as f32);
            div()
                .v_flex()
                .gap(px(5.))
                .child(
                    div()
                        .h_flex()
                        .gap(px(12.))
                        .child(row_text(t.text(*r, 0).to_string(), d).flex_1().min_w_0().truncate())
                        .child(row_text(v.map_or("—".into(), |v| show(v, unit)), d).flex_none()),
                )
                .child(div().h(px(6.)).rounded(px(3.)).bg(d.meter_track).overflow_hidden().child(div().h_full().w(relative(part)).rounded(px(3.)).bg(ink.bar(90.))))
        }))
        .children(more(all.len(), d))
}

fn draw_line(id: SharedString, t: &Table, cols: &[usize], (unit, none): (&str, &'static str), ink: Ink, tall: f32, d: &Ds) -> Div {
    // só as linhas em que todas as séries têm número
    let points: Vec<(String, Vec<f64>)> =
        (0..t.rows.len()).filter_map(|r| Some((crate::chart::label(t.text(r, 0)), cols.iter().map(|c| t.cell(r, *c)).collect::<Option<Vec<_>>>()?))).collect();
    if points.len() < 2 {
        return div().h(px(120.)).flex().items_center().justify_center().child(small(none, d));
    }
    let (lo, hi) = points.iter().flat_map(|p| p.1.iter().copied()).fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
    let pad = if hi > lo { (hi - lo) * 0.12 } else { hi.abs().max(1.) * 0.1 };
    let (u1, u2) = (unit.to_string(), unit.to_string());
    let one = cols.len() == 1;
    let ticks = points.len().min(5);
    let places = crate::chart::places(hi - lo);
    let mut el = AreaChart::new(points)
        .id(id)
        .appear(false)
        .x(|p: &(String, Vec<f64>)| SharedString::from(p.0.clone()))
        .y_domain(lo - pad, hi + pad)
        .y_axis(true)
        .y_tick_format(move |v| axis(v, &u1, places))
        .x_tick_count(ticks)
        .tooltip_value(move |_, _, v| SharedString::from(show(v, &u2)));
    for (i, c) in cols.iter().enumerate() {
        let color = if one { ink.color() } else { crate::chart::color(i) };
        let top = if one { ink.top(if d.dark { 0.28 } else { 0.2 }) } else { 0. };
        el = el
            .y(move |p: &(String, Vec<f64>)| p.1[i])
            .stroke(color)
            .fill(linear_gradient(180., linear_color_stop(color.opacity(top), 0.), linear_color_stop(color.opacity(0.), 1.)))
            .natural()
            .name(t.columns[*c].label.clone());
    }
    let names = (!one).then(|| {
        div().h_flex().flex_wrap().gap(px(12.)).children(cols.iter().enumerate().map(|(i, c)| {
            div().h_flex().items_center().gap(px(6.)).child(div().size(px(8.)).rounded_full().bg(crate::chart::color(i))).child(small(t.columns[*c].label.clone(), d))
        }))
    });
    div().v_flex().gap(px(8.)).child(div().h(px(tall)).child(el)).children(names)
}

#[cfg(test)]
mod tests {
    use super::super::recipe::tests::assets;
    use super::{axis, signed, slices};

    #[test]
    fn the_donut_has_at_most_seven_slices() {
        let mut t = assets().tables.remove(0);
        t.rows = (1..=9).map(|i| vec![format!("r{i}"), i.to_string(), String::new(), String::new()]).collect();
        let s = slices(&t, 1);
        assert_eq!((s.len(), s[0], s[6]), (7, (Some(8), 9.), (None, 6.)));
        t.rows[0][1] = "-3".into();
        assert_eq!(slices(&t, 1).iter().map(|x| x.1).sum::<f64>(), 44.);
        assert_eq!((signed(0.5222), signed(-0.36)), ("+0.52%".into(), "−0.36%".into()));
    }

    #[test]
    fn the_axis_is_short() {
        assert_eq!([axis(21852., "R$", 0), axis(6200., "", 0), axis(1.25e6, "", 0), axis(5.5, "%", 1), axis(5.66, "R$", 2)], ["21.9k", "6200", "1.2M", "5.5%", "5.66"]);
    }
}
