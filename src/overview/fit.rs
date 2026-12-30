//! O encaixe dos cartões: cada um tem a altura do que mostra e sobe até onde couber, sem esticar a linha toda.
use super::GAP;
use gpui_kit::*;

/// Até esta diferença, o cartão cresce para o pé alinhar com o do lado.
const EVEN: f32 = 72.;
/// Colunas com o topo parecido contam como iguais: o cartão vai para a da esquerda, na ordem da pessoa.
const NEAR: f32 = 24.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Spot {
    col: usize,
    top: f32,
    tall: f32,
}

/// Onde cada cartão fica, de (colunas, altura), e a altura de tudo.
fn place(cards: &[(usize, f32)], cols: usize) -> (Vec<Spot>, f32) {
    let mut ends = vec![0f32; cols];
    let mut spots: Vec<Spot> = vec![];
    // o topo de um cartão desta largura começando na coluna `c`
    let top = |ends: &[f32], c: usize, span: usize| ends[c..c + span].iter().copied().fold(0., f32::max);
    let first = |ends: &[f32], span: usize| (0..=cols - span).map(|c| top(ends, c, span)).fold(f32::MAX, f32::min);
    for (i, &(span, tall)) in cards.iter().enumerate() {
        let best = first(&ends, span);
        // entre as que servem, a que deixa o próximo subir mais; empatou, a da esquerda
        let after = |c: usize| {
            let mut ends = ends.clone();
            let end = top(&ends, c, span) + tall + GAP;
            ends[c..c + span].fill(end);
            cards.get(i + 1).map_or(0., |next| first(&ends, next.0))
        };
        let good: Vec<(usize, f32)> = (0..=cols - span).filter(|c| top(&ends, *c, span) <= best + NEAR).map(|c| (c, after(c))).collect();
        let least = good.iter().map(|g| g.1).fold(f32::MAX, f32::min);
        let col = good.iter().find(|g| g.1 <= least + NEAR).map_or(0, |g| g.0);
        let spot = Spot { col, top: top(&ends, col, span), tall };
        ends[col..col + span].fill(spot.top + tall + GAP);
        spots.push(spot);
    }
    let all = ends.into_iter().fold(0., f32::max);
    for i in 0..spots.len() {
        let (a, span) = (spots[i], cards[i].0);
        // o que vem logo abaixo, em qualquer das colunas dele; sem nada, o fim da página
        let below = (0..spots.len())
            .filter(|j| spots[*j].top > a.top && spots[*j].col < a.col + span && a.col < spots[*j].col + cards[*j].0)
            .map(|j| spots[j].top)
            .fold(all, f32::min);
        let room = below - GAP - a.top;
        if room - a.tall <= EVEN {
            spots[i].tall = room.max(a.tall);
        }
    }
    (spots, (all - GAP).max(0.))
}

/// Os cartões encaixados. Cada um vem com quantas colunas ocupa e com `min_h_full`, para poder crescer.
pub(super) struct Fit {
    pub cards: Vec<(usize, AnyElement)>,
    pub cols: usize,
    /// a largura de uma coluna
    pub one: f32,
}

impl Element for Fit {
    type RequestLayoutState = Vec<Spot>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, Vec<Spot>) {
        let (cols, one) = (self.cols, self.one);
        let wide = |span: usize| AvailableSpace::Definite(px(one * span as f32 + GAP * (span - 1) as f32));
        let sizes: Vec<(usize, f32)> = self
            .cards
            .iter_mut()
            .map(|(span, card)| (*span, card.layout_as_root(size(wide(*span), AvailableSpace::MinContent), window, cx).height.into()))
            .collect();
        let (spots, tall) = place(&sizes, cols);
        for ((span, card), (spot, (_, own))) in self.cards.iter_mut().zip(spots.iter().zip(&sizes)) {
            if spot.tall > *own {
                card.layout_as_root(size(wide(*span), AvailableSpace::Definite(px(spot.tall))), window, cx);
            }
        }
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = px(tall).into();
        style.flex_shrink = 0.;
        (window.request_layout(style, [], cx), spots)
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, spots: &mut Vec<Spot>, window: &mut Window, cx: &mut App) {
        for ((_, card), spot) in self.cards.iter_mut().zip(spots) {
            card.prepaint_at(bounds.origin + point(px((self.one + GAP) * spot.col as f32), px(spot.top)), window, cx);
        }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut Vec<Spot>, _: &mut (), window: &mut Window, cx: &mut App) {
        for (_, card) in &mut self.cards {
            card.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{EVEN, GAP, Spot, place};

    fn at(cards: &[(usize, f32)], cols: usize) -> Vec<(usize, f32, f32)> {
        place(cards, cols).0.iter().map(|Spot { col, top, tall }| (*col, *top, *tall)).collect()
    }

    #[test]
    fn a_short_card_does_not_stretch_and_the_next_one_moves_up() {
        // baixo e largo ao lado de um alto: o de baixo entra no espaço dele
        let spots = at(&[(1, 400.), (2, 180.), (1, 206.)], 3);
        assert_eq!(spots, [(0, 0., 400.), (1, 0., 180.), (1, 180. + GAP, 206.)]);
        // a meta vai para a direita, e o largo que vem depois não deixa buraco à esquerda
        let spots = at(&[(1, 334.), (2, 225.), (1, 325.), (2, 370.)], 3);
        assert_eq!((spots[2].0, spots[3].0, spots[3].1), (2, 0, 334. + GAP));
        // sozinho, fica com a própria altura
        assert_eq!(at(&[(1, 400.), (2, 180.)], 3)[1], (1, 0., 180.));
    }

    #[test]
    fn small_differences_line_up() {
        let spots = at(&[(1, 300.), (1, 300. - EVEN), (1, 300. - EVEN - 1.), (3, 100.)], 3);
        assert_eq!(spots.iter().map(|s| s.2).collect::<Vec<_>>(), [300., 300., 300. - EVEN - 1., 100.]);
        assert_eq!(spots[3].1, 300. + GAP);
    }

    #[test]
    fn the_order_holds_and_nothing_overlaps() {
        // quase da mesma altura: o próximo começa pela esquerda
        assert_eq!(at(&[(2, 300.), (1, 290.), (1, 200.), (2, 200.)], 3)[2].0, 0);
        assert_eq!(place(&[], 3), (vec![], 0.));
        let cards: Vec<(usize, f32)> = (0..40).map(|i| (1 + i * 7 % 3, 80. + (i * 53 % 300) as f32)).collect();
        for cols in [2, 3] {
            let cards: Vec<_> = cards.iter().map(|c| (c.0.min(cols), c.1)).collect();
            let (spots, tall) = place(&cards, cols);
            for (i, a) in spots.iter().enumerate() {
                assert!(a.col + cards[i].0 <= cols && a.tall >= cards[i].1 && a.top + a.tall <= tall + 0.1);
                for (j, b) in spots.iter().enumerate().skip(i + 1) {
                    let aside = a.col + cards[i].0 <= b.col || b.col + cards[j].0 <= a.col;
                    assert!(aside || a.top + a.tall + GAP <= b.top + 0.1 || b.top + b.tall + GAP <= a.top + 0.1, "{i} {j}");
                }
            }
        }
    }
}
