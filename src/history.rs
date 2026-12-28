//! A conversa que aparece acima dos bichinhos. É uma view à parte, guardada pelo GPUI: a sala se
//! redesenha a cada quadro, e a conversa só quando muda. As mensagens são as mesmas do chat aberto
//! (`MelvenApp::render_items`).
use crate::ds::{Glide, ds};
use crate::wheel::Wheel;
use crate::MelvenApp;
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::{Duration, Instant};

/// As mais antigas ficam só no chat aberto.
pub const MOST: usize = 60;
/// Faixa em que o texto some antes de chegar nos bichinhos.
pub const RAMP: f32 = 64.;
/// O texto de quem responde começa depois do ícone, como no chat aberto.
pub const INDENT: f32 = 30.;

/// Tempo para o texto novo ser medido.
const MEASURE: Duration = Duration::from_millis(400);

/// O que muda a aparência da conversa: se é igual, o desenho guardado serve.
#[derive(PartialEq, Clone, Default)]
pub struct Key {
    pub chat: String,
    /// quantas mensagens, e o tamanho das últimas
    pub size: (usize, usize),
    pub busy: bool,
    /// o que ele está fazendo e há quantos segundos
    pub doing: Option<(String, u64)>,
    /// as listas de passos abertas
    pub open: Vec<usize>,
    pub copied: Option<usize>,
    pub tip: Option<String>,
    /// imagens já lidas
    pub pictures: usize,
}

pub struct History {
    app: WeakEntity<MelvenApp>,
    key: Key,
    scroll: ScrollHandle,
    wheel: Wheel,
    /// leva até a mensagem nova deslizando, como no chat aberto
    glide: Glide,
    /// está acompanhando o fim; quem sobe para ler deixa de acompanhar
    stick: bool,
    /// trocou de conversa: até quando ir direto ao fim, sem deslizar
    snap: Option<Instant>,
    /// algo mudou: até quando esperar o texto novo ser medido
    settle: Option<Instant>,
    /// abrindo ou fechando os passos: a linha clicada fica onde está
    still: bool,
}

impl History {
    pub fn new(app: WeakEntity<MelvenApp>) -> Self {
        Self { app, key: Key::default(), scroll: Default::default(), wheel: Default::default(), glide: Default::default(), stick: true, snap: None, settle: None, still: false }
    }

    pub fn is_empty(&self) -> bool {
        self.key.size.0 == 0
    }

    pub fn show(&mut self, key: Key, cx: &mut Context<Self>) {
        if self.key == key {
            return;
        }
        self.settle = Some(Instant::now() + MEASURE);
        if self.key.chat != key.chat {
            self.snap = self.settle;
        }
        self.still |= self.key.open != key.open;
        self.key = key;
        cx.notify();
    }

    /// Um quadro da rolagem.
    fn follow(&mut self, fx: &crate::ds::Fx, back: bool) {
        let now = Instant::now();
        let real = -f32::from(self.scroll.offset().y);
        let left = f32::from(self.scroll.max_offset().y).abs() - real;
        // de volta à janela: quem estava no fim já aparece no fim
        if self.snap.is_some_and(|t| now < t) || (back && self.stick && !self.still) {
            self.stick = true;
            self.scroll.scroll_to_bottom();
            self.glide.jump(real);
            fx.keep_going();
            return;
        }
        self.stick = keeps_following(self.stick, self.still, left, real - self.glide.at.get());
        if !self.stick {
            self.glide.jump(real);
            return;
        }
        self.glide.to.set(f32::INFINITY);
        self.glide.follow(&self.scroll, fx);
        if self.settle.is_some_and(|t| now < t) {
            fx.keep_going();
        }
    }
}

/// Continua acompanhando o fim? `left` é o que falta para ele, e `moved` o quanto a pessoa rolou.
fn keeps_following(was: bool, still: bool, left: f32, moved: f32) -> bool {
    left < 4. || (was && !still && moved > -1.)
}

impl Render for History {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let d = ds(cx);
        let id = self.key.chat.clone();
        let app = self.app.clone();
        let (items, moving) = app
            .update(cx, |app, cx| {
                let before = app.fx.take_busy();
                self.follow(&app.fx, app.snapping());
                let items = app.store.get(&id).map(|chat| app.render_items(chat, true, cx)).unwrap_or_default();
                let moving = app.fx.take_busy();
                if before || moving {
                    app.fx.keep_going();
                }
                (items, moving)
            })
            .unwrap_or_default();
        // uma transição daqui de dentro: só esta view se redesenha até ela acabar
        if moving {
            window.request_animation_frame();
        }
        self.still &= moving;
        let thread = div()
            .id(SharedString::from(format!("history-{id}")))
            .v_flex()
            .flex_none()
            .min_h_full()
            .justify_end()
            .gap(px(28.))
            .px(px(24.))
            .pt(px(104.))
            .pb(px(RAMP))
            .children(items);
        div()
            .relative()
            .size_full()
            .child(self.wheel.layer())
            .child(div().id("history").v_flex().size_full().overflow_y_scroll().track_scroll(&self.scroll).child(thread))
            // o alto some na cor do fundo; embaixo, quem esconde é a cena (`Canvas::veil`)
            .map(|s| {
                s.child(div().absolute().top_0().left_0().right_0().h(px(104.)).bg(linear_gradient(
                    180.,
                    linear_color_stop(d.surface, 0.45),
                    linear_color_stop(d.surface.opacity(0.), 1.),
                )))
                // esse degradê cobre a queda da sombra da barra da janela só na largura da coluna, com
                // um corte seco nos lados: a mesma sombra volta por cima, passando das bordas do recorte
                .when(!crate::native_titlebar(), |s| {
                    s.child(div().absolute().inset_0().overflow_hidden().child(
                        div().absolute().top(px(-32.)).left(px(-40.)).right(px(-40.)).h(px(32.)).shadow(d.shadow_drop()),
                    ))
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::keeps_following;

    #[test]
    fn reading_back_is_not_interrupted() {
        // chegou texto: o fim se afastou sem ninguém rolar
        assert!(keeps_following(true, false, 300., 0.));
        // rolou para cima, e continua lá quando chega mais
        assert!(!keeps_following(true, false, 120., -48.));
        assert!(!keeps_following(false, false, 300., 0.));
        // voltou ao fim
        assert!(keeps_following(false, false, 1., 40.));
        // abrir os passos não tira a linha do lugar
        assert!(!keeps_following(true, true, 200., 0.));
    }
}
