//! A conversa aberta, numa view guardada: só se redesenha quando o app muda de verdade. Sem isto, cada
//! imagem da página viva (60 por segundo) e cada tecla redesenhavam a conversa inteira.
use crate::MelvenApp;
use gpui_kit::base::TextSelection;
use gpui_kit::prelude::*;
use gpui_kit::*;

pub struct Thread {
    app: WeakEntity<MelvenApp>,
    _app: Subscription,
}

impl Thread {
    pub fn new(app: &Entity<MelvenApp>, cx: &mut Context<Self>) -> Self {
        // o aviso do app chega aqui; o de uma view dentro dele (a página, o campo), não
        Self { app: app.downgrade(), _app: cx.observe(app, |_, _, cx| cx.notify()) }
    }
}

impl Render for Thread {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // para copiar, o texto selecionado precisa continuar desenhado
        let selection = TextSelection::has_selection(window, cx);
        let (thread, moving) = self
            .app
            .update(cx, |app, cx| {
                let before = app.fx.take_busy();
                let thread = app.render_thread(selection, cx);
                let moving = app.fx.take_busy();
                if before || moving {
                    app.fx.keep_going();
                }
                (Some(thread), moving)
            })
            .unwrap_or_default();
        if moving {
            window.request_animation_frame();
        }
        div().size_full().flex().flex_col().children(thread)
    }
}
