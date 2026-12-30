//! Rolagem suave onde o app não controla a posição (o editor de código, a lista do Changes):
//! o giro da rodinha é segurado na chegada e devolvido em passos pequenos, um por quadro.
use crate::ds::{Glide, WHEEL_LINE};
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;

thread_local! {
    /// O evento que está passando é um passo de uma destas áreas: nenhuma outra pode segurá-lo de novo.
    static OURS: Cell<bool> = const { Cell::new(false) };
}

#[derive(Default)]
struct State {
    glide: Glide,
    /// há um quadro pedido
    moving: Cell<bool>,
    area: Cell<Bounds<Pixels>>,
    modifiers: Cell<Modifiers>,
}

/// Uma área com rolagem suave. O `layer` vai como primeiro filho dela, que precisa ser `relative`.
#[derive(Clone, Default)]
pub struct Wheel(Rc<State>);

impl Wheel {
    pub fn layer(&self) -> impl IntoElement + use<> {
        let me = self.clone();
        canvas(|bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal), move |bounds, spot, window, _| {
            me.0.area.set(bounds);
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                // o touchpad já vem contínuo: só os cliques da rodinha são segurados
                let ScrollDelta::Lines(lines) = event.delta else { return };
                if phase != DispatchPhase::Capture || OURS.get() || lines.y == 0. || lines.x != 0. || event.modifiers.shift {
                    return;
                }
                // com um diálogo ou um menu por cima, a rodinha é dele
                if !me.0.area.get().contains(&event.position) || !spot.should_handle_scroll(window) {
                    return;
                }
                cx.stop_propagation();
                me.push(lines.y * WHEEL_LINE);
                me.0.modifiers.set(event.modifiers);
                if !me.0.moving.replace(true) {
                    me.clone().frame(window);
                }
            });
        })
        .absolute()
        .inset_0()
    }

    /// Soma um giro ao que falta andar; para o outro lado, o que faltava é esquecido.
    fn push(&self, by: f32) {
        let g = &self.0.glide;
        let left = g.to.get() - g.at.get();
        if left * by < 0. {
            g.jump(g.at.get());
        }
        g.to.set(g.to.get() + by);
    }

    fn frame(self, window: &Window) {
        window.on_next_frame(move |window, cx| {
            let g = &self.0.glide;
            let from = g.at.get();
            let position = window.mouse_position();
            // o mouse saiu: o resto não pode rolar a área vizinha
            let inside = self.0.area.get().contains(&position);
            let more = inside && g.step(g.to.get());
            let by = g.at.get() - from;
            if by != 0. {
                OURS.set(true);
                let event = ScrollEvent {
                    position,
                    delta: ScrollDelta::Lines(point(0., by / WHEEL_LINE)),
                    modifiers: self.0.modifiers.get(),
                    ..Default::default()
                };
                window.dispatch_event(PlatformInput::Scroll(event), cx);
                OURS.set(false);
            }
            if more {
                self.frame(window);
            } else {
                // recomeça do zero, para a conta não crescer sem fim
                g.jump(0.);
                self.0.moving.set(false);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::Wheel;

    #[test]
    fn a_turn_is_split_and_adds_up() {
        let w = Wheel::default();
        w.push(-48.);
        w.push(-48.);
        let g = &w.0.glide;
        let (mut sum, mut steps, mut big) = (0., 0, 0f32);
        loop {
            let from = g.at.get();
            let more = g.step(g.to.get());
            sum += g.at.get() - from;
            big = big.max((g.at.get() - from).abs());
            steps += 1;
            if !more {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        assert!((sum + 96.).abs() < 0.01 && steps > 10 && big < 40., "{sum} {steps} {big}");
    }

    #[test]
    fn turning_back_forgets_what_was_left() {
        let w = Wheel::default();
        w.push(-48.);
        w.push(16.);
        assert_eq!(w.0.glide.to.get(), 16.);
    }
}
