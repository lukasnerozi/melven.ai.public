//! Avisos no canto da tela: sucesso, erro, atenção e informação.
//! Somem sozinhos e esperam se o mouse está em cima; o erro fica até ser fechado.
use crate::ds::{self, Variant, button, ds, icon, icon_button};
use crate::{MelvenApp, store};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const MOST: usize = 3;
const WIDTH: f32 = 340.;
const GAP: f32 = 8.;
const TICK: u64 = 200;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Success,
    Error,
    Warning,
    Info,
}

pub enum Act {
    /// devolve o chat apagado ao lugar dele na lista
    Undo(usize, Box<store::Chat>),
    /// devolve um cartão do Overview ao lugar dele
    Card(usize, Box<crate::overview::Card>),
    /// vai até este chat
    Open(String),
}

struct Toast {
    id: u64,
    kind: Kind,
    text: String,
    act: Option<Act>,
    /// quanto falta para sumir, em ms; `None` espera ser fechado
    left: Option<u64>,
    /// erro de uma tentativa: some quando a pessoa tenta de novo
    passing: bool,
    open: bool,
    /// já foi desenhado: a primeira vez começa fora da tela
    seen: Cell<bool>,
    gone: Cell<bool>,
    height: Rc<Cell<f32>>,
}

#[derive(Default)]
pub struct Toasts {
    list: Vec<Toast>,
    next: u64,
    hover: bool,
}

impl Toasts {
    /// Põe um aviso e devolve o número dele. Um igual ainda aberto só recomeça o tempo.
    fn push(&mut self, kind: Kind, text: String, act: Option<Act>, left: Option<u64>, passing: bool) -> Option<u64> {
        if !matches!(act, Some(Act::Undo(..) | Act::Card(..)))
            && let Some(same) = self.list.iter_mut().find(|t| t.open && t.kind == kind && t.text == text)
        {
            (same.left, same.act, same.passing) = (left, act, same.passing && passing);
            return None;
        }
        self.next += 1;
        self.list.push(Toast {
            id: self.next,
            kind,
            text,
            act,
            left,
            passing,
            open: true,
            seen: Cell::new(false),
            gone: Cell::new(false),
            height: Default::default(),
        });
        // sai o mais antigo, mas um erro ainda não lido é o último a sair
        if self.list.iter().filter(|t| t.open).count() > MOST {
            let old = self.list.iter().filter(|t| t.open && t.id != self.next);
            let old = old.min_by_key(|t| (t.kind == Kind::Error, t.id)).map(|t| t.id);
            old.into_iter().for_each(|id| self.close(id));
        }
        Some(self.next)
    }

    pub fn error(&mut self, text: impl Into<String>) {
        self.push(Kind::Error, text.into(), None, None, false);
    }

    /// Erro do que a pessoa acabou de tentar; `retry` o tira.
    pub fn slip(&mut self, text: impl Into<String>) {
        self.push(Kind::Error, text.into(), None, None, true);
    }

    pub fn retry(&mut self) {
        self.list.iter_mut().filter(|t| t.passing).for_each(|t| t.open = false);
    }

    /// O chat foi aberto: o aviso que levava a ele não serve mais.
    pub fn opened(&mut self, chat: &str) {
        self.list.iter_mut().filter(|t| matches!(&t.act, Some(Act::Open(id)) if id == chat)).for_each(|t| t.open = false);
    }

    fn close(&mut self, id: u64) {
        self.hover = false;
        self.list.iter_mut().filter(|t| t.id == id).for_each(|t| t.open = false);
    }

    /// Conta o tempo de um aviso; diz se ele ainda está aberto e se acabou de fechar.
    fn tick(&mut self, id: u64) -> (bool, bool) {
        let hover = self.hover;
        let Some(t) = self.list.iter_mut().find(|t| t.id == id && t.open) else { return (false, false) };
        let Some(left) = t.left.as_mut().filter(|_| !hover) else { return (true, false) };
        *left = left.saturating_sub(TICK);
        t.open = *left > 0;
        (t.open, !t.open)
    }
}

impl MelvenApp {
    pub fn toast(&mut self, kind: Kind, text: impl Into<String>, act: Option<Act>, cx: &mut Context<Self>) {
        // com um botão, dá mais tempo de chegar nele
        let left = if act.is_some() { 6000 } else { 4000 };
        if let Some(id) = self.toasts.push(kind, text.into(), act, Some(left), false) {
            cx.spawn(async move |this, cx| {
                loop {
                    smol::Timer::after(Duration::from_millis(TICK)).await;
                    let state = this.update(cx, |this, cx| {
                        let (open, closed) = this.toasts.tick(id);
                        if closed {
                            cx.notify();
                        }
                        open
                    });
                    if !matches!(state, Ok(true)) {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.notify();
    }

    fn toast_act(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let act = self.toasts.list.iter_mut().find(|t| t.id == id && t.open).and_then(|t| t.act.take());
        self.toasts.close(id);
        match act {
            Some(Act::Undo(at, chat)) => self.undo_delete(at, *chat, window, cx),
            Some(Act::Card(at, card)) => self.undo_card(at, *card, cx),
            Some(Act::Open(chat)) => self.open_recent(&chat, window, cx),
            None => {}
        }
        cx.notify();
    }

    /// O canto dos avisos: o mais novo embaixo. No chat ficam acima do campo de texto.
    pub fn render_toasts(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let fx = &self.fx;
        self.toasts.list.retain(|t| {
            if t.gone.get() {
                fx.forget(&format!("toast-{}.", t.id));
                // ninguém desfez: as imagens do chat vão junto com ele
                if let Some(Act::Undo(_, chat)) = &t.act {
                    let _ = std::fs::remove_dir_all(crate::attach::dir(&chat.id));
                }
            }
            !t.gone.get()
        });
        if self.toasts.list.is_empty() {
            return None;
        }
        let d = ds(cx);
        let mut stack = div()
            .absolute()
            .right(px(16.))
            .bottom(px(if self.current.is_some() { 116. } else { 16. }))
            .w(px(WIDTH))
            .max_w(relative(0.9))
            .v_flex();
        for t in &self.toasts.list {
            let key = format!("toast-{}.", t.id);
            if !t.seen.replace(true) {
                self.fx.show(&key, false, 220);
            }
            let Some(p) = self.fx.show(&key, t.open, 220) else {
                t.gone.set(true);
                // mais um quadro, para sair da lista
                self.fx.keep_going();
                continue;
            };
            let _shade = ds::faded(p);
            let id = t.id;
            let (glyph, color) = match t.kind {
                Kind::Success => ("success", d.success),
                Kind::Error => ("error", d.danger_text),
                Kind::Warning => ("alert", d.warning),
                Kind::Info => ("info", d.icon_default),
            };
            let height = t.height.clone();
            let label = t.act.as_ref().map(|a| if matches!(a, Act::Undo(..) | Act::Card(..)) { "Undo" } else { "Open" });
            let card = div()
                .id(("toast", id as usize))
                .absolute()
                .top_0()
                .left(px(24. * (1. - p)))
                .w_full()
                .h_flex()
                .items_start()
                .gap(px(10.))
                .pl(px(14.))
                .pr(px(8.))
                .py(px(8.))
                .rounded(px(12.))
                .bg(d.surface_raised)
                .shadow(d.shadow_menu())
                .opacity(p)
                .occlude()
                .on_hover(cx.listener(|this, over: &bool, _, _| this.toasts.hover = *over))
                .child(canvas(move |b, _, _| height.set(f32::from(b.size.height)), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
                .child(div().flex_none().h(px(24.)).flex().items_center().child(icon(glyph, 18., color)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .py(px(2.))
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .line_clamp(5)
                        .text_color(d.text_primary)
                        .child(t.text.clone()),
                )
                .when_some(label, |s, label| {
                    s.child(
                        button(("toast-act", id as usize), label, None, Variant::Secondary, &d)
                            .h(px(24.))
                            .px(px(8.))
                            .rounded(px(8.))
                            .on_click(cx.listener(move |this, _, window, cx| this.toast_act(id, window, cx))),
                    )
                })
                .child(icon_button(("toast-close", id as usize), "close", true, &d).on_click(cx.listener(move |this, _, _, cx| {
                    this.toasts.close(id);
                    cx.notify();
                })));
            // o lugar dele abre e fecha junto, e os outros deslizam
            stack = stack.child(div().relative().flex_none().w_full().h(px((t.height.get() + GAP) * p)).child(card));
        }
        Some(stack.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{Act, Kind, TICK, Toasts};

    fn open(t: &Toasts) -> Vec<&str> {
        t.list.iter().filter(|t| t.open).map(|t| t.text.as_str()).collect()
    }

    #[test]
    fn keeps_three_and_unread_errors_last() {
        let mut t = Toasts::default();
        t.error("e");
        for text in ["a", "b", "c"] {
            t.push(Kind::Info, text.into(), None, Some(4000), false);
        }
        assert_eq!(open(&t), ["e", "b", "c"]);
        // repetido não duplica
        assert!(t.push(Kind::Info, "b".into(), None, Some(4000), false).is_none());
        assert_eq!(open(&t).len(), 3);
    }

    #[test]
    fn time_stops_under_the_mouse_and_errors_wait() {
        let mut t = Toasts::default();
        let id = t.push(Kind::Success, "ok".into(), None, Some(2 * TICK), false).unwrap();
        t.hover = true;
        (0..10).for_each(|_| assert_eq!(t.tick(id), (true, false)));
        t.hover = false;
        assert_eq!((t.tick(id), t.tick(id), t.tick(id)), ((true, false), (false, true), (false, false)));
        t.error("fica");
        t.slip("tentativa");
        t.retry();
        assert_eq!(open(&t), ["fica"]);
    }

    #[test]
    fn opening_the_chat_closes_its_notice() {
        let mut t = Toasts::default();
        for id in ["x", "y"] {
            t.push(Kind::Info, id.into(), Some(Act::Open(id.into())), Some(6000), false);
        }
        t.opened("x");
        assert_eq!(open(&t), ["y"]);
    }
}
