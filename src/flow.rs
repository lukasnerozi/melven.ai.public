//! Quais mensagens da conversa são desenhadas. As que estão longe da vista viram um espaço da altura
//! delas, então um quadro custa o mesmo numa conversa curta e numa de 500 mensagens.
//!
//! A altura de cada uma é medida uma vez. Ao abrir uma conversa valem palpites, e só as que estão perto da
//! vista são medidas, aos poucos e escondidas; o que muda acima da vista é somado à rolagem, e nada pula.
//! Medir a conversa inteira ao abrir segurava a tela por segundos (925 mensagens: 25 quadros por segundo).

/// Espaço acima da primeira mensagem e entre elas.
pub const TOP: f32 = 48.;
pub const GAP: f32 = 28.;
/// Quantas são medidas por quadro.
const BATCH: usize = 2;
/// Até quantas telas de distância elas são medidas.
const AHEAD: f32 = 3.;
/// A hora e o botão de copiar passam um pouco da mensagem.
const MARGIN: f32 = 64.;

#[derive(Clone, Copy)]
struct Row {
    key: u64,
    width: f32,
    height: f32,
    /// medida, e não um palpite
    sure: bool,
    /// tem imagem do computador: muda de altura quando ela termina de abrir
    pictures: bool,
}

/// Uma medida feita na tela.
#[derive(Clone, Copy)]
pub struct Size {
    pub key: u64,
    pub width: f32,
    pub height: f32,
    /// o texto já terminou de ser preparado
    pub ready: bool,
}

#[derive(Default)]
pub struct Flow {
    chat: String,
    width: f32,
    rows: Vec<Row>,
    /// medidas das escondidas, que entram no próximo quadro
    later: Vec<(usize, Size)>,
    /// da primeira à última mensagem por onde a seleção de texto passou
    held: Option<(usize, usize)>,
    pressed: bool,
    grow: bool,
}

/// O que se sabe da tela antes de desenhar.
pub struct View {
    pub top: f32,
    pub height: f32,
    /// está preso ao fim (conversa recém-aberta)
    pub bottom: bool,
    /// há texto selecionado
    pub selection: bool,
    /// quantas imagens já abriram
    pub pictures: usize,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Slot {
    Draw,
    Space(f32),
}

pub struct Plan {
    pub slots: Vec<Slot>,
    /// a identidade de cada mensagem, para devolver com a medida
    pub keys: Vec<u64>,
    /// as que são desenhadas escondidas, só para medir
    pub measure: Vec<usize>,
    /// quanto o que está acima da vista cresceu
    pub shift: f32,
    /// ainda há o que medir
    pub more: bool,
}

impl Flow {
    /// `items` traz, de cada mensagem, um número que muda quando a altura pode mudar e um palpite dela.
    pub fn plan(&mut self, chat: &str, items: &[(u64, f32)], view: View) -> Plan {
        if self.chat != chat {
            *self = Self { chat: chat.into(), width: self.width, ..Default::default() };
        }
        self.rows.truncate(items.len());
        for (i, &(key, guess)) in items.iter().enumerate() {
            let Some(row) = self.rows.get_mut(i) else {
                self.rows.push(Row { key, width: 0., height: guess, sure: false, pictures: false });
                continue;
            };
            let key = if row.pictures { key ^ (view.pictures as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) } else { key };
            if row.key != key {
                (row.key, row.sure) = (key, false);
            }
        }
        // as escondidas de um quadro atrás: a primeira à vista fica onde está
        let mut y = TOP;
        let first = self.rows.iter().position(|r| {
            y += r.height + GAP;
            y > view.top
        });
        let mut shift = 0.;
        for (i, size) in std::mem::take(&mut self.later) {
            let Some(row) = self.rows.get_mut(i).filter(|r| r.key == size.key) else { continue };
            if first.is_none_or(|f| i < f) {
                shift += size.height - row.height;
            }
            (row.width, row.height, row.sure) = (size.width, size.height, size.ready);
        }
        let known = |r: &Row| r.sure && (r.width - self.width).abs() < 0.5;
        let last = self.rows.len().saturating_sub(1);
        let total = TOP + self.rows.iter().map(|r| r.height + GAP).sum::<f32>();
        let top = if view.bottom { total - view.height } else { view.top + shift };
        let within = |from: f32, to: f32, by: f32| to > top - by && from < top + view.height + by;

        let (mut slots, mut far) = (Vec::with_capacity(self.rows.len()), vec![]);
        let mut seen: Option<(usize, usize)> = None;
        let mut ahead = Vec::with_capacity(self.rows.len());
        let mut y = TOP;
        for (i, row) in self.rows.iter().enumerate() {
            let (from, to) = (y, y + row.height);
            y = to + GAP;
            let shown = within(from, to, MARGIN);
            ahead.push(within(from, to, view.height * AHEAD));
            if shown {
                seen = Some((seen.map_or(i, |s| s.0), i));
            }
            // uma sem medida só entra direto se estiver à vista: a altura real dela empurraria as outras
            let near = within(from, to, view.height) && (view.bottom || known(row));
            slots.push(if shown || near || i == last { Slot::Draw } else { Slot::Space(row.height) });
        }
        if !view.selection {
            self.held = None;
        } else if self.pressed || self.grow {
            self.held = match (self.held, seen) {
                (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))),
                (a, b) => a.or(b),
            };
        }
        self.grow = false;
        if let Some((a, b)) = self.held {
            slots.iter_mut().take(b + 1).skip(a).for_each(|s| *s = Slot::Draw);
        }
        let mut more = false;
        for (i, row) in self.rows.iter().enumerate().filter(|(i, r)| ahead[*i] && !known(r)) {
            more = true;
            if slots[i] != Slot::Draw {
                far.push((seen.map_or(last - i, |(a, b)| if i < a { a - i } else { i.saturating_sub(b) }), i, row.key));
            }
        }
        // primeiro as mais perto da vista
        far.sort_unstable();
        let measure = far.into_iter().take(BATCH).map(|(_, i, _)| i).collect();
        Plan { slots, keys: self.rows.iter().map(|r| r.key).collect(), measure, shift, more }
    }

    /// Uma mensagem à vista foi medida. Diz se é preciso desenhar de novo.
    pub fn drawn(&mut self, i: usize, size: Size) -> bool {
        let Some(row) = self.rows.get_mut(i).filter(|r| r.key == size.key) else { return false };
        let changed = (row.height - size.height).abs() > 0.5 || (self.width - size.width).abs() > 0.5;
        (row.width, row.height, row.sure) = (size.width, size.height, size.ready);
        self.width = size.width;
        changed
    }

    /// Uma escondida foi medida.
    pub fn hidden(&mut self, i: usize, size: Size) {
        self.later.push((i, size));
    }

    pub fn has_pictures(&mut self, i: usize) {
        if let Some(row) = self.rows.get_mut(i) {
            row.pictures = true;
        }
    }

    /// O botão do mouse na conversa: enquanto apertado, a seleção de texto pode crescer.
    pub fn press(&mut self, down: bool) {
        (self.pressed, self.grow) = (down, true);
    }
}

#[cfg(test)]
mod tests {
    use super::{Flow, GAP, Plan, Size, Slot, TOP, View};

    const TALL: f32 = 100.;

    fn view(top: f32) -> View {
        View { top, height: 600., bottom: false, selection: false, pictures: 0 }
    }

    /// Desenha um quadro: devolve as medidas, com a altura real de cada mensagem.
    fn frame(f: &mut Flow, p: &Plan, width: f32, real: f32) {
        for (i, s) in p.slots.iter().enumerate() {
            if *s == Slot::Draw {
                f.drawn(i, Size { key: p.keys[i], width, height: real, ready: true });
            }
        }
        for &i in &p.measure {
            f.hidden(i, Size { key: p.keys[i], width, height: real, ready: true });
        }
    }

    fn drawn(p: &Plan) -> Vec<usize> {
        (0..p.slots.len()).filter(|&i| p.slots[i] == Slot::Draw).collect()
    }

    /// Uma conversa de 500 já medida, lida em `top`.
    fn read(f: &mut Flow, items: &[(u64, f32)], top: f32) -> f32 {
        let mut top = top;
        for _ in 0..200 {
            let p = f.plan("a", items, view(top));
            top += p.shift;
            if !p.more {
                return top;
            }
            frame(f, &p, 640., TALL);
        }
        panic!("nunca terminou de medir");
    }

    #[test]
    fn a_long_chat_draws_only_what_is_near() {
        let (mut f, items) = (Flow::default(), vec![(1, 60.); 500]);
        let top = read(&mut f, &items, 20_000.);
        let p = f.plan("a", &items, view(top));
        // três telas de 600, com mensagens de 128, e a última
        assert!(drawn(&p).len() <= 18, "{:?}", drawn(&p));
        assert!(p.measure.is_empty());
        let spaces: f32 = p.slots.iter().map(|s| if let Slot::Space(h) = s { *h } else { TALL } + GAP).sum();
        // só as de perto foram medidas; as outras seguem com o palpite
        let sure = f.rows.iter().filter(|r| r.sure).count();
        assert!((18..60).contains(&sure), "{sure}");
        assert_eq!(spaces, sure as f32 * (TALL + GAP) + (500 - sure) as f32 * (60. + GAP));
    }

    #[test]
    fn measuring_what_is_above_does_not_move_the_text() {
        let (mut f, items) = (Flow::default(), vec![(1, 60.); 100]);
        let mut top = 4_000.;
        let place = |f: &Flow, n: usize, top: f32| TOP + f.rows[..n].iter().map(|r| r.height + GAP).sum::<f32>() - top;
        // o primeiro quadro mede as que estão à vista; daí em diante, nada anda
        let p = f.plan("a", &items, view(top));
        frame(&mut f, &p, 640., TALL);
        let n = (0..100).find(|&n| place(&f, n, top) > 0.).unwrap();
        let before = place(&f, n, top);
        for _ in 0..40 {
            let p = f.plan("a", &items, view(top));
            top += p.shift;
            assert!((place(&f, n, top) - before).abs() < 0.01);
            frame(&mut f, &p, 640., TALL);
        }
        assert!(!f.plan("a", &items, view(top)).more);
    }

    #[test]
    fn opening_shows_the_end() {
        let (mut f, items) = (Flow::default(), vec![(1, 60.); 300]);
        let p = f.plan("a", &items, View { bottom: true, ..view(0.) });
        let all = drawn(&p);
        assert_eq!(*all.last().unwrap(), 299);
        // uma tela inteira de folga, mesmo com os palpites, e nenhuma do começo
        assert!(all.len() as f32 * (60. + GAP) > 1100. && all[0] > 270, "{all:?}");
    }

    #[test]
    fn changes_are_measured_again() {
        let (mut f, mut items) = (Flow::default(), vec![(1, 60.); 100]);
        let top = read(&mut f, &items, 9_000.);
        // uma fala corrigida fora da vista: a de perto é medida; a de longe, só quando a vista chegar lá
        let near = drawn(&f.plan("a", &items, view(top)))[0] - 2;
        (items[3].0, items[near].0) = (2, 2);
        assert_eq!(f.plan("a", &items, view(top)).measure, [near]);
        // a coluna mudou de largura
        let top = read(&mut f, &items, top);
        let p = f.plan("a", &items, view(top));
        assert!(!p.more);
        frame(&mut f, &p, 500., 140.);
        let p = f.plan("a", &items, view(top));
        assert!(p.more && p.measure.len() == super::BATCH);
        // uma imagem abriu: só quem tem imagem
        let top = read(&mut f, &items, top);
        let pic = drawn(&f.plan("a", &items, view(top)))[0] - 2;
        f.has_pictures(pic);
        let p = f.plan("a", &items, View { pictures: 1, ..view(top) });
        assert_eq!(p.measure, [pic]);
        // outra conversa começa do zero
        assert!(f.plan("b", &items, view(0.)).more);
    }

    #[test]
    fn text_still_being_prepared_is_not_final() {
        let (mut f, items) = (Flow::default(), vec![(1, 60.); 3]);
        let p = f.plan("a", &items, view(0.));
        for (i, &key) in p.keys.iter().enumerate() {
            f.drawn(i, Size { key, width: 640., height: 10., ready: i != 1 });
        }
        assert!(f.plan("a", &items, view(0.)).more);
        f.drawn(1, Size { key: p.keys[1], width: 640., height: 900., ready: true });
        assert!(!f.plan("a", &items, view(0.)).more);
    }

    #[test]
    fn selected_text_stays_drawn() {
        let (mut f, items) = (Flow::default(), vec![(1, 60.); 200]);
        read(&mut f, &items, 1_000.);
        let pick = |f: &mut Flow, top: f32| drawn(&f.plan("a", &items, View { selection: true, ..view(top) }));
        // arrastou de uma ponta a outra: tudo que ficou no meio continua lá
        f.press(true);
        let start = pick(&mut f, 1_000.)[5];
        let end = pick(&mut f, 9_000.);
        assert!((start..end[5]).all(|i| end.contains(&i)));
        // soltou: rolar para longe não aumenta o trecho
        f.press(false);
        pick(&mut f, 9_000.);
        assert!(!pick(&mut f, 20_000.).contains(&120));
        assert!(pick(&mut f, 20_000.).contains(&start));
        // sem seleção, volta ao normal
        assert!(!drawn(&f.plan("a", &items, view(20_000.))).contains(&start));
    }
}
