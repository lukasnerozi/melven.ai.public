//! A curva de um valor ao longo do tempo, de ponta a ponta do cartão. O valor é um preço, uma conta com preços ou
//! números com data que a pessoa digitou. O passado de uma conta sai das quantidades de hoje com o preço de cada dia.
use super::draw::{Ink, signed, small, up_down};
use super::recipe::{Block, Quote, Recipe, Table, show};
use crate::MelvenApp;
use crate::ds::{self, Ds, ds};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::{BTreeMap, BTreeSet};

/// Como a receita guarda, o que o botão diz, quantos dias e como se lê.
const SPANS: [(&str, &str, i64, &str); 4] = [("2w", "2W", 14, "in two weeks"), ("3m", "3M", 91, "in three months"), ("1y", "1Y", 365, "in a year"), ("all", "All", i64::MAX / 2, "")];
/// Mais pontos que isto deixam a curva nervosa; num cartão estreito, menos ainda.
const POINTS: usize = 48;
const HIGH: f32 = 150.;
const THICK: f32 = 2.5;

#[derive(Clone, Debug, PartialEq)]
struct Spot {
    /// o dia ou, sem datas, a posição
    x: i64,
    v: f64,
    name: String,
}

#[derive(Debug, Default)]
struct Curve {
    spots: Vec<Spot>,
    /// os períodos que cabem nos dados, e o escolhido
    spans: Vec<usize>,
    on: usize,
    words: String,
}

/// O dia de "2026-12-28" ou de "2026-12", contado desde 1970.
pub(super) fn day_of(s: &str) -> Option<i64> {
    let mut it = s.trim().splitn(3, '-');
    let (y, m) = (it.next().filter(|y| y.len() == 4)?.parse::<i64>().ok()?, it.next()?.parse::<i64>().ok()?);
    let d = it.next().map_or(Some(1), |d| d.parse::<i64>().ok())?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // o contrário de `ds::civil`
    let y = y - (m <= 2) as i64;
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    Some(era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468)
}

fn name_of(day: i64) -> String {
    let (y, m, d) = ds::civil(day);
    crate::chart::label(&format!("{y}-{m:02}-{d:02}"))
}

/// O cartão sem os dias guardados, para refazer as contas com outros preços.
fn bare(r: &Recipe) -> Recipe {
    let light = |t: &Table| Table {
        id: t.id.clone(),
        label: String::new(),
        columns: t.columns.clone(),
        rows: t.rows.clone(),
        assets: t.assets.clone(),
        quotes: t.quotes.iter().map(|(k, q)| (k.clone(), Quote { price: q.price, ..Default::default() })).collect(),
    };
    Recipe { tables: r.tables.iter().map(light).collect(), ..Default::default() }
}

fn put(r: &mut Recipe, key: &str, price: Option<f64>) {
    r.tables.iter_mut().filter_map(|t| t.quotes.get_mut(key)).for_each(|q| q.price = price);
}

type Mover<'a> = (String, &'a str, &'a [(String, f64)]);

/// Os ativos que mudam o valor desta conta: a chave, o nome da linha e os dias que se conhece.
fn movers<'a>(r: &'a Recipe, value: &str) -> Vec<Mover<'a>> {
    let mut calm = bare(r);
    let now = calm.value(value);
    let mut out: Vec<Mover<'_>> = vec![];
    for t in &r.tables {
        for a in &t.assets {
            let key = a.key();
            let Some(q) = t.quotes.get(&key).filter(|q| q.price.is_some()) else { continue };
            if out.iter().any(|o| o.0 == key) {
                continue;
            }
            put(&mut calm, &key, None);
            if calm.value(value) != now {
                out.push((key.clone(), &a.row, &q.days));
            }
            put(&mut calm, &key, q.price);
        }
    }
    out
}

/// O que a linha não conta por si: se usa as quantidades de hoje, e quem ficou de fora por não ter passado.
pub(super) fn aside<'a>(r: &'a Recipe, b: &Block) -> (bool, Vec<&'a str>) {
    if b.value.trim().is_empty() {
        return (false, vec![]);
    }
    let all = movers(r, &b.value);
    let past = all.iter().filter(|m| m.2.len() > 1).count();
    let price = |key: &str| r.tables.iter().find_map(|t| t.quotes.get(key)?.price);
    let alone = all.len() == 1 && price(&all[0].0) == r.value(&b.value);
    (past > 0 && !alone, if past > 0 { all.iter().filter(|m| m.2.len() < 2).map(|m| m.1).collect() } else { vec![] })
}

impl Curve {
    fn new(r: &Recipe, b: &Block, most: usize) -> Self {
        if b.value.trim().is_empty() { Self::typed(r, b, most) } else { Self::priced(r, b, most) }
    }

    /// Quais períodos cabem nestes dias, e qual vale agora.
    fn choose(&mut self, days: &[i64], wish: &str) -> i64 {
        let (Some(first), Some(last)) = (days.first(), days.last()) else { return i64::MIN };
        let mut before = 0;
        for (i, (_, _, long, _)) in SPANS.iter().enumerate() {
            // só vale a pena se mostrar mais que o período de antes
            let more = i == 0 || last - first > before + 6;
            if more && days.iter().filter(|d| last - *d <= *long).count() > 1 {
                self.spans.push(i);
            }
            before = *long;
        }
        let wish = SPANS.iter().position(|s| s.0 == wish).unwrap_or(0);
        self.on = self.spans.iter().copied().find(|i| *i >= wish).or(self.spans.last().copied()).unwrap_or(3);
        let from = last.saturating_sub(SPANS[self.on].2).max(*first);
        // com menos dias que o período, diz desde quando
        let whole = self.on < 3 && first - 5 <= last - SPANS[self.on].2;
        self.words = if whole {
            SPANS[self.on].3.into()
        } else if last - from > 366 {
            let (y, m, _) = ds::civil(from);
            format!("since {}", crate::chart::label(&format!("{y}-{m:02}")))
        } else {
            format!("since {}", name_of(from))
        };
        from
    }

    fn typed(r: &Recipe, b: &Block, most: usize) -> Self {
        let mut out = Self::default();
        let Some(t) = r.table(&b.table) else { return out };
        let Some(col) = b.y.first().and_then(|y| t.columns.iter().position(|c| c.id == *y)) else { return out };
        let rows: Vec<(&str, f64)> = (0..t.rows.len()).filter_map(|i| Some((t.text(i, 0), t.cell(i, col)?))).collect();
        let days: Option<BTreeMap<i64, f64>> = rows.iter().map(|(name, v)| Some((day_of(name)?, *v))).collect();
        match days {
            Some(days) => {
                let keys: Vec<i64> = days.keys().copied().collect();
                let from = out.choose(&keys, &b.span);
                out.spots = thin(&keys, from, most).into_iter().map(|x| Spot { x, v: days[&x], name: name_of(x) }).collect();
            }
            None => {
                out.spots = rows.iter().enumerate().map(|(i, (name, v))| Spot { x: i as i64, v: *v, name: name.to_string() }).collect();
                out.words = rows.first().map(|r| format!("since {}", r.0)).unwrap_or_default();
            }
        }
        out
    }

    fn priced(r: &Recipe, b: &Block, most: usize) -> Self {
        let mut out = Self::default();
        let mut past: Vec<(String, Vec<(i64, f64)>)> = vec![];
        let mut then = bare(r);
        for (key, _, days) in movers(r, &b.value) {
            if days.len() > 1 {
                past.push((key, days.iter().filter_map(|(d, p)| Some((day_of(d)?, *p))).collect()));
            } else {
                // sem passado, fica fora da linha inteira: entrar só no último dia pareceria um salto
                put(&mut then, &key, None);
            }
        }
        // antes do primeiro dia de algum deles a soma estaria incompleta; e guarda-se um ano, nem sempre exato
        let end = past.iter().filter_map(|p| Some(p.1.last()?.0)).max().unwrap_or(0);
        let Some(start) = past.iter().filter_map(|p| Some(p.1.first()?.0)).max().map(|s| s.max(end - 365)) else { return out };
        let days: Vec<i64> = past.iter().flat_map(|p| p.1.iter().map(|d| d.0)).filter(|d| *d >= start).collect::<BTreeSet<_>>().into_iter().collect();
        let from = out.choose(&days, &b.span);
        let last = days.last().copied();
        for x in thin(&days, from, most) {
            for (key, all) in &past {
                // num dia sem negócio vale o preço do dia anterior
                let price = if Some(x) == last {
                    r.tables.iter().find_map(|t| t.quotes.get(key)?.price)
                } else {
                    all[..all.partition_point(|d| d.0 <= x)].last().map(|d| d.1)
                };
                put(&mut then, key, price);
            }
            if let Some(v) = then.value(&b.value) {
                out.spots.push(Spot { x, v, name: name_of(x) });
            }
        }
        out
    }

    fn change(&self) -> Option<f64> {
        let (a, b) = (self.spots.first()?.v, self.spots.last()?.v);
        (self.spots.len() > 1 && a != 0.).then(|| (b - a) / a.abs() * 100.)
    }
}

/// Os dias a partir de `from`, no máximo `most`, sempre com o primeiro e o último.
fn thin(days: &[i64], from: i64, most: usize) -> Vec<i64> {
    let days = &days[days.partition_point(|d| *d < from)..];
    if days.len() <= most {
        return days.to_vec();
    }
    (0..most).map(|i| days[i * (days.len() - 1) / (most - 1)]).collect()
}

/// A inclinação em cada ponto, de modo que a curva nunca passe do maior nem do menor valor (Fritsch-Carlson).
fn slopes(p: &[(f32, f32)]) -> Vec<f32> {
    let steep: Vec<f32> = p.windows(2).map(|w| (w[1].1 - w[0].1) / (w[1].0 - w[0].0).max(0.001)).collect();
    (0..p.len())
        .map(|i| match (i.checked_sub(1).and_then(|k| steep.get(k)), steep.get(i)) {
            (Some(a), Some(b)) if a * b <= 0. => 0.,
            (Some(a), Some(b)) => 2. * a * b / (a + b),
            (Some(a), None) | (None, Some(a)) => *a,
            _ => 0.,
        })
        .collect()
}

/// As cores da linha, do começo ao fim. A sem cor pedida vai do roxo ao ciano.
fn inks(ink: Ink, d: &Ds) -> (Hsla, Hsla) {
    let (from, to) = if d.dark { (0x8f86ff, 0x35cdee) } else { (0x6d5df0, 0x0e9fc4) };
    let from = ink.asked.unwrap_or(rgb(from).into());
    (from, ink.end.unwrap_or(ink.asked.unwrap_or(rgb(to).into())))
}

/// A cor do meio do caminho, para o degradê embaixo da linha.
fn between(a: Hsla, b: Hsla) -> Hsla {
    let (a, b) = (Rgba::from(a), Rgba::from(b));
    let mid = |x: f32, y: f32| (x + y) / 2.;
    Rgba { r: mid(a.r, b.r), g: mid(a.g, b.g), b: mid(a.b, b.b), a: 1. }.into()
}

/// Os pontinhos no fundo do cartão, que somem para baixo. Só no tema escuro.
pub(super) fn dots() -> impl IntoElement {
    const STEP: f32 = 14.;
    const DEEP: f32 = 190.;
    canvas(
        |_, _, _| {},
        |b, _, window, _| {
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height).min(DEEP));
            let mut y = STEP / 2.;
            while y < h {
                let color = white().opacity(0.2 * (1. - y / DEEP));
                let mut x = STEP / 2.;
                while x < w {
                    window.paint_quad(fill(Bounds::new(b.origin + point(px(x), px(y)), size(px(1.), px(1.))), color));
                    x += STEP;
                }
                y += STEP;
            }
        },
    )
    .size_full()
}

/// A linha, o degradê embaixo dela, o ponto do fim e o valor sob o mouse.
fn draw(spots: Vec<Spot>, unit: String, inks: (Hsla, Hsla), ink: Ink, d: &Ds) -> impl IntoElement + use<> {
    let (top, thick) = (ink.top(if d.dark { 0.38 } else { 0.24 }), ink.thick(THICK));
    let (text, bubble, edge) = (d.text_strong, if d.dark { rgb(0x3a3a3a).into() } else { d.surface_raised }, d.text_strong.opacity(0.12));
    canvas(
        |b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal),
        move |b, hitbox, window, cx| {
            let (w, h) = (f32::from(b.size.width) - 14., f32::from(b.size.height));
            let (Some(first), Some(last)) = (spots.first(), spots.last()) else { return };
            let (lo, hi) = spots.iter().fold((f64::MAX, f64::MIN), |(a, z), s| (a.min(s.v), z.max(s.v)));
            let long = (last.x - first.x).max(1) as f32;
            let at: Vec<(f32, f32)> = spots
                .iter()
                .map(|s| {
                    let up = if hi > lo { ((s.v - lo) / (hi - lo)) as f32 } else { 0.5 };
                    ((s.x - first.x) as f32 / long * w, 14. + (h - 40.) * (1. - up))
                })
                .collect();
            let lean = slopes(&at);
            let spot = |(x, y): (f32, f32)| b.origin + point(px(x), px(y));
            let trace = |p: &mut PathBuilder| {
                for i in 1..at.len() {
                    let (a, z) = (at[i - 1], at[i]);
                    let third = (z.0 - a.0) / 3.;
                    p.cubic_bezier_to(spot(z), spot((a.0 + third, a.1 + lean[i - 1] * third)), spot((z.0 - third, z.1 - lean[i] * third)));
                }
            };
            if top > 0. {
                let mut p = PathBuilder::fill();
                p.move_to(spot((0., h)));
                p.line_to(spot(at[0]));
                trace(&mut p);
                p.line_to(spot((w, h)));
                p.close();
                if let Ok(p) = p.build() {
                    let mid = between(inks.0, inks.1);
                    window.paint_path(p, linear_gradient(180., linear_color_stop(mid.opacity(top), 0.), linear_color_stop(mid.opacity(0.), 1.)));
                }
            }
            let mut p = PathBuilder::stroke(px(thick));
            p.move_to(spot(at[0]));
            trace(&mut p);
            if let Ok(p) = p.build() {
                window.paint_path(p, linear_gradient(90., linear_color_stop(inks.0, 0.), linear_color_stop(inks.1, 1.)));
            }
            let mut dot = |c: (f32, f32), r: f32, color: Hsla| {
                window.paint_quad(fill(Bounds::new(spot((c.0 - r, c.1 - r)), size(px(2. * r), px(2. * r))), color).corner_radii(px(r)));
            };
            let end = at[at.len() - 1];
            dot(end, 9., inks.1.opacity(0.25));
            dot(end, 4., inks.1);

            let near = move |x: Pixels, at: &[(f32, f32)]| {
                let x = f32::from(x - b.origin.x);
                (0..at.len()).min_by(|i, k| (at[*i].0 - x).abs().total_cmp(&(at[*k].0 - x).abs()))
            };
            let over = hitbox.is_hovered(window).then(|| near(window.mouse_position().x, &at)).flatten();
            if let Some(i) = over {
                let c = at[i];
                window.paint_quad(fill(Bounds::new(spot((c.0 - 0.5, 0.)), size(px(1.), px(h))), text.opacity(0.14)));
                window.paint_quad(fill(Bounds::new(spot((c.0 - 4., c.1 - 4.)), size(px(8.), px(8.))), text).corner_radii(px(4.)));
                let say: SharedString = format!("{}   {}", spots[i].name, show(spots[i].v, &unit)).into();
                let run = TextRun { len: say.len(), font: window.text_style().font(), color: text, background_color: None, underline: None, strikethrough: None };
                let line = window.text_system().shape_line(say, px(12.), &[run], None);
                let wide = f32::from(line.width) + 16.;
                // acima do ponto, ou abaixo se não couber, sem sair do cartão
                let x = (c.0 - wide / 2.).clamp(8., (w + 14. - wide - 8.).max(8.));
                let y = if c.1 > 40. { c.1 - 36. } else { c.1 + 12. };
                window.paint_quad(quad(Bounds::new(spot((x, y)), size(px(wide), px(24.))), px(7.), bubble, px(1.), edge, BorderStyle::Solid));
                let _ = line.paint(spot((x + 8., y + 4.)), px(16.), TextAlign::Left, None, window, cx);
            }
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, _| {
                if phase == DispatchPhase::Bubble && hitbox.is_hovered(window).then(|| near(e.position.x, &at)).flatten() != over {
                    window.refresh();
                }
            });
        },
    )
    .size_full()
}

impl MelvenApp {
    /// `card`: qual cartão da página; sem ele, o da prévia. `edge`: encosta nas bordas do cartão.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_curve(&self, id: SharedString, r: &Recipe, at: usize, wide: f32, edge: bool, card: Option<&str>, ink: Ink, cx: &mut Context<Self>) -> Div {
        let d = ds(cx);
        let b = &r.blocks[at];
        let c = Curve::new(r, b, ((wide / 13.) as usize).clamp(16, POINTS));
        let priced = !b.value.trim().is_empty();
        let unit = match r.table(&b.table).and_then(|t| t.columns.iter().find(|c| Some(&c.id) == b.y.first())) {
            Some(col) if b.unit.is_empty() && !priced => col.unit.clone(),
            _ => b.unit.clone(),
        };
        let now = if priced { r.value(&b.value) } else { c.spots.last().map(|s| s.v) };
        let picks = (c.spans.len() > 1).then(|| {
            let mut all = div().h_flex().flex_none().gap(px(2.)).p(px(2.)).rounded(px(9.)).bg(d.surface_muted);
            for i in &c.spans {
                let (span, on, strong) = (SPANS[*i].0, *i == c.on, d.text_strong);
                let card = card.map(String::from);
                all = all.child(
                    div()
                        .id(SharedString::from(format!("{id}-{span}")))
                        .px(px(9.))
                        .py(px(4.))
                        .rounded(px(7.))
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(if on { d.text_strong } else { d.text_secondary })
                        .map(|s| match on {
                            true if d.dark => s.bg(rgb(0x3a3a3a)),
                            true => s.bg(d.surface_raised).shadow(d.shadow_surface()),
                            false => s.cursor_pointer().hover(move |s| s.text_color(strong)),
                        })
                        .child(SPANS[*i].1)
                        .on_click(cx.listener(move |this, _, _, cx| this.set_span(card.as_deref(), at, span, cx))),
                );
            }
            all
        });
        let big = div()
            .min_w_0()
            .truncate()
            .text_size(px(30.))
            .line_height(px(36.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if now.is_none() { d.text_subtle } else { d.text_strong })
            .child(now.map_or("—".into(), |v| show(v, &unit)));
        let moved = c.change().map(|v| {
            div().h_flex().min_w_0().gap(px(4.)).child(small(signed(v), &d).flex_none().text_color(up_down(v, &d))).child(small(c.words.clone(), &d))
        });
        // num cartão pequeno os botões descem para a linha da variação
        let (above, below) = if wide < 400. { (None, picks) } else { (picks, None) };
        let head = div()
            .relative()
            .v_flex()
            .flex_none()
            .gap(px(2.))
            .children((!b.label.trim().is_empty()).then(|| small(b.label.clone(), &d)))
            .child(div().h_flex().items_center().justify_between().gap(px(12.)).child(big).children(above))
            .child(div().h_flex().items_center().justify_between().gap(px(8.)).min_h(px(16.)).child(div().min_w_0().children(moved)).children(below));
        let high = if b.tall > 0. { b.tall as f32 } else { HIGH };
        let none = if priced { "No price history yet" } else { "Needs at least two numbers" };
        let body = if c.spots.len() > 1 {
            div().relative().flex_1().min_h(px(high)).child(div().absolute().inset_0().child(draw(c.spots, unit, inks(ink, &d), ink, &d)))
        } else {
            div().flex().flex_1().min_h(px(high)).items_center().justify_center().child(small(none, &d))
        };
        div().v_flex().flex_grow(1.).gap(px(8.)).child(head).child(body.when(edge, |s| s.mx(px(-18.))))
    }

    /// Troca o período de uma curva. Fica guardado no cartão.
    fn set_span(&mut self, card: Option<&str>, block: usize, span: &str, cx: &mut Context<Self>) {
        let recipe = match card {
            Some(id) => self.overview.cards.iter_mut().find(|c| c.id == id).map(|c| &mut c.recipe),
            None => self.overview.make.as_mut().map(|m| &mut m.recipe),
        };
        if let Some(b) = recipe.and_then(|r| r.blocks.get_mut(block)) {
            b.span = span.into();
            if card.is_some() {
                self.save_cards();
            }
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::recipe::{Block, Quote, tests::priced};
    use super::{Curve, POINTS, aside, day_of, slopes};
    use crate::ds;

    fn days(from: i64, all: &[f64]) -> Vec<(String, f64)> {
        all.iter().enumerate().map(|(i, p)| (iso(from + i as i64), *p)).collect()
    }

    fn iso(day: i64) -> String {
        let (y, m, d) = ds::civil(day);
        format!("{y}-{m:02}-{d:02}")
    }

    fn quote(days: Vec<(String, f64)>) -> Quote {
        Quote { price: days.last().map(|d| d.1), days, ..Default::default() }
    }

    fn block(value: &str, span: &str) -> Block {
        Block { kind: "curve".into(), value: value.into(), unit: "R$".into(), span: span.into(), ..Default::default() }
    }

    #[test]
    fn days_go_both_ways() {
        for day in [-1, 0, 59, 60, 11016, 19782, 20815] {
            assert_eq!(day_of(&iso(day)), Some(day));
        }
        assert_eq!(day_of("2026-12"), day_of("2026-12-01"));
        assert_eq!((day_of("Jan"), day_of("2026-13-01"), day_of("26-1-1"), day_of("")), (None, None, None, None));
    }

    /// 100 PETR4, 1200 dólares e 40 VALE3 a um preço digitado.
    #[test]
    fn the_past_uses_todays_amounts() {
        let mut r = priced();
        // o dólar começa dois dias depois: a linha também
        r.tables[0].quotes.insert("stock:PETR4".into(), quote(days(1000, &[10., 20., 30., 40., 50.])));
        r.tables[0].quotes.insert("currency:USD-BRL".into(), quote(days(1002, &[5., 5., 6.])));
        let b = block("sum(ativos.valor)", "");
        let c = Curve::new(&r, &b, POINTS);
        let fixed = 40. * 55.09;
        assert_eq!(c.spots.iter().map(|s| (s.x, s.v)).collect::<Vec<_>>(), [(1002, 3000. + 6000. + fixed), (1003, 4000. + 6000. + fixed), (1004, 5000. + 7200. + fixed)]);
        assert_eq!(c.spots.last().unwrap().v, r.value(&b.value).unwrap());
        assert_eq!((c.spans.as_slice(), c.words.as_str()), (&[0][..], "since Sep 29"));
        assert_eq!(aside(&r, &b), (true, vec![]));
        // um preço só é o próprio preço, com todos os dias dele
        let one = block("at(ativos.preco, \"PETR4\")", "");
        assert_eq!((Curve::new(&r, &one, POINTS).spots.len(), aside(&r, &one)), (5, (false, vec![])));
        // sem passado, o dólar sai da linha inteira e o cartão diz
        r.tables[0].quotes.get_mut("currency:USD-BRL").unwrap().days.clear();
        let c = Curve::new(&r, &b, POINTS);
        assert_eq!((c.spots.len(), c.spots[4].v), (5, 5000. + fixed));
        assert_eq!(aside(&r, &b), (true, vec!["Dólar"]));
    }

    #[test]
    fn a_day_without_trade_keeps_the_price() {
        let mut r = priced();
        r.tables[0].quotes.insert("stock:PETR4".into(), quote(vec![(iso(1000), 10.), (iso(1003), 40.)]));
        r.tables[0].quotes.insert("currency:USD-BRL".into(), quote(days(1000, &[1., 1., 1., 1.])));
        let c = Curve::new(&r, &block("at(ativos.preco, \"PETR4\") + at(ativos.preco, \"Dólar\")", ""), POINTS);
        assert_eq!(c.spots.iter().map(|s| s.v).collect::<Vec<_>>(), [11., 11., 11., 41.]);
    }

    #[test]
    fn the_periods_fit_the_days() {
        let year: Vec<f64> = (0..366).map(|i| 100. + i as f64).collect();
        let mut r = priced();
        r.tables[0].quotes.insert("stock:PETR4".into(), quote(days(1000, &year)));
        let see = |span: &str| Curve::new(&r, &block("at(ativos.preco, \"PETR4\")", span), POINTS);
        let (two, three, all) = (see("2w"), see("3m"), see("1y"));
        assert_eq!((two.spots.len(), two.words.as_str(), two.spans.as_slice()), (15, "in two weeks", &[0, 1, 2][..]));
        assert_eq!((three.spots.len(), three.spots[0].v), (POINTS, 100. + 365. - 91.));
        assert_eq!((all.words.as_str(), all.spots[0].v, all.spots[POINTS - 1].v, all.change()), ("in a year", 100., 465., Some(365.)));
        let t = std::time::Instant::now();
        (0..100).for_each(|_| drop(see("1y")));
        println!("CURVA {:?}", t.elapsed() / 100);
    }

    #[test]
    fn typed_numbers_make_a_curve() {
        let mut r = priced();
        let t = &mut r.tables[0];
        (t.assets, t.quotes) = Default::default();
        t.columns[2].live.clear();
        let row = |name: &str, v: &str| vec![name.to_string(), String::new(), v.to_string(), String::new()];
        t.rows = vec![row("2026-03-01", "300"), row("2026-01", "100"), row("2026-02-01", "200"), row("2026-04-01", "")];
        let b = Block { kind: "curve".into(), table: "ativos".into(), x: "ativo".into(), y: vec!["preco".into()], ..Default::default() };
        r.blocks = vec![b.clone()];
        r.check().unwrap();
        // fora de ordem; por mês não há o que ver em duas semanas
        let c = Curve::new(&r, &b, POINTS);
        assert_eq!(c.spots.iter().map(|s| s.v).collect::<Vec<_>>(), [100., 200., 300.]);
        assert_eq!((c.spans.as_slice(), c.words.as_str()), (&[1][..], "since Jan 1"));
        // sem datas, vale a ordem em que estão
        r.tables[0].rows = vec![row("Seg", "3"), row("Ter", "1")];
        let c = Curve::new(&r, &b, POINTS);
        assert_eq!((c.spots.len(), c.spots[0].v, c.spans.len(), c.words.as_str()), (2, 3., 0, "since Seg"));
        r.tables[0].rows.clear();
        assert!(Curve::new(&r, &b, POINTS).change().is_none());
    }

    #[test]
    fn the_curve_never_overshoots() {
        let p = [(0., 10.), (1., 10.), (2., 50.), (3., 50.), (4., 20.)];
        assert_eq!(slopes(&p)[..4], [0., 0., 0., 0.]);
        assert!(slopes(&[(0., 1.)]) == [0.] && slopes(&[]).is_empty());
    }
}
