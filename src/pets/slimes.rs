//! Os slimes: gotas de geleia, a terceira aparência de quem está na sala. Os corpos em cinza foram
//! feitos pelo Codex; a cor, a luz e o balanço são calculados aqui. O corpo colorido
//! fica pronto uma vez por cor e tamanho; a cada quadro ele só é entortado e iluminado.
use super::orbs::{blend, gray, hue, soft};
use super::{Canvas, GRAIN, Pose, color, sample};
use gpui_kit::RenderImage;
use image::imageops::{self, FilterType};
use std::sync::{Arc, LazyLock};

/// Os formatos, para o Customize.
pub const SHAPES: [(&str, &str); 3] = [("dome", "Dome"), ("drop", "Drop"), ("melting", "Melting")];

/// Metade da largura, altura e altura do rosto, na medida da imagem (de -1 a 1).
struct Form {
    wide: f32,
    tall: f32,
    face: f32,
    png: &'static [u8],
}

static FORMS: [Form; 3] = [
    Form { wide: 0.86, tall: 1.127, face: 0.46, png: include_bytes!("../../assets/slimes/dome.png") },
    Form { wide: 0.829, tall: 1.6, face: 0.36, png: include_bytes!("../../assets/slimes/drop.png") },
    Form { wide: 0.86, tall: 1.282, face: 0.5, png: include_bytes!("../../assets/slimes/melting.png") },
];

/// Onde o corpo encosta no chão, na imagem, e quanto ela mede em unidades do desenho.
const FLOOR: f32 = -0.76;
const SIZE: f32 = 1.2;

fn form(shape: &str) -> &'static Form {
    &FORMS[SHAPES.iter().position(|(k, _)| *k == shape).unwrap_or(0)]
}

/// O alto da cabeça, em unidades do desenho.
pub fn height(shape: &str) -> f32 {
    form(shape).tall * SIZE
}

/// O balanço de gelatina: quanto esticou, quanto inclinou e quanto ainda ondula.
#[derive(Clone, Copy, Default, Debug)]
pub struct Jelly {
    pub tall: f32,
    pub lean: f32,
    pub wave: f32,
}

type Rgb = [f32; 3];

pub struct Slime {
    form: &'static Form,
    side: usize,
    body: Vec<u32>,
    /// onde a borda acende quando ele ouve
    edge: Vec<u32>,
    /// já na ordem da imagem: azul, verde, vermelho
    warm: Rgb,
    ink: Rgb,
    pale: Rgb,
    floor: Rgb,
}

/// Monta um slime para ser desenhado com até `z` pontos por unidade. Chamar fora da tela.
pub fn make(shape: &str, hex: &str, z: f32) -> Slime {
    let form = form(shape);
    let side = ((z * SIZE * 2.).ceil() as usize).clamp(8, 720);
    let map = image::load_from_memory_with_format(form.png, image::ImageFormat::Png).map(|i| i.into_luma_alpha8()).unwrap_or_default();
    // o cinza de fora é preto: multiplicado antes de encolher, não escurece a borda
    let mut grey = image::GrayImage::new(map.width().max(1), map.height().max(1));
    let mut mask = grey.clone();
    for (x, y, p) in map.enumerate_pixels() {
        grey.put_pixel(x, y, image::Luma([(p.0[0] as u32 * p.0[1] as u32 / 255) as u8]));
        mask.put_pixel(x, y, image::Luma([p.0[1]]));
    }
    let small = |i: &image::GrayImage| imageops::resize(i, side as u32, side as u32, FilterType::Triangle);
    let (grey, mask) = (small(&grey), small(&mask));
    let [b, g, r] = color(hex);
    let col = [r, g, b];
    let way = if gray(hue(col, 0.35)) > gray(hue(col, -0.35)) { 1. } else { -1. };
    let deep = hue(col, -way * 0.42);
    let pale = blend(hue(col, way * 0.45), [1.; 3], 0.42);
    let light = |i: i32, j: usize| {
        let i = i.clamp(0, side as i32 - 1) as u32;
        let a = mask.get_pixel(i, j as u32).0[0] as f32;
        if a < 1. { 0. } else { (grey.get_pixel(i, j as u32).0[0] as f32 / a).min(1.) }
    };
    let bend = (0.006 * side as f32 / 2.).round().max(1.) as i32;
    let (mut body, mut edge) = (vec![0; side * side], vec![0; side * side]);
    for (at, (body, edge)) in body.iter_mut().zip(&mut edge).enumerate() {
        let (i, j) = (at % side, at / side);
        let a = mask.get_pixel(i as u32, j as u32).0[0] as f32 / 255.;
        if a == 0. {
            continue;
        }
        let x = (i as f32 + 0.5) / side as f32 * 2. - 1.;
        let y = 1. - (j as f32 + 0.5) / side as f32 * 2.;
        let s = light(i as i32, j);
        // na borda, onde o vizinho já é o fundo, não há franja
        let near = |k: i32| Some(light(i as i32 + k, j)).filter(|v| *v > 0.).unwrap_or(s);
        let raw = [near(-bend), s, near(bend)];
        let mean = raw.iter().sum::<f32>() / 3.;
        let down = 1. - soft(0., 0.75, (y - FLOOR) / form.tall);
        // a imagem usa só o meio da escala: abrir dá volume, e o miolo fica mais fundo
        let core = (-(x / (form.wide * 0.6)).powi(2) - ((y - FLOOR - form.tall * 0.5) / (form.tall * 0.4)).powi(2)).exp();
        let l = ((s - 0.27) * 1.35 + 0.2).clamp(0., 1.) * (1. - 0.22 * core);
        let mid = hue(col, way * (0.32 * down - 0.1));
        let c = blend(deep.map(|v| v * 0.22), mid.map(|v| v * 0.95), soft(0., 0.46, l));
        let c = blend(c, pale, soft(0.45, 0.82, l) * 0.85);
        let env = blend([1., 0.95, 0.88], [0.88, 0.95, 1.], soft(-0.6, 0.6, x));
        let c = blend(c, env, soft(0.8, 0.99, l) * 0.95);
        // um pouco do fundo passa, mais onde a geleia é fina
        let a = a * (0.95 - 0.27 * soft(0.3, 0.6, l) * (1. - soft(0.75, 0.9, l)));
        let v = |n: usize| ((c[n] + (raw[n] - mean) * 0.6).clamp(0., 1.) * a * 255.).round() as u8;
        *body = u32::from_le_bytes([v(2), v(1), v(0), (a * 255.).round() as u8]);
        let far = (x / form.wide).hypot((y - FLOOR - form.tall * 0.42) / (form.tall * 0.55));
        *edge = u32::from_le_bytes([(soft(0.45, 0.95, far) * 255.) as u8, 0, 0, 255]);
    }
    let flip = |[r, g, b]: Rgb| [b, g, r];
    Slime {
        form,
        side,
        body,
        edge,
        warm: flip(blend(hue(col, way * 0.32), [1.; 3], 0.22)),
        ink: flip(deep.map(|v| v * 0.1)),
        pale: flip(blend(pale, [1.; 3], 0.4)),
        floor: flip(blend(hue(col, way * 0.4), [1.; 3], 0.25)),
    }
}

/// exp(-d) numa tabela, para `d` de 0 a 6.
static BELL: LazyLock<Vec<f32>> = LazyLock::new(|| (0..=384).map(|n| (-(n as f32) / 64.).exp()).collect());

#[inline(always)]
fn bell(d: f32) -> f32 {
    if d >= 6. { 0. } else { BELL[(d * 64.) as usize] }
}

impl Canvas {
    pub fn slime(&mut self, slime: &Slime, o: &Pose) {
        let (g, f, j) = (&o.glow, slime.form, &o.jelly);
        self.dim = (o.dim * 256.) as u32;
        let r = o.z * SIZE;
        let (cx, ground) = (o.x, o.y - o.hop * o.z);
        let tall = 1. + j.tall.clamp(-0.3, 0.3);
        let call = g.call * (0.5 + 0.5 * (o.t * 2.4).sin());
        let lit = g.heart * (0.4 + 0.9 * g.beat) + call * 0.95;
        // preso no chão: estica, engorda, inclina e ondula. Para cada altura, o lado e a largura
        let bent = |h: f32| {
            let fat = 1. + (1. - tall) * (1.15 - 0.55 * h) + j.wave * 0.05 * (h * 6. - o.t * 7.).sin();
            let side = j.lean * h * h + j.wave * 0.025 * (o.t * 9. - h * 4.).sin() * h;
            (side, fat)
        };
        let to = |x: f32, y: f32| {
            let h = (y - FLOOR) / f.tall;
            let (side, fat) = bent(h);
            (cx + (x * fat + side) * r, ground - h * f.tall * tall * r)
        };
        // a sombra e a luz que atravessa a geleia
        let (_, fat) = bent(0.);
        self.shadow(cx, o.y, f.wide * 1.15 * fat * r, 0.16 * r, 0.5 - o.hop * 3.);
        let under = 0.35 + 0.5 * lit + 0.25 * g.seek;
        self.blob(cx + 0.04 * r, o.y + 0.02 * r, f.wide * 1.25 * r, 0.1 * r, slime.floor, |p| (under * (1. - p) * (1. - p)).min(1.));
        let mid = FLOOR + f.tall * 0.42;
        let late = g.spin * 0.7 + 2.6;
        let small = 0.2 + 0.1 * lit;
        // (x, y, largura, altura, força) de cada luz de dentro
        let spots = [
            (0., mid - 0.02, small, small, lit * 0.5),
            (0., mid - 0.06, f.wide * 0.72, f.tall * 0.42, lit * 0.55),
            (g.spin.cos() * f.wide * 0.42, mid + g.spin.sin() * f.tall * 0.17, 0.27, 0.27, g.seek * 0.55),
            (late.cos() * f.wide * 0.4, mid + late.sin() * f.tall * 0.2, 0.22, 0.22, g.seek * 0.42),
        ];
        let rim = g.rim * (0.3 + 0.7 * g.beat) * 0.5;
        let half = slime.side as f32 / 2.;
        let top = ((ground - (f.tall * tall + 0.02) * r).floor() as i32).max(0);
        for y in top..((ground + 0.02 * r).ceil() as i32).min(self.h) {
            let h = (ground - y as f32 - 0.5) / (f.tall * tall * r);
            let (side, fat) = bent(h.clamp(0., 1.2));
            let py = FLOOR + h * f.tall;
            let rows = spots.map(|(_, y, _, h, force)| force * bell(((py - y) / h).powi(2)));
            let step = 1. / (fat * r);
            let v = (1. - py) * half - 0.5;
            let wide = (f.wide + 0.02) / step;
            let mid = cx + side * r;
            for x in ((mid - wide).floor() as i32).max(0)..((mid + wide).ceil() as i32).min(self.w) {
                let px = (x as f32 + 0.5 - mid) * step;
                let u = (px + 1.) * half - 0.5;
                let s = sample(slime.side, slime.side, &slime.body, u, v);
                let a = s >> 24;
                if a == 0 {
                    continue;
                }
                let mut e = 0.;
                for (row, (x, _, w, ..)) in rows.iter().zip(&spots) {
                    if *row > 0.004 {
                        e += row * bell(((px - x) / w).powi(2));
                    }
                }
                if rim > 0.004 {
                    e += rim * (sample(slime.side, slime.side, &slime.edge, u, v) & 255) as f32 / 255.;
                }
                let mut s = s;
                if e > 0.004 {
                    let c = s.to_le_bytes();
                    let white = e.min(1.2).powi(2) * 0.22;
                    let grain = GRAIN[((y & 63) * 64 + (x & 63)) as usize];
                    let v = |n: usize| (c[n] as f32 + (slime.warm[n] * e + white) * a as f32 + grain).min(a as f32) as u8;
                    s = u32::from_le_bytes([v(0), v(1), v(2), a as u8]);
                }
                self.over((y * self.w + x) as usize, s);
            }
        }
        self.bubbles(slime, o, r, to);
        self.face(slime, o, r, to);
        self.dim = 0;
    }

    /// Bolhinhas que sobem devagar por dentro, sem passar na frente do rosto.
    fn bubbles(&mut self, slime: &Slime, o: &Pose, r: f32, to: impl Fn(f32, f32) -> (f32, f32)) {
        let f = slime.form;
        let face = FLOOR + f.tall * f.face;
        for n in 0..5 {
            let n = n as f32;
            let k = (o.t * (0.045 + 0.012 * n) + n * 0.37).fract();
            let size = (0.016 + 0.007 * (n * 1.7 % 3.)) * r;
            let x = f.wide * 0.62 * (n * 2.4 + 1.).sin() * (1. - 0.35 * k) + 0.015 * (o.t * 1.7 + n * 2.).sin();
            let y = FLOOR + f.tall * (0.12 + 0.68 * k);
            let hidden = (-(x / 0.3).powi(2) - ((y - face + 0.02) / 0.17).powi(2)).exp();
            let show = (1. - soft(0.15, 0.5, hidden)) * soft(0., 0.12, k) * (1. - soft(0.85, 1., k)) * (1. - o.dim);
            if show < 0.02 {
                continue;
            }
            let (x, y) = to(x, y);
            self.blob(x, y, size * 1.12, size * 1.12, slime.pale, |p| {
                let m = p.sqrt() * 1.12;
                soft(0.55, 0.95, m) * (1. - soft(0.95, 1.12, m)) * 0.4 * show
            });
            self.blob(x - size * 0.35, y - size * 0.4, size * 0.5, size * 0.5, slime.pale, |p| (1. - p) * 0.6 * show);
        }
    }

    /// Dois olhinhos molhados, e a boca: um sorriso parado, aberta quando fala.
    fn face(&mut self, slime: &Slime, o: &Pose, r: f32, to: impl Fn(f32, f32) -> (f32, f32)) {
        let f = slime.form;
        // pensando, olha para cima
        let up = o.gaze.1 * (1. - 2. * o.work);
        let (x, y) = to(o.gaze.0 * 0.05, FLOOR + f.tall * f.face + up * 0.04);
        let one = 1. / r;
        let ink = [slime.ink[0], slime.ink[1], slime.ink[2]];
        for side in [-1., 1.] {
            let x = x + side * 0.17 * r;
            let (w, h) = (0.042 * r, 0.062 * o.open.max(0.12) * r);
            let grow = 1. + 0.5 / w.min(h).max(0.5);
            self.blob(x, y, w * grow, h * grow, ink, |p| ((grow - p.sqrt() * grow) * w.min(h)).clamp(0., 1.) * 0.94);
            if o.open > 0.4 {
                let glow = 0.034 * r;
                self.blob(x + 0.008 * r, y + 0.026 * r, glow, glow * 0.8, slime.warm, |p| (1. - p) * 0.38);
                let dot = (0.014 * r).max(0.8);
                self.blob(x - 0.012 * r, y - 0.022 * r, dot, dot, [1.; 3], |p| ((1. - p.sqrt()) * dot * 1.4).clamp(0., 1.) * 0.96);
            }
        }
        let talk = soft(0.3, 0.7, o.talk);
        if talk > 0.02 {
            let (w, h) = ((0.034 + 0.014 * o.glow.beat) * r, (0.02 + 0.05 * o.glow.beat * o.talk) * r);
            let grow = 1. + 0.5 / w.min(h).max(0.5);
            self.blob(x, y + 0.085 * r, w * grow, h * grow, ink, |p| ((grow - p.sqrt() * grow) * w.min(h)).clamp(0., 1.) * talk * 0.94);
        }
        let smile = 1. - soft(0.2, 0.5, o.talk);
        if smile > 0.02 {
            // um arco: só a metade de baixo de um anel
            let (cy, ring, thick) = (y + 0.055 * r, 0.036, 0.0085f32.max(0.6 * one));
            let far = (ring + thick + one) * r;
            for j in ((cy) as i32).max(0)..((cy + far).ceil() as i32).min(self.h) {
                for i in ((x - far).floor() as i32).max(0)..((x + far).ceil() as i32).min(self.w) {
                    let (dx, dy) = ((i as f32 + 0.5 - x) * one, (j as f32 + 0.5 - cy) * one);
                    let line = ((thick - (dx.hypot(dy) - ring).abs()) * r + 0.5).clamp(0., 1.) * soft(0.004, 0.014, dy);
                    let a = (line * smile * 0.9 * 255.) as u32;
                    if a > 0 {
                        let c = ink.map(|v| (v * a as f32) as u8);
                        self.over((j * self.w + i) as usize, u32::from_le_bytes([c[0], c[1], c[2], a as u8]));
                    }
                }
            }
        }
    }
}

/// Um slime parado, para as miniaturas.
pub fn portrait(slime: &Slime, side: u32) -> Arc<RenderImage> {
    let mut c = Canvas::new(side, side, None);
    let n = side as f32;
    let z = n * 0.54 / SIZE;
    let y = n * 0.5 + slime.form.tall * SIZE * z / 2.;
    let glow = super::orbs::Glow { heart: 0.12, beat: 0.5, ..Default::default() };
    c.slime(slime, &Pose { x: n / 2., y: y.min(n * 0.94), z, open: 1., glow, ..Default::default() });
    c.image()
}

#[cfg(test)]
mod tests {
    use super::super::COLORS;
    use super::super::orbs::Glow;
    use super::*;

    #[test]
    fn every_slime_is_drawn_inside_its_colour() {
        for (shape, _) in SHAPES {
            for (hex, name) in COLORS {
                let s = make(shape, hex, 50.);
                assert!(s.body.iter().any(|p| p >> 24 > 200) && s.body[0] == 0, "{shape} {name}");
                assert!(s.body.iter().all(|p| { let c = p.to_le_bytes(); c[..3].iter().all(|v| *v <= c[3]) }), "{shape} {name}");
            }
            // esticado, achatado, fora da tela e minúsculo
            let s = make(shape, "12b886", 60.);
            for (tall, x, z) in [(0.9, 100., 60.), (-0.9, -40., 60.), (0.1, 190., 60.), (0., 100., 1.)] {
                let mut c = Canvas::new(200, 160, Some([0xff; 3]));
                let glow = Glow { heart: 1., seek: 1., rim: 1., call: 1., beat: 1., spin: 2. };
                c.slime(&s, &Pose { x, y: 150., z, t: 3., talk: 1., open: 1., glow, jelly: Jelly { tall, lean: 0.2, wave: 1. }, ..Default::default() });
                assert!(c.px.iter().all(|p| p >> 24 > 250));
            }
        }
    }

    /// `FOTO=/pasta cargo test slimes_photo -- --ignored --nocapture` grava uma foto e mede um quadro.
    #[test]
    #[ignore]
    fn slimes_photo() {
        let dir = std::env::var("FOTO").unwrap();
        for dark in [true, false] {
            let colors = ["1a80ff", "ff6a13", "12b886", "ff3d9a", "8f5bff"];
            let all: Vec<_> = (0..15).map(|n| make(SHAPES[n / 5].0, colors[n % 5], 90.)).collect();
            let mut c = Canvas::new(1250, 760, Some(if dark { [0x17; 3] } else { [0xff; 3] }));
            let start = std::time::Instant::now();
            for (n, s) in all.iter().enumerate() {
                let p = Pose { x: 130. + 247. * (n % 5) as f32, y: 235. + 245. * (n / 5) as f32, z: 90., t: 7.3, open: 1., ..Default::default() };
                let p = match n % 5 {
                    0 => Pose { glow: Glow { heart: 0.07, beat: 0.5, ..Default::default() }, ..p },
                    1 => Pose { glow: Glow { rim: 1., beat: 0.8, ..Default::default() }, ..p },
                    2 => Pose { glow: Glow { seek: 1., spin: 1.2, ..Default::default() }, work: 1., gaze: (0.5, -0.95), ..p },
                    3 => Pose { glow: Glow { heart: 1., beat: 0.8, ..Default::default() }, talk: 1., jelly: Jelly { tall: 0.08, lean: 0.05, wave: 0.5 }, ..p },
                    _ => Pose { open: 0., jelly: Jelly { tall: -0.1, ..Default::default() }, ..p },
                };
                c.slime(s, &p);
            }
            println!("quadro: {:.2} ms por slime", start.elapsed().as_secs_f64() * 1000. / 15.);
            let mut bytes = c.image().as_bytes(0).unwrap().to_vec();
            bytes.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
            image::save_buffer(format!("{dir}/slimes-{dark}.png"), &bytes, 1250, 760, image::ColorType::Rgba8).unwrap();
        }
    }
}
