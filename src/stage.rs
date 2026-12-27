//! A escolha do agente de uma conversa nova: cada um num orbe da cor dele, com o logo dentro do
//! vidro. O orbe aqui é do agente, e não de Settings > Companions; só a peça de vidro é a escolhida.
use crate::ds::{Variant, agent_logo_orb, agent_name, button, ds};
use crate::pets::{self, Canvas, Cast, Light, LookKey, Pose, orbs};
use crate::room::back_color;
use crate::{AGENTS, MelvenApp};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

const N: usize = AGENTS.len();
/// Na ordem de `AGENTS`.
const COLORS: [&str; N] = ["e2714a", "2f8cff", "6f6bff", "c9ccd2"];
/// A cena vai do título até o botão.
const HIGH: f32 = 470.;
/// Onde os orbes pousam.
const FEET: f32 = 296.;
/// Meia largura de um orbe, parado e com o mouse em cima.
const SIZE: (f32, f32) = (64., 75.);
/// Entre um e outro, quando há lugar.
const STEP: f32 = 176.;
/// Sem ser desenhada por este tempo, a cena para.
const GONE: Duration = Duration::from_millis(600);

type Looks = [Option<Arc<Cast>>; N];

type Frame = (Arc<RenderImage>, f32, [(f32, f32); N]);

#[derive(Default)]
pub struct Stage {
    over: Option<usize>,
    /// quanto cada um está aceso, de 0 a 1
    lit: [f32; N],
    /// a última vez em que a tela apareceu
    seen: Cell<Option<Instant>>,
    wide: Rc<Cell<f32>>,
    alive: bool,
    looks: Looks,
    /// para qual peça e tamanho `looks` foi pedido
    made: Option<LookKey>,
    /// a cena, a largura dela e o meio de cada orbe
    frame: Option<Frame>,
}

/// (distância entre eles, meio do primeiro)
fn seats(wide: f32) -> (f32, f32) {
    let step = STEP.min((wide - 16.) / N as f32).max(1.);
    (step, wide / 2. - step * (N as f32 - 1.) / 2.)
}

struct Scene {
    wide: f32,
    k: f32,
    back: [u8; 3],
    /// (pose na tela, quanto está aceso, quanto já entrou)
    all: [(Pose, f32, f32); N],
    looks: Looks,
}

impl Scene {
    fn draw(self) -> Arc<RenderImage> {
        let k = self.k;
        let mut c = Canvas::new((self.wide * k).round() as u32, (HIGH * k).round() as u32, Some(self.back));
        let light = |i: usize| {
            let (p, lit, shown) = &self.all[i];
            let r = SIZE.0 * (2.9 + 0.7 * lit) * (1. + 0.04 * (p.t * 0.9 + i as f32 * 1.7).sin());
            Light { x: p.x * k, y: (p.y - p.z * 1.1) * k, r: r * k, hex: COLORS[i], strength: (0.42 + 0.68 * lit) * shown }
        };
        // o aceso por último: a cor dele fica por cima das vizinhas
        let mut order: Vec<usize> = (0..N).collect();
        order.sort_by(|a, b| self.all[*a].1.total_cmp(&self.all[*b].1));
        c.lights(&order.iter().map(|i| light(*i)).collect::<Vec<_>>());
        c.dots((self.wide / 2. * k, (FEET - 60.) * k), (self.wide * 0.52 * k, 230. * k, 200. * k), &[], k);
        for i in order {
            if let Some(look) = &self.looks[i] {
                let p = &self.all[i].0;
                c.show(look, &Pose { x: p.x * k, y: p.y * k, z: p.z * k, ..*p });
            }
        }
        c.image()
    }
}

impl MelvenApp {
    fn enter(&self, i: usize) -> f32 {
        self.fx.show_after(&format!("pick-{i}"), true, 420, 60 * i as u64).unwrap_or(1.)
    }

    /// Monta os orbes fora da tela, se mudou a peça, o tema ou a escala.
    fn make_stage(&mut self, k: f32, cx: &mut Context<Self>) {
        let theme = if ds(cx).dark { "dark" } else { "light" };
        let key = |hex: &str| -> LookKey { (format!("orb-{}", orbs::chosen()), hex.into(), theme.into(), (SIZE.1 * k / orbs::RADIUS).ceil() as u32) };
        let first = key(COLORS[0]);
        if self.stage.made.as_ref() == Some(&first) {
            return;
        }
        self.stage.made = Some(first.clone());
        let keys = COLORS.map(key);
        cx.spawn(async move |this, cx| {
            let looks = cx.background_executor().spawn(async move { keys.map(|k| Some(Arc::new(pets::cast(&k)))) }).await;
            let _ = this.update(cx, |me, _| {
                if me.stage.made.as_ref() == Some(&first) {
                    me.stage.looks = looks;
                }
            });
        })
        .detach();
    }

    /// Mantém a cena andando enquanto a escolha aparece.
    pub(crate) fn keep_stage_alive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = |s: &Stage| s.seen.get().is_some_and(|at| at.elapsed() < GONE);
        if self.stage.alive || !shown(&self.stage) {
            return;
        }
        self.stage.alive = true;
        cx.spawn_in(window, async move |this, cx| {
            let born = Instant::now();
            let mut before = born;
            loop {
                let begun = Instant::now();
                let dt = (begun - before).as_secs_f32().min(0.05);
                before = begun;
                let next = this.update_in(cx, |me, window, cx| {
                    if !shown(&me.stage) {
                        return None;
                    }
                    let k = window.scale_factor();
                    me.make_stage(k, cx);
                    let wide = me.stage.wide.get();
                    let (step, x0) = seats(wide);
                    let fit = (step / STEP).min(1.);
                    let mut busy = false;
                    let all = std::array::from_fn(|i| {
                        let shown = me.enter(i + 1);
                        let lit = &mut me.stage.lit[i];
                        let to = (me.stage.over == Some(i)) as u8 as f32;
                        *lit += (to - *lit) * (dt * 11.).min(1.);
                        busy |= shown < 1. || (to - *lit).abs() > 0.004;
                        let t = (begun - born).as_secs_f32();
                        let glow = orbs::Glow { heart: 0.1 + 0.36 * *lit, beat: 0.5 + 0.2 * (t * 2.2).sin(), ..Default::default() };
                        let z = (SIZE.0 + (SIZE.1 - SIZE.0) * *lit) / orbs::RADIUS * fit;
                        let p = Pose { x: x0 + step * i as f32, y: FEET + 16. * (1. - shown), z, t: t + i as f32 * 1.3, dim: 1. - shown, glow, ..Default::default() };
                        (p, *lit, shown)
                    });
                    let scene = Scene { wide, k, back: back_color(&ds(cx)), all, looks: me.stage.looks.clone() };
                    let fps = if busy { 60. } else if window.is_window_active() { 30. } else { 15. };
                    Some((scene, Duration::from_secs_f32(1. / fps)))
                });
                let Ok(Some((scene, wait))) = next else { break };
                if scene.wide > 60. {
                    let wide = scene.wide;
                    let k = scene.k;
                    let mids = std::array::from_fn(|i| {
                        let p = &scene.all[i].0;
                        (p.x, p.y - orbs::middle(&Pose { x: p.x * k, ..*p }))
                    });
                    let image = cx.background_executor().spawn(async move { scene.draw() }).await;
                    let ok = this.update_in(cx, |me, window, cx| {
                        // cada quadro ocupa a placa de vídeo até ser solto
                        if let Some((old, ..)) = me.stage.frame.replace((image, wide, mids)) {
                            cx.drop_image(old, Some(window));
                        }
                        cx.notify();
                    });
                    if ok.is_err() {
                        break;
                    }
                }
                smol::Timer::after(wait.saturating_sub(begun.elapsed()).max(Duration::from_millis(1))).await;
            }
            let _ = this.update_in(cx, |me, window, cx| {
                let old = std::mem::take(&mut me.stage);
                if let Some((old, ..)) = old.frame {
                    cx.drop_image(old, Some(window));
                }
            });
        })
        .detach();
    }

    pub(crate) fn render_picker(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let d = ds(cx);
        self.stage.seen.set(Some(Instant::now()));
        let wide = self.stage.wide.get();
        let (step, x0) = seats(wide);
        let (cell, me) = (self.stage.wide.clone(), cx.entity_id());
        let measure = canvas(
            move |bounds, window, _| {
                let now = f32::from(bounds.size.width);
                if cell.replace(now) != now {
                    window.on_next_frame(move |_, cx| cx.notify(me));
                }
            },
            |_, _, _, _| {},
        );
        let title = div()
            .absolute()
            .top(px(36.))
            .left_0()
            .right_0()
            .text_center()
            .opacity(self.enter(0))
            .text_size(px(24.))
            .line_height(px(32.))
            .text_color(d.text_strong)
            .child("Who do you want to work with?");
        let mut stage = div().relative().flex_none().w(px(wide)).h(px(HIGH));
        if let Some((image, w, mids)) = &self.stage.frame {
            // presa ao centro: enquanto um painel desliza, a cena é a de um quadro atrás
            let shift = (wide - w) / 2.;
            stage = stage.child(img(ImageSource::Render(image.clone())).absolute().top_0().left(px(shift)).w(px(*w)).h(px(HIGH)).object_fit(ObjectFit::Fill));
            for (i, (x, y)) in mids.iter().enumerate() {
                let side = (38. + 7. * self.stage.lit[i]) * (step / STEP).clamp(0.6, 1.);
                let logo = agent_logo_orb(AGENTS[i], side);
                stage = stage.child(div().absolute().left(px(shift + x - side / 2.)).top(px(y - side / 2.)).opacity(self.enter(i + 1)).child(logo));
            }
        }
        stage = stage.child(title);
        for (i, agent) in AGENTS.into_iter().enumerate() {
            let t = self.enter(i + 1);
            let lit = self.stage.lit[i];
            let label = div()
                .absolute()
                .top(px(FEET + 22. - 150.))
                .left_0()
                .right_0()
                .v_flex()
                .items_center()
                .px(px(4.))
                .opacity(t)
                .child(
                    div()
                        .max_w_full()
                        .truncate()
                        .text_size(px(15.))
                        .line_height(px(22.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(d.text_primary.opacity(0.8 + 0.2 * lit))
                        .child(agent_name(agent).to_string()),
                );
            stage = stage.child(
                div()
                    .id(("agent", i))
                    .absolute()
                    // do alto do orbe até o nome
                    .top(px(150.))
                    .left(px(x0 + step * (i as f32 - 0.5)))
                    .w(px(step))
                    .h(px(FEET + 58. - 150.))
                    .cursor_pointer()
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if *over {
                            this.stage.over = Some(i);
                        } else if this.stage.over == Some(i) {
                            this.stage.over = None;
                        }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| this.pick_agent(agent, window, cx)))
                    .child(label),
            );
        }
        let configure = button("configure", "Configure agents", Some("sliders"), Variant::Ghost, &d)
            .opacity(self.enter(N + 1))
            .on_click(cx.listener(|this, _, _, cx| this.open_settings(1, cx)));
        let stage = stage.child(div().absolute().top(px(FEET + 92.)).left_0().right_0().flex().justify_center().child(configure));
        div()
            .relative()
            .v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            // o contorno da sidebar é uma sombra de 1 px para fora dela
            .mx(px(1.))
            .items_center()
            .justify_center()
            .overflow_hidden()
            .child(measure.absolute().size_full())
            .child(stage)
    }
}

#[cfg(test)]
mod tests {
    use super::{AGENTS, COLORS, STEP, seats};

    #[test]
    fn every_agent_has_a_place() {
        assert!(COLORS.iter().all(|c| u32::from_str_radix(c, 16).is_ok()));
        for wide in [280., 455., 1000., 2000.] {
            let (step, x0) = seats(wide);
            assert!(step <= STEP && x0 - step / 2. >= 7.9, "{wide}");
            assert!((x0 + step * (AGENTS.len() as f32 - 1.) / 2. - wide / 2.).abs() < 0.01);
        }
    }
}
