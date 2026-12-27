//! Desenha os bichinhos de pelúcia: camadas prontas (corpo, acessório, olhos, patas) que se
//! dobram e respiram. O desenho é feito na memória, fora da tela.
pub mod orbs;
pub mod slimes;

use crate::pets_gen;
use gpui_kit::RenderImage;
use image::imageops::{self, FilterType};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};

/// Quem aparece na sala, escolhido em Settings > Appearance.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Pets,
    Orbs,
    Slimes,
}

pub const KINDS: [Kind; 3] = [Kind::Pets, Kind::Orbs, Kind::Slimes];
/// As que a pessoa pode escolher. Os slimes estão prontos, mas desligados: para
/// voltarem, basta pôr `Kind::Slimes` aqui.
pub const OFFERED: [Kind; 2] = [Kind::Pets, Kind::Orbs];
static KIND: AtomicUsize = AtomicUsize::new(0);

pub fn kind() -> Kind {
    KINDS[KIND.load(Ordering::Relaxed) % KINDS.len()]
}

pub fn choose(kind: Kind) {
    KIND.store(kind as usize, Ordering::Relaxed);
}

/// A escolha guardada; um nome desconhecido, ou desligado, fica com os bichinhos.
pub fn choose_named(name: &str) {
    choose(OFFERED.into_iter().find(|k| k.name() == name).unwrap_or(Kind::Pets));
}

impl Kind {
    pub fn name(self) -> &'static str {
        ["Pets", "Orbs", "Slimes"][self as usize]
    }

    /// O ícone, vazado ou cheio.
    pub fn icon(self, full: bool) -> &'static str {
        [["pets", "petsfill"], ["orb", "orbfill"], ["slime", "slimefill"]][self as usize][full as usize]
    }
}

pub const SHAPES: [(&str, &str); 12] = [
    ("cloud", "Cloud"),
    ("ball", "Ball"),
    ("drop", "Drop"),
    ("triangle", "Triangle"),
    ("square", "Square"),
    ("frog", "Frog"),
    ("barrel", "Barrel"),
    ("ghost", "Ghost"),
    ("flower", "Flower"),
    ("star", "Star"),
    ("heart", "Heart"),
    ("cat", "Cat"),
];
pub const COLORS: [(&str, &str); 10] = [
    ("ff6a13", "Orange"),
    ("1a80ff", "Blue"),
    ("12b886", "Green"),
    ("ff3d9a", "Pink"),
    ("8f5bff", "Purple"),
    ("ffc21a", "Yellow"),
    ("99683d", "Brown"),
    ("2b2b30", "Black"),
    ("f4f4f4", "White"),
    ("b4b8be", "Gray"),
];
pub const ITEMS: [(&str, &str); 7] = [
    ("none", "Nothing"),
    ("beret", "Beret"),
    ("glasses", "Glasses"),
    ("shades", "Sunglasses"),
    ("cowboy", "Hat"),
    ("bow", "Bow"),
    ("headphones", "Headphones"),
];

/// Lado das imagens originais e quantos pontos delas valem uma unidade do desenho.
const SIDE: f32 = 1200.;
const UNIT: f32 = SIDE / 2. / 1.85;
const MIDDLE: (f32, f32) = (SIDE / 2., SIDE / 2. * (1. + 0.24 / 1.85));

#[derive(Deserialize)]
struct Part {
    file: String,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[derive(Deserialize)]
struct Shape {
    bottom: f32,
    ear: f32,
    width: f32,
    eye: [f32; 2],
    mouth: f32,
    body: Part,
    items: HashMap<String, Part>,
}

#[derive(Deserialize)]
struct Table {
    shapes: HashMap<String, Shape>,
    parts: HashMap<String, Part>,
}

static TABLE: LazyLock<Table> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/pets/pets.json")).expect("a tabela dos bichinhos vai junto com o app")
});

/// Uma camada pronta: BGRA (azul no byte de baixo) com a cor já multiplicada pela transparência.
struct Layer {
    w: usize,
    h: usize,
    px: Vec<u32>,
    /// lugar dela no desenho original
    part: &'static Part,
}

/// Um bichinho montado: forma, cor e acessório, no tamanho em que vai aparecer.
pub struct Look {
    shape: &'static Shape,
    coat: Layer,
    arm: Layer,
    paw: Layer,
    laptop: Layer,
    eye: Layer,
    closed: Layer,
    smile: Layer,
    top: Option<Layer>,
    face: bool,
}

/// A pose de um quadro. Os pés ficam em (x, y); `z` são pontos por unidade.
#[derive(Clone, Copy, Default, Debug)]
pub struct Pose {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub t: f32,
    pub gaze: (f32, f32),
    pub lean: f32,
    pub tall: f32,
    pub hop: f32,
    pub open: f32,
    pub voice: f32,
    /// atraso do acessório
    pub lag: (f32, f32),
    pub hand: f32,
    pub work: f32,
    pub talk: f32,
    pub sleep: f32,
    /// quanto se apaga na cor do fundo
    pub dim: f32,
    /// as luzes, quando é um orbe
    pub glow: orbs::Glow,
    /// o balanço, quando é um slime
    pub jelly: slimes::Jelly,
}

fn color(hex: &str) -> [f32; 3] {
    let n = u32::from_str_radix(hex, 16).unwrap_or(0xff6a13);
    // na ordem da imagem: azul, verde, vermelho
    [n & 255, (n >> 8) & 255, (n >> 16) & 255].map(|v| v as f32 / 255.)
}

fn layer(part: &'static Part, k: f32) -> Layer {
    let raw = pets_gen::load(&part.file).unwrap_or_default();
    let mut all = image::load_from_memory_with_format(raw, image::ImageFormat::WebP).map(|i| i.into_rgba8()).unwrap_or_default();
    for p in all.pixels_mut() {
        let [r, g, b, a] = p.0;
        let m = |v: u8| ((v as u32 * a as u32 + 127) / 255) as u8;
        p.0 = [m(b), m(g), m(r), a];
    }
    let (w, h) = (((part.w * k).ceil() as u32).max(1), ((part.h * k).ceil() as u32).max(1));
    if all.width() > 0 && (w, h) != all.dimensions() {
        all = imageops::resize(&all, w, h, FilterType::Triangle);
    }
    Layer { w: all.width() as usize, h: all.height() as usize, px: all.pixels().map(|p| u32::from_le_bytes(p.0)).collect(), part }
}

/// O mapa de luz vira a cor escolhida: luz no vermelho, brilho da borda no verde.
fn tinted(mut l: Layer, hex: &str) -> Layer {
    let tint = color(hex);
    let lin = tint.map(|v| v.powf(2.2));
    let top = lin.iter().fold(1e-4f32, |a, b| a.max(*b));
    let table = lin.map(|v| {
        std::array::from_fn::<f32, 256, _>(|i| {
            let light = (i as f32 / 255.).powf(2.2) * 2.;
            let peak = top * light;
            let over = (peak - 0.88).max(0.);
            255. * (v * light * (peak.min(0.88) + 0.12 * over / (over + 0.12)) / peak.max(1e-4)).powf(1. / 2.2)
        })
    });
    for c in &mut l.px {
        let mut p = c.to_le_bytes();
        let a = p[3] as f32;
        if a == 0. {
            continue;
        }
        let light = (p[2] as f32 * 255. / a).round().min(255.) as usize;
        let gloss = p[1] as f32 * 51. / a;
        for j in 0..3 {
            p[j] = ((table[j][light] + (tint[j] + 0.13) * gloss).min(255.) * a / 255.) as u8;
        }
        *c = u32::from_le_bytes(p);
    }
    l
}

/// A sombra do acessório no pelo já fica pintada no corpo.
fn shade(coat: &mut Layer, top: &Layer, k: f32) {
    let (dx, dy) = ((top.part.x - coat.part.x) * k, (top.part.y - coat.part.y) * k);
    for (blur, strength, down) in [(46., 0.42, 14.), (14., 0.5, 5.)] {
        let mut mask = image::GrayImage::new(coat.w as u32, coat.h as u32);
        let (ox, oy) = (dx.round() as i32, (dy + down * k).round() as i32);
        for (i, p) in top.px.iter().enumerate() {
            let (x, y) = ((i % top.w) as i32 + ox, (i / top.w) as i32 + oy);
            if x >= 0 && y >= 0 && x < coat.w as i32 && y < coat.h as i32 {
                mask.put_pixel(x as u32, y as u32, image::Luma([(p >> 24) as u8]));
            }
        }
        let mask = imageops::blur(&mask, (blur * k / 2.).max(0.3));
        for (p, m) in coat.px.iter_mut().zip(mask.pixels()) {
            let keep = 255 - (strength * m.0[0] as f32) as u32;
            *p = (*p & 0xff00_0000) | (fade(*p, keep) & 0x00ff_ffff);
        }
    }
}

/// Monta um bichinho para ser desenhado com até `z` pontos por unidade. Demora alguns
/// milésimos: chamar fora da tela.
fn dress(shape: &str, item: &str, hex: &str, z: f32) -> Look {
    let table = &*TABLE;
    let shape = table.shapes.get(shape).unwrap_or(&table.shapes["cloud"]);
    let k = (z / UNIT).clamp(0.05, 1.);
    let part = |name: &str| layer(&table.parts[name], k);
    let top = shape.items.get(item).map(|p| layer(p, k));
    let mut coat = tinted(layer(&shape.body, k), hex);
    if let Some(top) = &top {
        shade(&mut coat, top, k);
    }
    let mut smile = part("smile");
    for p in &mut smile.px {
        *p = fade(0xff0b_090a, *p >> 24);
    }
    Look {
        shape,
        coat,
        arm: tinted(part("arm"), hex),
        paw: tinted(part("paw"), hex),
        laptop: part("laptop"),
        eye: part("eye"),
        closed: part("closed"),
        smile,
        top,
        face: matches!(item, "glasses" | "shades"),
    }
}

/// Onde os bichinhos são desenhados (BGRA, cor já multiplicada pela transparência).
pub struct Canvas {
    w: i32,
    h: i32,
    px: Vec<u32>,
    back: u32,
    /// de 0 a 256
    dim: u32,
    /// nada é pintado desta linha para baixo
    floor: i32,
    /// linhas a mais no alto, onde a luz não chega
    pub roof: f32,
}

/// As ondas que saem de quem fala e atravessam os pontinhos.
pub struct Wave {
    /// de onde saem
    pub x: f32,
    pub y: f32,
    /// há quantos segundos começaram a sair, e há quantos pararam
    pub begun: f32,
    pub ended: Option<f32>,
    /// até onde chegam, em pontos
    pub reach: f32,
}

impl Wave {
    /// pontos por segundo, e a distância entre duas cristas
    const SPEED: f32 = 150.;
    const LONG: f32 = 104.;

    /// A altura da onda a esta distância, de -1 a 1.
    fn height(&self, far: f32) -> f32 {
        let soft = |v: f32| {
            let v = v.clamp(0., 1.);
            v * v * (3. - 2. * v)
        };
        // a primeira ainda está chegando; depois que ele para, as últimas seguem andando
        let front = soft((self.begun * Self::SPEED - far) / Self::LONG);
        let back = self.ended.map_or(1., |t| soft((far - t * Self::SPEED) / Self::LONG + 1.));
        let weak = soft(1. - far / self.reach);
        ((far / Self::LONG - self.begun * Self::SPEED / Self::LONG) * std::f32::consts::TAU).sin() * front * back * weak
    }

    /// Já passou por tudo.
    pub fn gone(ended: f32, reach: f32) -> bool {
        ended * Self::SPEED > reach + Self::LONG
    }
}

impl Canvas {
    /// Com `back` (azul, verde, vermelho), o fundo é cheio; sem, transparente.
    pub fn new(w: u32, h: u32, back: Option<[u8; 3]>) -> Self {
        let fill = back.map_or(0, |[b, g, r]| u32::from_le_bytes([b, g, r, 255]));
        Canvas {
            w: w as i32,
            h: h as i32,
            px: vec![fill; w as usize * h as usize],
            back: fill,
            dim: 0,
            floor: h as i32,
            roof: 0.,
        }
    }

    pub fn image(self) -> Arc<RenderImage> {
        let (w, h) = (self.w as u32, self.h as u32);
        let mut bytes: Vec<[u8; 4]> = self.px.into_iter().map(u32::to_le_bytes).collect();
        if self.back == 0 {
            // a tela quer a cor sem a transparência multiplicada
            for p in bytes.iter_mut().filter(|p| p[3] > 0) {
                let a = p[3] as u32;
                for v in &mut p[..3] {
                    *v = (*v as u32 * 255 / a).min(255) as u8;
                }
            }
        }
        let all = image::RgbaImage::from_raw(w, h, bytes.into_flattened()).unwrap_or_default();
        Arc::new(RenderImage::new(vec![image::Frame::new(all)]))
    }

    /// Pinta um ponto por cima do que já está lá. `s` e o resultado são quatro cores de 8 bits
    /// num número só, contas feitas de duas em duas.
    #[inline(always)]
    fn over(&mut self, at: usize, mut s: u32) {
        let a = s >> 24;
        if self.dim > 0 {
            s = mix(s, fade(self.back, a), self.dim);
        }
        self.px[at] = if a == 255 { s } else { s + fade(self.px[at], 255 - a) };
    }

    /// Uma mancha redonda de cor que some para as bordas.
    fn blob(&mut self, x: f32, y: f32, rx: f32, ry: f32, tint: [f32; 3], strength: impl Fn(f32) -> f32) {
        let tint = tint.map(|v| (v * 255.) as u32);
        let tint = tint[0] | tint[1] << 8 | tint[2] << 16 | 255 << 24;
        let (y0, y1) = (((y - ry).floor() as i32).max(0), ((y + ry).ceil() as i32).min(self.floor));
        let (x0, x1) = (((x - rx).floor() as i32).max(0), ((x + rx).ceil() as i32).min(self.w));
        for j in y0..y1 {
            let dy = (j as f32 + 0.5 - y) / ry;
            let dy = dy * dy;
            for i in x0..x1 {
                let dx = (i as f32 + 0.5 - x) / rx;
                let p = dy + dx * dx;
                if p < 1. {
                    let a = (strength(p) * 255.) as u32;
                    if a > 0 {
                        self.over((j * self.w + i) as usize, fade(tint, a));
                    }
                }
            }
        }
    }

    /// A luz atrás dos bichinhos: cada um com a sua cor, misturadas onde se encontram. Some antes
    /// das bordas. Chamar antes de desenhar qualquer coisa.
    pub fn lights(&mut self, all: &[Light]) {
        // é tudo borrado: basta calcular um ponto a cada 8 e suavizar entre eles
        const CELL: i32 = 8;
        let (gw, gh) = ((self.w / CELL + 2) as usize, (self.h / CELL + 2) as usize);
        let mut grid = vec![[0f32; 4]; gw * gh];
        let soft = |v: f32| {
            let v = v.clamp(0., 1.);
            v * v * (3. - 2. * v)
        };
        for l in all.iter().filter(|l| l.strength > 0.01 && l.r > 1.) {
            let near = color(l.hex);
            // a cor de fora puxa um pouco para a vizinha, como luz de verdade
            let far = turn(near);
            for (n, c) in grid.iter_mut().enumerate() {
                let (x, y) = (((n % gw) as i32 * CELL) as f32, ((n / gw) as i32 * CELL) as f32);
                let (dx, dy) = ((x - l.x) / (l.r * 1.2), (y - l.y) / l.r);
                let p = dx * dx + dy * dy;
                if p >= 1. {
                    continue;
                }
                let halo = (1. - p) * (1. - p);
                let core = (1. - p * 3.).max(0.).powi(2);
                let a = (0.5 * halo + 0.16 * core) * l.strength;
                for j in 0..3 {
                    c[j] = c[j] * (1. - a) + (far[j] + (near[j] - far[j]) * halo) * a * 255.;
                }
                c[3] = c[3] * (1. - a) + a;
            }
        }
        let edge = ((self.w as f32).min(self.h as f32 - self.roof) * 0.22).max(1.);
        for (n, c) in grid.iter_mut().enumerate() {
            let (x, y) = (((n % gw) as i32 * CELL) as f32, ((n / gw) as i32 * CELL) as f32);
            let k = soft(x / edge * 2.) * soft((self.w as f32 - x) / edge * 2.) * soft((y - self.roof) / edge) * soft((self.h as f32 - y) / (edge * 0.6));
            *c = c.map(|v| v * k);
        }
        let back = self.back.to_le_bytes();
        for y in 0..self.h {
            let (gy, fy) = ((y / CELL) as usize, (y % CELL) as f32 / CELL as f32);
            for gx in 0..gw - 1 {
                let at = gy * gw + gx;
                let (a, b, c, d) = (grid[at], grid[at + 1], grid[at + gw], grid[at + gw + 1]);
                if a[3] + b[3] + c[3] + d[3] == 0. {
                    continue;
                }
                let left: [f32; 4] = std::array::from_fn(|n| a[n] + (c[n] - a[n]) * fy);
                let right: [f32; 4] = std::array::from_fn(|n| b[n] + (d[n] - b[n]) * fy);
                let x0 = gx as i32 * CELL;
                for x in x0..(x0 + CELL).min(self.w) {
                    let fx = (x - x0) as f32 / CELL as f32;
                    let m: [f32; 4] = std::array::from_fn(|n| left[n] + (right[n] - left[n]) * fx);
                    // um grão invisível no lugar dos degraus de cor
                    let grain = GRAIN[((y & 63) * 64 + (x & 63)) as usize];
                    let v = |n: usize| (m[n] + back[n] as f32 * (1. - m[3]) + grain).min(255.) as u8;
                    self.px[(y * self.w + x) as usize] = u32::from_le_bytes([v(0), v(1), v(2), 255]);
                }
            }
        }
    }

    /// Um plano de pontinhos por cima da luz, com o filtro overlay: brancos no fundo escuro e
    /// pretos no claro, então cada um só clareia (ou escurece) a cor que já está ali. Somem para
    /// longe de `(x, y)`. Chamar depois de `lights` e antes dos bichinhos. `k` é a escala da tela.
    pub fn dots(&mut self, (x, y): (f32, f32), (rx, up, down): (f32, f32, f32), waves: &[Wave], k: f32) {
        let gap = 16. * k;
        let dark = self.back.to_le_bytes()[..3].iter().all(|v| *v < 128);
        let (nx, ny) = ((rx / gap).ceil() as i32, (up.max(down) / gap).ceil() as i32);
        for j in -ny..=ny {
            for i in -nx..=nx {
                let (dx, dy) = (i as f32 * gap, j as f32 * gap);
                let p = (dx / rx).hypot(dy / if dy < 0. { up } else { down });
                let show = ((1. - p) * 2.).clamp(0., 1.);
                let show = show * show * (3. - 2. * show);
                if show < 0.01 {
                    continue;
                }
                let (mut cx, mut cy) = (x + dx, y + dy);
                // a onda empurra o ponto para longe de quem fala, e na crista ele cresce e acende
                let (mut push, mut crest) = ((0., 0.), 0f32);
                for w in waves {
                    let (wx, wy) = (cx - w.x, cy - w.y);
                    let far = wx.hypot(wy).max(1.);
                    let h = w.height(far / k);
                    push = (push.0 + wx / far * h, push.1 + wy / far * h);
                    crest += h.max(0.);
                }
                let crest = crest.min(1.);
                (cx, cy) = (cx + push.0 * 5. * k, cy + push.1 * 5. * k);
                let r = (1.15 + 0.95 * crest) * k;
                let show = (show * (1. + 0.8 * crest)).min(1.);
                for py in ((cy - r - 1.).floor() as i32).max(0)..((cy + r + 1.).ceil() as i32).min(self.h) {
                    for px in ((cx - r - 1.).floor() as i32).max(0)..((cx + r + 1.).ceil() as i32).min(self.w) {
                        let far = (px as f32 + 0.5 - cx).hypot(py as f32 + 0.5 - cy);
                        let a = (r + 0.5 - far).clamp(0., 1.) * show;
                        let at = (py * self.w + px) as usize;
                        let [b, g, r, _] = self.px[at].to_le_bytes();
                        let [b, g, r] = [b, g, r].map(|v| {
                            let v = v as f32;
                            let over = match (dark, v < 127.5) {
                                (true, true) => 2. * v,
                                (true, false) => 255.,
                                (false, true) => 0.,
                                (false, false) => 2. * v - 255.,
                            };
                            (v + (over - v) * a) as u8
                        });
                        self.px[at] = u32::from_le_bytes([b, g, r, 255]);
                    }
                }
            }
        }
    }

    /// Deixa ver o que estiver atrás da cena, da linha `from` para cima, e esconde aos poucos até
    /// `to`. Sobre o fundo liso nada muda: cada ponto vira a menor transparência que ainda dá a
    /// mesma cor, então a luz cai por cima do texto. Chamar por último.
    pub fn veil(&mut self, from: f32, to: f32) {
        let back = self.back.to_le_bytes().map(|v| v as f32);
        for y in 0..(to.ceil() as i32).clamp(0, self.h) {
            let r = ((y as f32 + 0.5 - from) / (to - from).max(1.)).clamp(0., 1.);
            let r = r * r * (3. - 2. * r);
            for p in &mut self.px[(y * self.w) as usize..((y + 1) * self.w) as usize] {
                let c = p.to_le_bytes().map(|v| v as f32);
                let need = (0..3).fold(0f32, |m, n| {
                    let (c, b) = (c[n], back[n]);
                    m.max(if c > b { (c - b) / (255. - b) } else if c < b { (b - c) / b } else { 0. })
                });
                let a = ((1. - (1. - need) * (1. - r)) * 255.).ceil().min(255.);
                *p = if a < 1. {
                    0
                } else {
                    let v = |n: usize| (back[n] + (c[n] - back[n]) * 255. / a).round().clamp(0., 255.) as u8;
                    u32::from_le_bytes([v(0), v(1), v(2), a as u8])
                };
            }
        }
    }

    fn shadow(&mut self, x: f32, y: f32, rx: f32, ry: f32, a: f32) {
        self.blob(x, y, rx, ry, [0.; 3], |p| a.max(0.) * (1. - p) * (1. - p));
    }

    /// Uma camada linha por linha: `place` diz onde cada altura do corpo foi parar.
    fn warp(&mut self, l: &Layer, z: f32, o: &Pose, ground: f32, place: impl Fn(f32, f32) -> (f32, f32)) {
        let to = |(x, y): (f32, f32)| (o.x + x * z, o.y - (y - ground) * z);
        let height = |q: f32| (SIDE / 2. - l.part.y - q) / UNIT + 0.24;
        let (up, low) = (to(place(0., height(0.))).1, to(place(0., height(l.part.h))).1);
        let (left, right) = ((l.part.x - SIDE / 2.) / UNIT, (l.part.x + l.part.w - SIDE / 2.) / UNIT);
        for r in (up.floor() as i32).max(0)..(low.ceil() as i32).min(self.floor) {
            let q = (r as f32 + 0.5 - up) / (low - up);
            let y = height(q * l.part.h);
            let (x0, x1) = (to(place(left, y)).0, to(place(right, y)).0);
            let step = l.w as f32 / (x1 - x0).max(1.);
            let v = q * l.h as f32 - 0.5;
            let from = (x0.floor() as i32).max(0);
            let mut u = (from as f32 + 0.5 - x0) * step - 0.5;
            for i in from..(x1.ceil() as i32).min(self.w) {
                let s = l.at(u, v);
                if s > 0 {
                    self.over((r * self.w + i) as usize, s);
                }
                u += step;
            }
        }
    }

    /// Uma peça solta, com o meio do desenho em (x, y), esticada e girada em volta de `pivot`.
    fn stamp(&mut self, l: &Layer, x: f32, y: f32, f: f32, how: Stamp) {
        let (sin, cos) = how.turn.sin_cos();
        // cantos da peça, medidos do meio do desenho original
        let (a, b) = (l.part.x - MIDDLE.0, l.part.y - MIDDLE.1);
        let (px, py) = (how.pivot.0, how.pivot.1);
        let out = |u: f32, v: f32| {
            let (u, v) = ((u - px) * f * how.sx, (v - py) * f * how.sy);
            (x + px * f + u * cos - v * sin, y + py * f + u * sin + v * cos)
        };
        let corners = [out(a, b), out(a + l.part.w, b), out(a, b + l.part.h), out(a + l.part.w, b + l.part.h)];
        let low = |g: fn(&(f32, f32)) -> f32| corners.iter().map(g).fold(f32::MAX, f32::min).floor() as i32;
        let high = |g: fn(&(f32, f32)) -> f32| corners.iter().map(g).fold(f32::MIN, f32::max).ceil() as i32;
        let (kx, ky) = (l.w as f32 / l.part.w, l.h as f32 / l.part.h);
        for j in low(|c| c.1).max(0)..high(|c| c.1).min(self.floor) {
            for i in low(|c| c.0).max(0)..high(|c| c.0).min(self.w) {
                let (dx, dy) = (i as f32 + 0.5 - x - px * f, j as f32 + 0.5 - y - py * f);
                let u = (dx * cos + dy * sin) / (f * how.sx) + px - a;
                let v = (dy * cos - dx * sin) / (f * how.sy) + py - b;
                let mut s = l.at(u * kx - 0.5, v * ky - 0.5);
                if s > 0 {
                    if how.alpha < 1. {
                        s = fade(s, (how.alpha * 255.) as u32);
                    }
                    self.over((j * self.w + i) as usize, s);
                }
            }
        }
    }

    fn pet(&mut self, look: &Look, o: &Pose) {
        let (s, z, ground) = (look.shape, o.z, look.shape.bottom);
        let f = z / UNIT;
        self.dim = (o.dim * 256.) as u32;
        let to = |(x, y): (f32, f32)| (o.x + x * z, o.y - (y - ground) * z);
        // preso ao chão, dobra e engorda conforme a altura
        let place = |x: f32, y: f32, deep: f32, lag: f32| {
            let k = (y - ground) / 2.;
            let wide = 1. + (1. - o.tall) * (1.25 - 0.8 * k);
            (
                x * wide + o.lean * k * k * 1.15 + o.gaze.0 * (0.028 * k + 0.075 * deep) + o.lag.0 * lag * k,
                ground + (y - ground) * o.tall + o.hop + o.gaze.1 * 0.055 * deep + o.lag.1 * lag * 0.6,
            )
        };
        let (x, y) = to((0., ground));
        self.shadow(x, y, s.width * 1.3 * z, 0.2 * z, 0.4);
        let (x, y) = to((o.lean * 0.2, ground + 0.015));
        self.shadow(x, y, s.width * (0.86 - o.hop * 2.) * z, 0.1 * z, 0.8 - o.hop * 4.);
        if o.hand > 0.01 {
            // o aceno, com o braço saindo de trás do corpo
            let h = o.hand;
            let (x, y) = to(place(s.ear * 0.64 + 0.59 * h, -0.41 + 0.91 * h, 0., 0.));
            let turn = -0.12 + 0.2 * (o.t * 8.).sin() * h;
            self.stamp(&look.arm, x, y, f, Stamp { turn, pivot: (-0.42 * h * UNIT, 0.36 * h * UNIT), ..Default::default() });
        }
        self.warp(&look.coat, z, o, ground, |x, y| place(x, y, 0., 0.));
        let eye_x = if look.face { s.eye[0].max(0.33) } else { s.eye[0] };
        for side in [-1., 1.] {
            let (x, y) = to(place(side * eye_x, s.eye[1] - 0.05 * o.sleep, 1., 0.));
            let far = 1. - 0.1 * o.gaze.0 * side;
            if o.open > 0.12 {
                self.stamp(&look.eye, x, y, f, Stamp { sx: far, sy: o.open, ..Default::default() });
            } else {
                self.stamp(&look.closed, x, y, f, Stamp { sx: far, turn: -o.lean * 0.5, ..Default::default() });
            }
        }
        let mouth = if look.face && s.eye[0] < 0.5 { s.mouth.min(s.eye[1] - 0.282) } else { s.mouth } - 0.05 * o.sleep;
        if o.talk < 0.6 {
            let (x, y) = to(place(0., mouth, 1., 0.));
            let how = Stamp { sx: 1. - 0.54 * o.sleep, turn: -o.lean * 0.5, alpha: 1. - o.talk / 0.6, ..Default::default() };
            self.stamp(&look.smile, x, y, f, how);
        }
        if o.talk > 0.3 {
            let ((x, y), k) = (to(place(0., mouth - 0.045, 1., 0.)), (o.talk - 0.3) / 0.7 * z);
            let (rx, ry) = ((0.03 + 0.026 * o.voice) * k, (0.02 + 0.042 * o.voice) * k);
            if rx > 0.1 && ry > 0.1 {
                // um pouco maior que a boca: a borda some em um ponto, sem serrilhado
                let edge = rx.min(ry);
                let grow = 1. + 0.5 / edge;
                self.blob(x, y, rx * grow, ry * grow, [0.04, 0.035, 0.043], |p| ((grow - p.sqrt() * grow) * edge).clamp(0., 1.));
            }
        }
        if let Some(top) = &look.top {
            let (deep, lag) = if look.face { (1., 0.) } else { (0.35, 1.) };
            self.warp(top, z, o, ground, |x, y| place(x, y, deep, lag));
        }
        if o.work > 0.01 {
            // o notebook sobe do chão, com as patinhas digitando atrás da tampa
            let y = ground + 0.36 - 0.9 * (1. - o.work);
            self.floor = ((o.y + 0.06 * z) as i32).min(self.h);
            let at = to((0., y + 0.1));
            self.shadow(at.0, at.1, 0.95 * z, 0.6 * z, 0.45 * o.work);
            let at = to((0., y));
            self.stamp(&look.laptop, at.0, at.1, f, Default::default());
            for side in [-1., 1.] {
                let at = to((side * 0.6, y + 0.36 + (o.t * 16. + side * 1.5).sin().max(0.) * 0.06));
                self.stamp(&look.paw, at.0, at.1, f, Default::default());
            }
            self.floor = self.h;
        }
    }
}

/// Uma luz em (x, y), com alcance `r` e força de 0 a 1.
pub struct Light<'a> {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub hex: &'a str,
    pub strength: f32,
}

/// A cor ao lado no círculo das cores (30 graus), na ordem da imagem. O amarelo vai para o
/// laranja, porque do outro lado fica esverdeado.
fn turn([b, g, r]: [f32; 3]) -> [f32; 3] {
    let angle = if r > 0.9 && g > 0.7 && b < 0.4 { -30f32 } else { 30. }.to_radians();
    let (cos, sin) = (angle.cos(), angle.sin() / 3f32.sqrt());
    let k = (1. - cos) / 3.;
    let mix = |x: f32, y: f32, z: f32| (x * (cos + k) + y * (k - sin) + z * (k + sin)).clamp(0., 1.);
    [mix(b, r, g), mix(g, b, r), mix(r, g, b)]
}

static GRAIN: LazyLock<Vec<f32>> = LazyLock::new(|| {
    (0..64 * 64).map(|n| (52.982918 * (0.06711056 * (n % 64) as f32 + 0.00583715 * (n / 64) as f32).fract()).fract()).collect()
});

#[derive(Clone, Copy)]
struct Stamp {
    sx: f32,
    sy: f32,
    turn: f32,
    pivot: (f32, f32),
    alpha: f32,
}

impl Default for Stamp {
    fn default() -> Self {
        Stamp { sx: 1., sy: 1., turn: 0., pivot: (0., 0.), alpha: 1. }
    }
}

impl Layer {
    #[inline(always)]
    fn at(&self, u: f32, v: f32) -> u32 {
        sample(self.w, self.h, &self.px, u, v)
    }
}

/// A cor num ponto entre os pontos da imagem; fora dela, nada.
#[inline(always)]
fn sample(wide: usize, tall: usize, px: &[u32], u: f32, v: f32) -> u32 {
    // uma casa a mais para o arredondamento valer também logo antes do zero
    let (u, v) = (((u + 1.) * 256.) as i32, ((v + 1.) * 256.) as i32);
    let (i, j, fu, fv) = ((u >> 8) - 1, (v >> 8) - 1, (u & 255) as u32, (v & 255) as u32);
    let (w, h) = (wide as i32, tall as i32);
    if u < 0 || v < 0 || i >= w || j >= h {
        return 0;
    }
    let get = |i: i32, j: i32| if i < 0 || j < 0 || i >= w || j >= h { 0 } else { px[(j * w + i) as usize] };
    let (a, b, c, d) = if i >= 0 && j >= 0 && i + 1 < w && j + 1 < h {
        let n = (j * w + i) as usize;
        let (up, low) = (&px[n..n + 2], &px[n + wide..n + wide + 2]);
        (up[0], up[1], low[0], low[1])
    } else {
        (get(i, j), get(i + 1, j), get(i, j + 1), get(i + 1, j + 1))
    };
    if a | b | c | d == 0 { 0 } else { mix(mix(a, b, fu), mix(c, d, fu), fv) }
}

const PAIR: u32 = 0x00ff_00ff;

/// Entre duas cores: `k` de 0 (a primeira) a 256 (a segunda).
#[inline(always)]
fn mix(a: u32, b: u32, k: u32) -> u32 {
    let low = ((a & PAIR) * (256 - k) + (b & PAIR) * k) >> 8;
    let high = ((a >> 8) & PAIR) * (256 - k) + ((b >> 8) & PAIR) * k;
    (low & PAIR) | (high & !PAIR)
}

/// A cor com a transparência multiplicada por `a` (de 0 a 255).
#[inline(always)]
fn fade(c: u32, a: u32) -> u32 {
    mix(0, c, a + (a >> 7))
}

/// O que identifica um desenho pronto: forma, cor, acessório e tamanho. Nos orbes, a forma é a peça
/// (`orb-1`) e o acessório é o tema; nos slimes, a forma é `slime-dome`.
pub type LookKey = (String, String, String, u32);

/// Quem aparece na sala, pronto para ser desenhado.
#[allow(clippy::large_enum_variant)] // são poucos, e vivem soltos na tela
pub enum Cast {
    Pet(Look),
    Orb(orbs::Orb),
    Slime(slimes::Slime),
}

fn orb_of(key: &LookKey, z: f32) -> Option<orbs::Orb> {
    let style = key.0.strip_prefix("orb-")?.parse().ok()?;
    Some(orbs::make(style, &key.1, key.2 == "dark", z))
}

/// Monta o desenho para até `key.3` pontos por unidade. Chamar fora da tela.
pub fn cast(key: &LookKey) -> Cast {
    let z = key.3 as f32;
    if let Some(shape) = key.0.strip_prefix("slime-") {
        return Cast::Slime(slimes::make(shape, &key.1, z));
    }
    orb_of(key, z).map_or_else(|| Cast::Pet(dress(&key.0, &key.2, &key.1, z)), Cast::Orb)
}

/// A miniatura, com `key.3` pontos de lado.
pub fn picture(key: &LookKey) -> Arc<RenderImage> {
    if let Some(shape) = key.0.strip_prefix("slime-") {
        return slimes::portrait(&slimes::make(shape, &key.1, key.3 as f32 * 0.5), key.3);
    }
    match orb_of(key, key.3 as f32 * 0.52) {
        Some(orb) => orbs::portrait(&orb, key.3),
        None => portrait(&key.0, &key.2, &key.1, key.3),
    }
}

/// De pé na borda de baixo do quadrado, todos na mesma escala; quem dorme fica de olhos fechados.
pub fn standing(key: &LookKey, awake: bool) -> Arc<RenderImage> {
    // orbes e slimes não têm olhos para fechar
    if key.0.starts_with("orb-") || key.0.starts_with("slime-") {
        return picture(key);
    }
    let n = key.3 as f32;
    let z = n / 3.1;
    let look = dress(&key.0, &key.2, &key.1, z);
    let mut c = Canvas::new(key.3, key.3, None);
    let (open, sleep, tall) = if awake { (1., 0., 1.) } else { (0., 1., 0.94) };
    c.pet(&look, &Pose { x: n / 2., y: n * 0.94, z, tall, open, sleep, ..Default::default() });
    c.image()
}

impl Canvas {
    pub fn show(&mut self, who: &Cast, o: &Pose) {
        match who {
            Cast::Pet(look) => self.pet(look, o),
            Cast::Orb(orb) => self.orb(orb, o),
            Cast::Slime(slime) => self.slime(slime, o),
        }
    }
}

/// Um bichinho parado, para as miniaturas: `side` pontos de lado, fundo transparente.
fn portrait(shape: &str, item: &str, hex: &str, side: u32) -> Arc<RenderImage> {
    let n = side as f32;
    let z = n / if item == "none" { 2.8 } else { 3.1 };
    let look = dress(shape, item, hex, z);
    let mut c = Canvas::new(side, side, None);
    c.pet(&look, &Pose { x: n / 2., y: n * 0.9, z, tall: 1., open: 1., ..Default::default() });
    c.image()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pet_can_be_drawn() {
        std::thread::scope(|s| {
            for (shape, _) in SHAPES {
                s.spawn(move || {
                    for (item, _) in ITEMS {
                        assert!(item == "none" || TABLE.shapes[shape].items.contains_key(item), "{shape} {item}");
                        let look = dress(shape, item, "12b886", 24.);
                        assert!(look.coat.px.iter().any(|p| p >> 24 == 255), "{shape}");
                        assert!(look.top.iter().all(|t| t.px.iter().any(|p| p >> 24 > 200)), "{shape} {item}");
                    }
                });
            }
        });
    }

    #[test]
    fn a_wave_leaves_and_passes() {
        let w = |begun, ended| Wave { x: 0., y: 0., begun, ended, reach: 500. };
        let most = |w: &Wave, a: usize, b: usize| (a..b).map(|d| w.height(d as f32).abs()).fold(0., f32::max);
        // ainda não chegou lá longe
        assert!(most(&w(1., None), 10, 100) > 0.4 && most(&w(1., None), 151, 500) == 0.);
        // parou: perto dele já acalmou, longe ainda passa
        let last = w(4., Some(1.5));
        assert!(most(&last, 0, 100) == 0. && most(&last, 200, 350) > 0.3);
        assert!(Wave::gone(5., 500.) && !Wave::gone(1., 500.));
        assert!((0..500).all(|d| w(9., None).height(d as f32).abs() <= 1.));
    }

    #[test]
    fn the_veil_keeps_the_light() {
        for back in [[0x17u8; 3], [0xfc; 3]] {
            let mut c = Canvas::new(160, 120, Some(back));
            c.lights(&[Light { x: 80., y: 90., r: 80., hex: "ff6a13", strength: 1. }]);
            let before = c.px.clone();
            c.veil(20., 80.);
            for (at, (old, new)) in before.iter().zip(&c.px).enumerate() {
                let (old, new) = (old.to_le_bytes(), new.to_le_bytes());
                let a = new[3] as f32 / 255.;
                for n in 0..3 {
                    let seen = back[n] as f32 * (1. - a) + new[n] as f32 * a;
                    assert!((seen - old[n] as f32).abs() <= 1., "{at} {old:?} {new:?}");
                }
                assert!(at / 160 < 80 || new[3] == 255);
            }
        }
    }

    #[test]
    fn keeps_the_chosen_colour() {
        let look = dress("ball", "none", "1a80ff", 60.);
        let p = look.coat.px[look.coat.w * (look.coat.h / 2) + look.coat.w / 2].to_le_bytes();
        assert!(p[0] > p[1] && p[1] > p[2], "{p:?}");
    }

    /// `FOTO=/pasta cargo test pets_photo -- --ignored` grava uma foto e diz quanto cada quadro leva.
    #[test]
    #[ignore]
    fn pets_photo() {
        let looks = [("cloud", "beret", "ff6a13"), ("frog", "none", "12b886"), ("square", "glasses", "1a80ff"), ("triangle", "bow", "ff3d9a"), ("ball", "cowboy", "f4f4f4")]
            .map(|(s, i, c)| (dress(s, i, c, 130.), c));
        let mut last = None;
        let start = std::time::Instant::now();
        for _ in 0..60 {
            let mut c = Canvas::new(1100, 460, Some([0x17; 3]));
            let light = |i: usize| Light { x: 130. + 210. * i as f32, y: 300., r: if i == 0 { 330. } else { 230. }, hex: looks[i].1, strength: if i == 0 { 1. } else { 0.3 } };
            c.lights(&[light(0), light(1), light(2), light(3), light(4)]);
            c.dots((550., 420.), (590., 380., 60.), &[], 1.);
            for (i, (look, _)) in looks.iter().enumerate() {
                let p = Pose { x: 130. + 210. * i as f32, y: 440., z: 105., t: 1.3, tall: 1., open: 1., ..Default::default() };
                let p = match i {
                    0 => Pose { talk: 1., voice: 0.7, lean: 0.06, z: 126., ..p },
                    1 => Pose { work: 1., gaze: (0.3, -0.95), ..p },
                    2 => Pose { dim: 0.5, gaze: (-1., 0.1), ..p },
                    3 => Pose { hand: 1., hop: 0.04, ..p },
                    _ => Pose { sleep: 1., open: 0., tall: 0.92, ..p },
                };
                c.pet(look, &p);
            }
            last = Some(c.image());
        }
        println!("{:.2} ms", start.elapsed().as_secs_f64() * 1000. / 60.);
        let image = last.unwrap();
        let mut bytes = image.as_bytes(0).unwrap().to_vec();
        bytes.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
        let dir = std::env::var("FOTO").unwrap();
        image::save_buffer(format!("{dir}/pets.png"), &bytes, 1100, 460, image::ColorType::Rgba8).unwrap();
    }
}
