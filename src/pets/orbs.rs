//! Os orbes de vidro: a outra aparência de quem está na sala. As três peças em cinza foram feitas pelo
//! Codex; a cor, a refração e a luz são calculadas aqui. O vidro já colorido fica pronto
//! uma vez por cor e tamanho, e a cada quadro só a luz de dentro é calculada.
use super::{Canvas, GRAIN, Pose, color, sample};
use gpui_kit::RenderImage;
use image::imageops::{self, FilterType};
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};

/// Uma peça e o tamanho do núcleo escuro dela, em relação ao orbe.
struct Style {
    name: &'static str,
    core: f32,
    png: &'static [u8],
}

static STYLES: [Style; 3] = [
    Style { name: "Smooth", core: 0.765, png: include_bytes!("../../assets/orbs/smooth.png") },
    Style { name: "Glass", core: 0.73, png: include_bytes!("../../assets/orbs/glass.png") },
    Style { name: "Soft", core: 0.75, png: include_bytes!("../../assets/orbs/soft.png") },
];

static CHOSEN: AtomicUsize = AtomicUsize::new(1);

pub fn names() -> [&'static str; 3] {
    [0, 1, 2].map(|i| STYLES[i].name)
}

pub fn chosen() -> usize {
    CHOSEN.load(Ordering::Relaxed)
}

pub fn choose(i: usize) {
    CHOSEN.store(i.min(STYLES.len() - 1), Ordering::Relaxed);
}

/// A escolha guardada; um nome desconhecido não muda nada.
pub fn choose_named(name: &str) {
    if let Some(i) = names().iter().position(|n| *n == name) {
        choose(i);
    }
}

/// Quanto há de cada luz.
#[derive(Clone, Copy, Default, Debug)]
pub struct Glow {
    /// falando: nasce no meio
    pub heart: f32,
    /// pensando: duas luzes dão a volta
    pub seek: f32,
    /// ouvindo: a borda do núcleo
    pub rim: f32,
    /// chamando você
    pub call: f32,
    /// a voz, de 0 a 1
    pub beat: f32,
    /// onde as duas luzes estão
    pub spin: f32,
}

/// Raio do orbe e altura do meio dele, em unidades do desenho.
pub const RADIUS: f32 = 0.92;
const HIGH: f32 = 1.12;
/// Até onde vai a tabela de luz, e quantos passos ela tem por unidade.
const TOP: f32 = 4.;
const STEPS: f32 = 128.;
/// O mapa da casca passa de 1.
const SHELL: f32 = 2.;

pub struct Orb {
    side: usize,
    r: f32,
    glass: Vec<u32>,
    /// quanto da luz chega a cada ponto: núcleo, borda do núcleo e casca
    reach: Vec<u32>,
    /// para cada força de luz, a cor dela e quanto entra de branco
    table: Vec<([f32; 3], f32)>,
    halo: u32,
}

type Rgb = [f32; 3];

/// Gira o matiz sem mudar o cinza.
pub(super) fn hue([r, g, b]: Rgb, a: f32) -> Rgb {
    let (sin, cos) = a.sin_cos();
    let (sin, k) = (sin * 0.57735, (r + g + b) / 3. * (1. - cos));
    [r * cos + (b - g) * sin + k, g * cos + (r - b) * sin + k, b * cos + (g - r) * sin + k].map(|v| v.clamp(0., 1.))
}

pub(super) fn gray([r, g, b]: Rgb) -> f32 {
    r * 0.3 + g * 0.59 + b * 0.11
}

pub(super) fn soft(from: f32, to: f32, v: f32) -> f32 {
    let v = ((v - from) / (to - from)).clamp(0., 1.);
    v * v * (3. - 2. * v)
}

pub(super) fn blend(a: Rgb, b: Rgb, k: f32) -> Rgb {
    std::array::from_fn(|n| a[n] + (b[n] - a[n]) * k)
}

/// O quanto ele flutua agora, em unidades do desenho.
fn floating(o: &Pose) -> f32 {
    (o.t * 1.1 + o.x * 0.01).sin() * 0.035
}

/// A altura do meio dele, a partir do chão. `o.x` é o da tela, como em `Canvas::orb`.
pub fn middle(o: &Pose) -> f32 {
    (HIGH + floating(o)) * o.z
}

/// Monta um orbe para ser desenhado com até `z` pontos por unidade. Chamar fora da tela.
pub fn make(style: usize, hex: &str, dark: bool, z: f32) -> Orb {
    let style = &STYLES[style.min(STYLES.len() - 1)];
    let r = (z * RADIUS).max(4.);
    let side = (r * 2.).ceil() as usize + 4;
    let n = (r * 2.).round() as u32;
    let map = image::load_from_memory_with_format(style.png, image::ImageFormat::Png).map(|i| i.into_luma8()).unwrap_or_default();
    let map = if map.width() > 0 { imageops::resize(&map, n, n, FilterType::Triangle) } else { image::GrayImage::new(n, n) };
    let light = |x: f32, y: f32| {
        // a peça ocupa o quadrado inteiro; `y` cresce para cima
        let (u, v) = (((x * 0.5 + 0.5) * n as f32 - 0.5).clamp(0., n as f32 - 1.), ((0.5 - y * 0.5) * n as f32 - 0.5).clamp(0., n as f32 - 1.));
        let (i, j) = (u as u32, v as u32);
        let get = |i: u32, j: u32| map.get_pixel(i.min(n - 1), j.min(n - 1)).0[0] as f32 / 255.;
        let (fu, fv) = (u.fract(), v.fract());
        let up = get(i, j) + (get(i + 1, j) - get(i, j)) * fu;
        let low = get(i, j + 1) + (get(i + 1, j + 1) - get(i, j + 1)) * fu;
        up + (low - up) * fv
    };
    let [b, g, red] = color(hex);
    let col = [red, g, b];
    // para que lado o matiz clareia: a luz sai embaixo com a cor vizinha mais clara
    let way = if gray(hue(col, 0.35)) > gray(hue(col, -0.35)) { 1. } else { -1. };
    let around = hue(col, -way * 0.85);
    let pack = |c: [f32; 4]| u32::from_le_bytes(c.map(|v| (v.clamp(0., 1.) * 255.).round() as u8));
    let (mut glass, mut reach) = (vec![0; side * side], vec![0; side * side]);
    for (at, (glass, reach)) in glass.iter_mut().zip(&mut reach).enumerate() {
        let x = ((at % side) as f32 + 0.5 - side as f32 / 2.) / r;
        let y = -((at / side) as f32 + 0.5 - side as f32 / 2.) / r;
        let far = x.hypot(y);
        let cover = ((1. - far) * r + 0.5).clamp(0., 1.);
        if cover == 0. {
            continue;
        }
        // cada cor entorta um pouco diferente no vidro: franjas nas bordas, como num prisma
        let bend = 0.003 + 0.011 * far * far * far;
        let s = light(x, y);
        let raw = [light(x * (1. - bend), y * (1. - bend)), s, light(x * (1. + bend), y * (1. + bend))];
        let k = far / style.core;
        let inner = 1. - soft(0.9, 1.03, k);
        let shell = 1. - inner;
        // mais escuro em cima, e a luz junta embaixo; os reflexos claros ficam
        let down = 1. - soft(-0.95, 0.75, y);
        let deep = s.powf(1.7) * (0.5 + 0.75 * down);
        let lum = deep + (s - deep) * soft(0.62, 0.95, s) * 0.8 + inner * (0.03 + soft(-0.5, 0.75, y) * 0.07);
        // o matiz anda pelo vidro
        let turn = way * (-0.55 + 0.97 * down + 0.16 * (y.atan2(x) * 2. + far * 6. + 0.8).sin() * shell);
        let tint = hue(col, turn);
        // vidro claro tem pouca cor; ela se junta onde ele é mais grosso
        let tint = blend(tint, [gray(tint) * 0.6 + 0.28; 3], shell * (0.24 - 0.16 * down));
        // reflexos são do ambiente, não do vidro: quentes de um lado, frios do outro
        let env = blend([1., 0.87, 0.74], [0.76, 0.89, 1.], soft(-0.8, 0.8, x + y * 0.25));
        let body = soft(0.02, 0.78, lum) * 1.05;
        let c = blend(tint.map(|v| v * body), env, soft(0.5, 1.02, lum) * 0.88);
        let glint = soft(0.36, 0.85, s) * (1. - down) * shell * 0.2;
        let mean = raw.iter().sum::<f32>() / 3.;
        let (pearl, ir) = ((0.012 + 0.018 * shell) * (0.4 + lum), far * 9. + x * 2. - y * 3.);
        let rest = inner * soft(-0.35, 0.8, y) * 0.1;
        // no fundo claro, um contorno fino segura a borda
        let line = if dark { 1. } else { 1. - 0.34 * soft(0.93, 1., far) };
        // a casca deixa passar um pouco do fundo
        let a = (1. - 0.2 * shell * (1. - soft(0.2, 0.75, lum)) * (1. - soft(0.9, 1., far))) * cover;
        let c: Rgb = std::array::from_fn(|n| {
            let v = c[n] + env[n] * glint + (raw[n] - mean) * 0.7 + (ir + 2.1 * n as f32).sin() * pearl + around[n] * rest;
            v.clamp(0., 1.) * line * a
        });
        *glass = pack([c[2], c[1], c[0], a]);
        let edge = (-((k - 0.9) / 0.24).powi(2)).exp() * inner;
        *reach = pack([inner, edge, shell * (0.25 + lum) * (0.6 + 0.7 * down) / SHELL, 1.]);
    }
    let table = (0..=(TOP * STEPS) as usize)
        .map(|n| {
            let e = n as f32 / STEPS;
            // perto da luz a cor é a escolhida; longe, a vizinha
            let [r, g, b] = blend(hue(col, way * 0.3 * (1. - e)), [1.; 3], 0.1);
            ([b, g, r].map(|v| v * 255.), e.min(1.2).powi(2) * 0.3 * 255.)
        })
        .collect();
    let [r_, g, b] = blend(col, [1.; 3], if dark { 0.25 } else { 0. });
    Orb { side, r, glass, reach, table, halo: pack([b, g, r_, 1.]) }
}

impl Canvas {
    pub fn orb(&mut self, orb: &Orb, o: &Pose) {
        let g = &o.glow;
        self.dim = (o.dim * 256.) as u32;
        let call = g.call * (0.5 + 0.5 * (o.t * 2.4).sin());
        let lit = g.heart * (0.4 + 0.9 * g.beat) + call * 0.95;
        // cresce um nada quando fala
        let float = floating(o);
        let r = o.z * RADIUS * (0.97 + 0.01 * (o.t * 1.5).sin() + g.heart * 0.018 * g.beat);
        let (cx, cy) = (o.x, o.y - (HIGH + float) * o.z);
        self.shadow(o.x, o.y, (0.72 - float) * o.z, 0.13 * o.z, 0.26 - float * 1.5);
        // um halo fraco, quando a luz sai do vidro
        let out = call * 0.34 + g.heart * g.beat * 0.16;
        if out > 0.004 {
            let tint = orb.halo.to_le_bytes();
            let wide = r * 1.3;
            self.blob(cx, cy, wide, wide, [tint[0], tint[1], tint[2]].map(|v| v as f32 / 255.), |p| {
                let far = p.sqrt() * 1.3;
                // por baixo do vidro também, para não ficar um vão na borda
                if far < 0.94 { 0. } else { (-(far - 1.).max(0.) * 9.).exp() * out * (1. - soft(1.12, 1.3, far)) }
            });
        }
        let (x0, x1) = (((cx - r - 1.).floor() as i32).max(0), ((cx + r + 1.).ceil() as i32).min(self.w));
        let (y0, y1) = (((cy - r - 1.).floor() as i32).max(0), ((cy + r + 1.).ceil() as i32).min(self.h));
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        // cada luz redonda é uma curva por linha vezes uma por coluna
        let (spin, late) = (g.spin, g.spin * 0.7 + 2.6);
        let spots = [
            (0., -0.05, 0.24 + 0.14 * lit, lit * 0.62),
            (0., -0.1, 0.62, lit * 0.6),
            (spin.cos() * 0.3, spin.sin() * 0.165, 0.4, g.seek * 0.55),
            (late.cos() * 0.27, late.sin() * 0.216, 0.34, g.seek * 0.42),
        ];
        let bell = |v: f32, w: f32| (-(v / w) * (v / w)).exp();
        let across: Vec<[f32; 4]> = (x0..x1).map(|i| spots.map(|(x, _, w, _)| bell((i as f32 + 0.5 - cx) / r - x, w))).collect();
        let rim = g.rim * (0.3 + 0.7 * g.beat) * 0.5;
        let shell = (lit * 0.5 + g.seek * 0.1 + g.rim * g.beat * 0.2) * SHELL / 255.;
        let (step, mid) = (orb.r / r, orb.side as f32 / 2. - 0.5);
        for j in y0..y1 {
            let dy = j as f32 + 0.5 - cy;
            let down = spots.map(|(_, y, w, force)| bell(-dy / r - y, w) * force);
            let half = ((r + 1.).powi(2) - dy * dy).max(0.).sqrt();
            let (from, to) = (((cx - half).floor() as i32).max(x0), ((cx + half).ceil() as i32).min(x1));
            for i in from..to {
                let (u, v) = ((i as f32 + 0.5 - cx) * step + mid, dy * step + mid);
                let glass = sample(orb.side, orb.side, &orb.glass, u, v);
                let a = glass >> 24;
                if a == 0 {
                    continue;
                }
                let reach = sample(orb.side, orb.side, &orb.reach, u, v).to_le_bytes();
                let x = &across[(i - x0) as usize];
                let e = (x[0] * down[0] + x[1] * down[1] + x[2] * down[2] + x[3] * down[3]) * reach[0] as f32 / 255. + rim * reach[1] as f32 / 255.;
                let (warm, white) = &orb.table[((e * STEPS) as usize).min(orb.table.len() - 1)];
                let force = e + shell * reach[2] as f32;
                let k = a as f32 / 255.;
                let c = glass.to_le_bytes();
                // o grão tira os degraus da luz, que é bem macia
                let grain = GRAIN[((j & 63) * 64 + (i & 63)) as usize] * (force * 60.).min(1.);
                let v = |n: usize| (c[n] as f32 + (warm[n] * force + white) * k + grain).min(a as f32) as u8;
                self.over((j * self.w + i) as usize, u32::from_le_bytes([v(0), v(1), v(2), a as u8]));
            }
        }
    }
}

/// Uma miniatura cinza de cada peça, para a lista do Settings.
pub fn thumb(i: usize, dark: bool) -> Arc<RenderImage> {
    static ALL: LazyLock<Vec<Arc<RenderImage>>> = LazyLock::new(|| {
        (0..STYLES.len() * 2).map(|n| portrait(&make(n / 2, "b4b8be", n % 2 == 1, 48.), 96)).collect()
    });
    ALL[i.min(STYLES.len() - 1) * 2 + dark as usize].clone()
}

/// Um orbe parado, enchendo o quadrado.
pub fn portrait(orb: &Orb, side: u32) -> Arc<RenderImage> {
    let mut c = Canvas::new(side, side, None);
    let n = side as f32;
    let z = n * 0.47 / RADIUS;
    let glow = Glow { heart: 0.22, beat: 0.5, ..Default::default() };
    // sem o chão à vista: a sombra ficaria cortada
    c.orb(orb, &Pose { x: n / 2., y: n / 2. + HIGH * z, z, glow, ..Default::default() });
    c.image()
}

/// Um passo das luzes na direção de `to`. `voice` é a voz agora.
pub fn step(now: &mut Glow, to: Glow, turn: f32, voice: f32, dt: f32) {
    let k = 1. - (-dt * 4.5).exp();
    for (v, to) in [(&mut now.heart, to.heart), (&mut now.seek, to.seek), (&mut now.rim, to.rim), (&mut now.call, to.call)] {
        *v += (to - *v) * k;
    }
    now.beat += (voice - now.beat) * (1. - (-dt * 14.).exp());
    now.spin = (now.spin + turn * dt) % (TAU * 10.);
}

#[cfg(test)]
mod tests {
    use super::super::COLORS;
    use super::*;

    fn at(px: &[u32], side: usize, x: f32, y: f32) -> [i32; 4] {
        let to = |v: f32| ((v * 0.5 + 0.5) * side as f32) as usize;
        px[to(-y) * side + to(x)].to_le_bytes().map(|v| v as i32)
    }

    #[test]
    fn every_orb_is_coloured_glass() {
        for style in 0..STYLES.len() {
            for (hex, name) in COLORS {
                let o = make(style, hex, true, 60.);
                assert!(at(&o.glass, o.side, 0., 0.)[3] == 255 && o.glass[0] == 0, "{name}");
                // cor já multiplicada: nunca passa da transparência
                assert!(o.glass.iter().all(|p| { let c = p.to_le_bytes(); c[..3].iter().all(|v| *v <= c[3]) }), "{name}");
            }
        }
        // o tom muda de cima para baixo, e a luz acende o meio
        let o = make(1, "ff6a13", true, 100.);
        let low = at(&o.glass, o.side, 0., -0.88);
        assert!(low[2] > low[0] + 40, "{low:?}");
        let look = |glow| {
            let mut c = Canvas::new(300, 300, Some([0x17; 3]));
            c.orb(&o, &Pose { x: 150., y: 270., z: 100., glow, ..Default::default() });
            c.px[158 * 300 + 150].to_le_bytes().map(|v| v as i32)
        };
        let (off, on) = (look(Glow::default()), look(Glow { heart: 1., beat: 1., ..Default::default() }));
        assert!(on[2] > off[2] + 150, "{off:?} {on:?}");
        // fora da tela e minúsculo também não quebra
        let mut c = Canvas::new(40, 40, None);
        c.orb(&make(9, "x", false, 1.), &Pose { x: -20., y: 60., z: 30., ..Default::default() });
    }

    #[test]
    fn lights_slide_from_one_state_to_the_other() {
        let mut g = Glow::default();
        for _ in 0..120 {
            step(&mut g, Glow { heart: 1., ..Default::default() }, 0.4, 0.5, 1. / 60.);
        }
        assert!(g.heart > 0.99 && g.seek == 0. && (g.beat - 0.5).abs() < 0.01 && g.spin > 0.7);
    }

    /// `FOTO=/pasta cargo test orbs_photo -- --ignored --nocapture` grava uma foto e mede um quadro.
    #[test]
    #[ignore]
    fn orbs_photo() {
        let dir = std::env::var("FOTO").unwrap();
        for dark in [true, false] {
            let colors = ["b4b8be", "ff6a13", "12b886", "8f5bff", "1a80ff"];
            let born = std::time::Instant::now();
            let all: Vec<_> = (0..15).map(|n| make(n / 5, colors[n % 5], dark, 100.)).collect();
            println!("montar: {:.1} ms cada", born.elapsed().as_secs_f64() * 1000. / 15.);
            let state = |n: usize| match n % 5 {
                0 => Glow { heart: 0.07, beat: 0.5, ..Default::default() },
                1 => Glow { rim: 1., beat: 0.8, ..Default::default() },
                2 => Glow { seek: 1., spin: 1.2, ..Default::default() },
                3 => Glow { heart: 1., beat: 0.8, ..Default::default() },
                _ => Glow { heart: 0.1, call: 1., ..Default::default() },
            };
            let mut c = Canvas::new(1150, 700, Some(if dark { [0x17; 3] } else { [0xfc; 3] }));
            let start = std::time::Instant::now();
            for (n, o) in all.iter().enumerate() {
                c.orb(o, &Pose { x: 120. + 228. * (n % 5) as f32, y: 220. + 230. * (n / 5) as f32, z: 100., t: 0.6, glow: state(n), ..Default::default() });
            }
            println!("quadro: {:.2} ms por orbe", start.elapsed().as_secs_f64() * 1000. / 15.);
            let mut bytes = c.image().as_bytes(0).unwrap().to_vec();
            bytes.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
            image::save_buffer(format!("{dir}/orbs-{dark}.png"), &bytes, 1150, 700, image::ColorType::Rgba8).unwrap();
        }
    }
}
