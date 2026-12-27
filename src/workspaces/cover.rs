//! A arte de um projeto: um degradê de quatro cores com jitter (cada ponto busca a cor um pouco
//! ao lado, o que deixa um grão fino). Sai toda de um número sorteado, guardado no projeto.
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

/// Lado da arte redonda, em pixels (a maior exibição é de 72).
const ROUND: u32 = 144;

/// Do escuro ao claro. A primeira é a laranja da marca.
const PALETTES: [[u32; 4]; 10] = [
    [0x2a0710, 0xd5283f, 0xff8a3c, 0xffe28a],
    [0x14082e, 0x5b2bd9, 0xff5fa8, 0xffd59a],
    [0x04202c, 0x0b7a75, 0x5fe0b0, 0xf6f7c1],
    [0x0a1033, 0x1c4fff, 0x5cc8ff, 0xffe9d6],
    [0x2b0626, 0xb3126b, 0xff6f61, 0xffd3b0],
    [0x07210f, 0x1f8a3b, 0xa5dc4a, 0xfff6b8],
    [0x1a0b3b, 0x7a35f0, 0xc58bff, 0xffe3f4],
    [0x08192b, 0x2b6f9e, 0xf08a5d, 0xffe0b5],
    [0x26100a, 0x8f4a1f, 0xe0a458, 0xfbeed0],
    [0x10122b, 0x3d3fae, 0x3fd0c9, 0xe9ffd9],
];

/// Um número novo a cada chamada, com as chaves aleatórias que a biblioteca padrão já sorteia.
fn random() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish() as u32
}

/// Um desenho sorteado, de uma cor que não esteja em `used` enquanto houver alguma livre.
pub fn fresh(used: &[u32]) -> u32 {
    let n = PALETTES.len() as u32;
    let mut free: Vec<u32> = (0..n).filter(|c| used.iter().all(|u| u % n != *c)).collect();
    if free.is_empty() {
        free = (0..n).collect();
    }
    random() / n / 2 * n + free[random() as usize % free.len()]
}

/// Quantas cores há para escolher.
pub const COLORS: u32 = PALETTES.len() as u32;

/// O mesmo desenho, nesta cor.
pub fn tinted(art: u32, color: u32) -> u32 {
    art / COLORS * COLORS + color
}

/// Outro desenho, na mesma cor.
pub fn again(art: u32) -> u32 {
    random() / COLORS / 2 * COLORS + art % COLORS
}

/// Sorteio que se repete para o mesmo número (splitmix64).
struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }

    fn range(&mut self, from: f32, to: f32) -> f32 {
        from + (to - from) * self.roll()
    }
}

/// O degradê: manchas de luz com a posição entortada. `x` vai de 0 a 1 e `y`, de 0 a 0,375.
struct Art {
    stops: [[f32; 3]; 4],
    bend: [f32; 3],
    spots: [[f32; 4]; 4],
    low: f32,
    high: f32,
}

impl Art {
    fn new(art: u32) -> Self {
        let mut dice = Dice(art as u64);
        let bend = std::array::from_fn(|_| dice.range(0., std::f32::consts::TAU));
        let spots = std::array::from_fn(|_| {
            [dice.range(0., 1.), dice.range(-0.05, 0.42), dice.range(0.16, 0.34), dice.range(0.6, 1.)]
        });
        let stops = PALETTES[art as usize % PALETTES.len()].map(|c| [c >> 16 & 255, c >> 8 & 255, c & 255].map(|v| v as f32 / 255.));
        let mut this = Self { stops, bend, spots, low: 0., high: 1. };
        // do ponto mais escuro ao mais claro, para toda arte usar as quatro cores
        let (mut low, mut high) = (f32::MAX, f32::MIN);
        for i in 0..64 * 24 {
            let v = this.light((i % 64) as f32 / 63., (i / 64) as f32 / 23. * 0.375);
            (low, high) = (low.min(v), high.max(v));
        }
        (this.low, this.high) = (low, high);
        this
    }

    fn light(&self, x: f32, y: f32) -> f32 {
        let [a, b, c] = self.bend;
        let u = x + 0.1 * (y * 7. + a).sin() + 0.05 * (x * 9. + b).sin();
        let v = y + 0.08 * (x * 6. + c).sin();
        let spots = self.spots.iter().map(|[sx, sy, r, k]| k * (-((u - sx).powi(2) + (v - sy).powi(2)) / (r * r)).exp());
        spots.sum::<f32>() + 0.5 * (x * a.cos() + y * a.sin())
    }

    fn color(&self, x: f32, y: f32) -> [f32; 3] {
        let at = ((self.light(x, y) - self.low) / (self.high - self.low)).clamp(0., 1.) * 3.;
        let i = (at as usize).min(2);
        let t = at - i as f32;
        std::array::from_fn(|c| self.stops[i][c] * (1. - t) + self.stops[i + 1][c] * t)
    }
}

/// Pinta com jitter: a cor vem de um ponto sorteado em volta. `color` recebe posições de 0 a 1.
fn paint(w: u32, h: u32, spread: f32, color: impl Fn(f32, f32) -> [f32; 3]) -> Arc<RenderImage> {
    let mut dice = Dice(7);
    let all = image::RgbaImage::from_fn(w, h, |x, y| {
        let turn = dice.range(0., std::f32::consts::TAU);
        // distância com distribuição normal: quase sempre perto
        let far = spread * (-2. * (1. - dice.roll()).ln()).sqrt() * (std::f32::consts::TAU * dice.roll()).cos();
        let at = |v: u32, d: f32, n: u32| ((v as f32 + 0.5 + d) / n as f32).clamp(0., 1.);
        let c = color(at(x, far * turn.cos(), w), at(y, far * turn.sin(), h)).map(|v| (v * 255.).round().clamp(0., 255.) as u8);
        // o app desenha em BGRA
        image::Rgba([c[2], c[1], c[0], 255])
    });
    Arc::new(RenderImage::new(vec![image::Frame::new(all)]))
}

/// A arte inteira num quadrado, para o cartão e os círculos. Pequena, é desenhada na hora.
pub fn round(art: u32) -> Arc<RenderImage> {
    thread_local! {
        static READY: RefCell<HashMap<u32, Arc<RenderImage>>> = Default::default();
    }
    READY.with_borrow_mut(|r| {
        r.entry(art)
            .or_insert_with(|| {
                let art = Art::new(art);
                paint(ROUND, ROUND, 4., |x, y| art.color(x, y * 0.375))
            })
            .clone()
    })
}

#[cfg(test)]
mod tests {
    use super::{PALETTES, again, fresh, round, tinted};

    #[test]
    fn colors_do_not_repeat_while_there_are_others() {
        let n = PALETTES.len() as u32;
        let mut used = vec![];
        for _ in 0..n {
            used.push(fresh(&used));
        }
        assert_eq!(used.iter().map(|a| a % n).collect::<std::collections::HashSet<_>>().len(), n as usize);
        assert!(!used.contains(&fresh(&used)));
        let art = used[0];
        assert_eq!((tinted(art, 7) % n, tinted(art, 7) / n, tinted(art, art % n)), (7, art / n, art));
        let next = again(art);
        assert!(next % n == art % n && next != art);
    }

    #[test]
    fn the_same_number_is_the_same_art() {
        assert_eq!(super::Art::new(40).color(0.3, 0.1), super::Art::new(40).color(0.3, 0.1));
        assert_ne!(round(40).as_bytes(0), round(41).as_bytes(0));
    }
}
