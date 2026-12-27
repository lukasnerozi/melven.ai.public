//! Seletor (`Select` do protótipo): o valor escolhido num campo de 32px, e a lista embaixo dele.
use crate::ds::{ds, icon};
use crate::{MelvenApp, menu_item};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::{Duration, Instant};

/// O seletor aberto, e quando um clique fora fechou o último.
#[derive(Default)]
pub struct Selects {
    open: Option<&'static str>,
    shut: Option<(&'static str, Instant)>,
}

impl Selects {
    /// Fecha o que estiver aberto; diz se havia algum.
    pub fn close(&mut self) -> bool {
        self.open.take().is_some()
    }

    fn close_outside(&mut self) {
        self.shut = self.open.take().map(|id| (id, Instant::now()));
    }

    /// Clicaram no campo. O mesmo clique já fechou a lista, por ser fora dela: então não abre de novo.
    fn press(&mut self, id: &'static str) {
        let just_shut = self.shut.take().is_some_and(|(s, at)| s == id && at.elapsed() < Duration::from_millis(50));
        self.open = (self.open != Some(id) && !just_shut).then_some(id);
    }
}

impl MelvenApp {
    /// `names` são as opções e `at` a escolhida; `look` desenha o que vem antes do nome.
    pub fn select(
        &self,
        id: &'static str,
        names: &[&str],
        at: usize,
        look: impl Fn(usize) -> Option<AnyElement>,
        pick: impl Fn(&mut Self, usize, &mut Window, &mut Context<Self>) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let d = ds(cx);
        let open = self.selects.open == Some(id);
        let hover = d.shadow_hover();
        let field = div()
            .id(id)
            .h_flex()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .px(px(12.))
            .rounded(px(10.))
            .bg(d.surface)
            .shadow(d.shadow_surface())
            .text_size(px(14.))
            .text_color(d.text_primary)
            .children(look(at))
            .child(div().flex_1().min_w_0().truncate().child(names.get(at).copied().unwrap_or_default().to_string()))
            .child(icon("chevron", 16., d.icon_default))
            // com uma opção só, não há o que abrir
            .when(names.len() > 1, |s| {
                s.cursor_pointer().hover(move |s| s.shadow(hover.clone())).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.selects.press(id);
                        cx.notify();
                    }),
                )
            });
        let list = self.fx.show(&format!("select-{id}"), open, 130).map(|t| {
            let rows = names.iter().enumerate().map(|(i, name)| {
                let pick = pick.clone();
                menu_item(SharedString::from(format!("{id}-{i}")), &d)
                    .children(look(i))
                    .child(div().flex_1().min_w_0().truncate().child(name.to_string()))
                    .when(i == at, |s| s.child(icon("check", 16., d.icon_default)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if this.selects.close() {
                            pick(this, i, window, cx);
                        }
                        cx.notify();
                    }))
            });
            deferred(
                div()
                    .id(SharedString::from(format!("{id}-list")))
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(36. - 4. * (1. - t)))
                    .p(px(6.))
                    .rounded(px(14.))
                    .bg(d.surface_raised)
                    .shadow(d.shadow_menu())
                    .opacity(t)
                    .occlude()
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.selects.close_outside();
                        cx.notify();
                    }))
                    .max_h(px(crate::ds::LIST_TALL))
                    .overflow_y_scroll()
                    .children(rows.map(|r| r.flex_none())),
            )
            .with_priority(2)
        });
        div().relative().w(px(192.)).flex_none().child(field).children(list)
    }
}

#[cfg(test)]
mod tests {
    use super::Selects;

    #[test]
    fn the_field_opens_and_closes() {
        let mut s = Selects::default();
        s.press("a");
        assert_eq!(s.open, Some("a"));
        // o clique no próprio campo fecha a lista primeiro, por ser fora dela
        s.close_outside();
        s.press("a");
        assert_eq!(s.open, None);
        s.press("a");
        s.close_outside();
        s.press("b");
        assert_eq!(s.open, Some("b"));
        assert!(s.close() && !s.close());
    }
}
