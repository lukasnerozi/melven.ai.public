//! Tirar um bichinho da sala: o x do cartão, o menu do botão direito, a pergunta quando ele está
//! ocupado e o "Undo" que fica no lugar dele.
use super::{Body, CARD, Pet};
use crate::ds::{self, Variant, button, ds, icon};
use crate::{Popup, MelvenApp, term};
use gpui_kit::component::StyledExt;
use gpui_kit::*;
use std::time::Duration;

/// Quanto tempo dá para desfazer.
const UNDO: Duration = Duration::from_secs(5);

/// Quem acabou de sair.
pub struct Gone {
    pet: Pet,
    pub at: usize,
    /// era o escolhido
    chosen: bool,
    turn: u64,
}

/// Quem fica escolhido quando `out` sai (`n` é quantos sobram).
fn next(chosen: usize, out: usize, n: usize) -> usize {
    if chosen > out { chosen - 1 } else { chosen.min(n.saturating_sub(1)) }
}

impl MelvenApp {
    pub(super) fn pet_menu(&mut self, i: usize, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.tip_over = None;
        self.room.editing = i;
        self.room.menu = at;
        self.popup = Popup::PetMenu;
        cx.notify();
    }

    /// Tira logo, ou pergunta antes se ele está trabalhando ou em ligação.
    pub(super) fn ask_remove_pet(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.tip_over = None;
        let Some(pet) = self.room.pets.get(i) else { return };
        let call = self.voices.contains(&pet.chat);
        let work = self.running.contains_key(&pet.chat);
        if !call && !work {
            return self.remove_pet(i, window, cx);
        }
        let text = match (call, work) {
            (true, true) => "It is on a call and working. The call will end; the work goes on in its chat.",
            (true, false) => "It is on a call. The call will end; the chat stays in the list.",
            _ => "It is still working. The work goes on in its chat, which stays in the list.",
        };
        self.room.ask = (format!("Take {} out of the room?", pet.title()), text);
        self.room.editing = i;
        self.popup = Popup::PetRemove;
        cx.notify();
    }

    /// Tira da sala; o chat dele continua na lista.
    fn remove_pet(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.room.pets.len() {
            return;
        }
        // os lugares mudam: ninguém fica com o microfone aberto pelo número antigo
        self.talk_stop(true, cx);
        self.talk_stop(false, cx);
        let chosen = self.in_room().unwrap_or(0);
        let pet = self.room.pets.remove(i);
        self.room.bodies.remove(i);
        self.room.worn.remove(i);
        // sem bichinho na tela, a ligação não pode seguir aberta
        if self.voices.contains(&pet.chat)
            && let Some(t) = self.terms.get(&pet.chat)
        {
            t.send(term::Cmd::HangUp);
        }
        self.popup = Popup::None;
        self.room.turn += 1;
        let turn = self.room.turn;
        self.room.gone = Some(Gone { pet, at: i, chosen: chosen == i, turn });
        cx.spawn(async move |this, cx| {
            smol::Timer::after(UNDO).await;
            let _ = this.update(cx, |me, cx| {
                if me.room.gone.as_ref().is_some_and(|g| g.turn == turn) {
                    me.room.gone = None;
                    cx.notify();
                }
            });
        })
        .detach();
        self.room.save();
        if self.room.pets.is_empty() {
            self.switch_chat(None, window, cx);
        } else {
            self.pick_pet(next(chosen, i, self.room.pets.len()), window, cx);
        }
        cx.notify();
    }

    fn undo_remove_pet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gone) = self.room.gone.take() else { return };
        let pet = gone.pet;
        // a conversa foi para uma sala, ou foi apagada, nesse meio tempo
        if self.room.owns(&pet.chat) || self.store.get(&pet.chat).is_none() || self.room.pets.len() >= super::MOST {
            return cx.notify();
        }
        self.talk_stop(true, cx);
        self.talk_stop(false, cx);
        let at = gone.at.min(self.room.pets.len());
        self.room.pets.insert(at, pet);
        self.room.bodies.insert(at, Body::new(at));
        self.room.worn.insert(at, None);
        self.room.save();
        if gone.chosen {
            self.select_pet(at, window, cx);
        }
        cx.notify();
    }

    /// O x do cartão, que só aparece com o mouse em cima.
    pub(super) fn pet_close(&self, i: usize, group: SharedString, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let d = ds(cx);
        Some(
            div().absolute().right(px(6.)).top_0().bottom_0().flex().items_center().opacity(0.).group_hover(group, |s| s.opacity(1.)).child(
                ds::icon_button_tone(("pet-close", i), "close", true, true, &d).bg(d.surface_raised).on_click(cx.listener(
                    move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.ask_remove_pet(i, window, cx)
                    },
                )),
            ),
        )
    }

    /// No lugar do cartão de quem saiu.
    pub(super) fn render_gone(&self, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        div()
            .h_flex()
            .flex_none()
            .w(px(186.))
            .h(px(44.))
            .items_center()
            .justify_between()
            .pl(px(10.))
            .pr(px(4.))
            .rounded(px(CARD))
            .bg(d.hover.opacity(0.4))
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(d.text_secondary)
            .child("Taken out")
            .child(
                div()
                    .id("pet-undo")
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .text_color(d.text_primary)
                    .hover(move |s| s.bg(d.hover))
                    .child("Undo")
                    .on_click(cx.listener(|this, _, window, cx| this.undo_remove_pet(window, cx))),
            )
            .into_any_element()
    }

    /// Durante a saída do menu, o segundo clique não conta.
    pub(super) fn close_pet_menu(&mut self) -> bool {
        self.popup == Popup::PetMenu && std::mem::take(&mut self.popup) == Popup::PetMenu
    }

    pub fn render_pet_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.fx.show("pet-menu", self.popup == Popup::PetMenu, 130)?;
        let d = ds(cx);
        let _shade = ds::faded(t);
        let i = self.room.editing;
        let hears = self.pet_chat(i).map(|c| c.id.clone()).filter(|id| self.in_call(id)).map(|id| {
            let open = self.calls.get(&id).is_some_and(|c| c.mic);
            (id, open)
        });
        let list = div()
            .w(px(240.))
            .p(px(6.))
            .rounded(px(14.))
            .bg(d.surface)
            .shadow(d.shadow_menu())
            .occlude()
            .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                this.close_pet_menu();
                cx.notify();
            }))
            .child(crate::menu_item("pet-menu-open", &d).child(icon("chat", 16., d.icon_default)).child("Open chat").on_click(
                cx.listener(move |this, _, window, cx| {
                    if this.close_pet_menu() {
                        this.select_pet(i, window, cx);
                        this.leave_room(cx);
                    }
                }),
            ))
            .child(crate::menu_item("pet-menu-edit", &d).child(icon("sliders", 16., d.icon_default)).child("Customize").on_click(
                cx.listener(move |this, _, window, cx| {
                    if this.close_pet_menu() {
                        this.edit_pet(i, window, cx);
                    }
                }),
            ))
            .children(hears.map(|(chat, open)| {
                let (glyph, text) = if open { ("micoff", "Stop hearing me") } else { ("mic", "Hear me") };
                crate::menu_item("pet-menu-mic", &d).child(icon(glyph, 16., d.icon_default)).child(text).on_click(cx.listener(move |this, _, _, cx| {
                    if this.close_pet_menu() {
                        this.set_mic(&chat, !open, cx);
                    }
                }))
            }))
            .child(div().h(px(1.)).mx(px(8.)).my(px(6.)).bg(d.meter_track))
            .child(crate::menu_item("pet-menu-remove", &d).child(icon("close", 16., d.icon_default)).child("Take out of the room").on_click(
                cx.listener(move |this, _, window, cx| {
                    if this.close_pet_menu() {
                        this.ask_remove_pet(i, window, cx);
                    }
                }),
            ));
        let list = div().opacity(t).pt(px(4. * t)).child(list);
        Some(deferred(anchored().position(self.room.menu).snap_to_window_with_margin(px(8.)).child(list)).with_priority(1).into_any_element())
    }

    pub fn render_pet_ask(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.popup == Popup::PetRemove;
        let fade = self.fx.show("pet-ask", open, 130)?;
        let lift = self.fx.show("pet-ask-card", open, 200).unwrap_or(0.);
        let _shade = ds::faded(fade);
        let d = ds(cx);
        let (title, text) = self.room.ask.clone();
        let cancel = |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
            this.popup = Popup::None;
            cx.notify();
        };
        let body = div()
            .v_flex()
            .child(div().mt(px(-20.)).mb(px(24.)).text_size(px(14.)).line_height(px(20.)).text_color(d.text_on_muted).child(text))
            .child(
                div()
                    .h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(button("pet-ask-no", "Cancel", None, Variant::Secondary, &d).on_click(cx.listener(cancel)))
                    .child(button("pet-ask-yes", "Take out", None, Variant::Primary, &d).on_click(cx.listener(|this, _, window, cx| {
                        if this.popup == Popup::PetRemove {
                            this.remove_pet(this.room.editing, window, cx);
                        }
                    }))),
            );
        Some(crate::dialog(&title, body, cx.listener(cancel), (fade, lift), &d))
    }
}

#[cfg(test)]
mod tests {
    use super::next;

    #[test]
    fn who_is_chosen_stays_chosen() {
        // saiu alguém antes, depois, o próprio e o próprio no fim
        assert_eq!([next(2, 0, 3), next(1, 3, 3), next(1, 1, 3), next(3, 3, 3)], [1, 1, 1, 2]);
    }
}
