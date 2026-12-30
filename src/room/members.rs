//! Quem está em cada sala: criar uma, trazer conversas, e a pergunta quando a conversa já está em outra.
use super::{Den, MOST, Pet, newcomer, shown};
use crate::ds::{self, Variant, agent_logo, button, ds, icon};
use crate::store::{Chat, Project, fresh_id};
use crate::toast::Kind as Note;
use crate::{MelvenApp, Popup};
use gpui_kit::component::StyledExt;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// A sala que está sendo criada no diálogo.
pub struct Draft {
    project: String,
    /// as conversas marcadas, já com o bichinho que terão na sala
    pets: Vec<Pet>,
    name: Entity<InputState>,
    search: Entity<InputState>,
    list: ScrollHandle,
    _typing: [Subscription; 2],
}

/// Conversas que saem de outra sala, se a pessoa confirmar; sem `to`, vão para a sala do diálogo.
#[derive(Clone)]
pub struct Bring {
    chats: Vec<String>,
    to: Option<String>,
}

pub(super) use crate::ds::cut;

/// Põe as conversas na sala `to`, na ordem, tirando cada uma de onde estava. Para no limite.
fn seat(dens: &mut [Den], to: &str, chats: &[(String, String)]) {
    for (chat, agent) in chats {
        let Some(at) = dens.iter().position(|d| d.id == to) else { return };
        if dens[at].pets.len() >= MOST || dens[at].pets.iter().any(|p| p.chat == *chat) {
            continue;
        }
        // quem vem de outra sala traz o bichinho que já tinha
        let old = dens.iter_mut().find_map(|d| {
            let i = d.pets.iter().position(|p| p.chat == *chat)?;
            Some(d.pets.remove(i))
        });
        let pet = old.unwrap_or_else(|| newcomer(&dens[at].pets, agent, chat));
        dens[at].pets.push(pet);
    }
}

/// Abre a sala com quem já vem nela, tirando cada um de onde estava.
fn found(dens: &mut Vec<Den>, den: Den) {
    for d in dens.iter_mut() {
        d.pets.retain(|p| !den.pets.iter().any(|q| q.chat == p.chat));
    }
    dens.push(den);
}

fn small(text: impl Into<SharedString>, d: &ds::Ds) -> Div {
    div().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(text.into())
}

impl MelvenApp {
    /// O título de uma conversa e, se for de outro projeto que não o da sala, o nome dele.
    pub(super) fn chat_place(&self, c: &Chat, project: &str) -> String {
        match self.store.project(&c.cwd).filter(|p| p.path != project) {
            Some(p) => format!("{} · {}", c.name(), cut(&p.name, 24)),
            None => c.name(),
        }
    }

    /// As conversas que podem entrar numa sala deste projeto: as do workspace inteiro.
    fn room_choices(&self, project: &str) -> Vec<(&Project, Vec<&Chat>)> {
        let Some(home) = self.store.project(project) else { return vec![] };
        let mut all = self.store.projects_in(&home.workspace);
        // o projeto da sala vem primeiro
        all.sort_by_key(|p| p.path != project);
        let started = |c: &&Chat| !c.empty() || (c.picked && self.current.as_ref() == Some(&c.id));
        all.into_iter().map(|p| (p, self.store.in_project(&p.path).into_iter().filter(started).collect::<Vec<_>>())).filter(|(_, c)| !c.is_empty()).collect()
    }

    fn with_agents(&self, chats: &[String]) -> Vec<(String, String)> {
        chats.iter().filter_map(|id| Some((id.clone(), self.store.head(id)?.agent.clone()))).collect()
    }

    /// Leva uma conversa para uma sala; se ela já está em outra, pergunta antes.
    pub fn ask_join(&mut self, chat: &str, den: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = Popup::None;
        let Some((name, full)) = self.room.get(den).map(|(d, pets)| (d.name.clone(), pets.len() >= MOST)) else { return };
        match self.room.owner(chat).map(|d| d.id.clone()) {
            Some(from) if from == den => return self.open_in_room(chat, den, window, cx),
            _ if full => {
                self.toast(Note::Warning, format!("“{name}” is full: a room has up to {MOST} chats"), None, cx);
                return cx.notify();
            }
            Some(_) => {
                self.room.bring = Some(Bring { chats: vec![chat.into()], to: Some(den.into()) });
                self.popup = Popup::RoomBring;
                return cx.notify();
            }
            None => {}
        }
        self.join(vec![chat.into()], den, window, cx);
    }

    pub fn join(&mut self, chats: Vec<String>, den: &str, window: &mut Window, cx: &mut Context<Self>) {
        // os lugares mudam: ninguém fica com o microfone aberto pelo número antigo
        self.talk_stop(true, cx);
        self.talk_stop(false, cx);
        let who = self.with_agents(&chats);
        self.room.change(|dens| seat(dens, den, &who));
        // quem veio de uma sala em ligação leva a dele
        if let Some(on) = chats.iter().find(|c| self.voices.contains(*c)) {
            self.keep_one_call(on, cx);
        }
        match chats.first() {
            Some(chat) => self.open_in_room(chat, den, window, cx),
            None => self.enter_room(den, window, cx),
        }
    }

    pub fn open_in_room(&mut self, chat: &str, den: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.enter_room(den, window, cx);
        if let Some(i) = self.room.pets.iter().position(|p| p.chat == chat) {
            self.pick_pet(i, window, cx);
        }
    }

    /// O chat apagado sai da sala dele; o "Undo" o devolve ao lugar.
    pub fn unseat(&mut self, chat: &str) {
        self.room.lost = None;
        let Some(den) = self.room.owner(chat).map(|d| d.id.clone()) else { return };
        let mut lost = None;
        self.room.change(|dens| {
            if let Some(d) = dens.iter_mut().find(|d| d.id == den)
                && let Some(i) = d.pets.iter().position(|p| p.chat == chat)
            {
                lost = Some((den.clone(), i, d.pets.remove(i)));
            }
        });
        self.room.lost = lost;
    }

    pub fn reseat(&mut self, chat: &str) {
        let Some((den, at, pet)) = self.room.lost.take_if(|(_, _, p)| p.chat == chat) else { return };
        self.room.change(|dens| {
            if let Some(d) = dens.iter_mut().find(|d| d.id == den && d.pets.len() < MOST) {
                d.pets.insert(at.min(d.pets.len()), pet);
            }
        });
    }

    /// A sala sai; as conversas continuam no projeto.
    pub fn delete_room(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((den, pets)) = self.room.get(id) else { return };
        let calls: Vec<String> = pets.iter().filter(|p| self.voices.contains(&p.chat)).map(|p| p.chat.clone()).collect();
        let (name, project, open) = (den.name.clone(), den.project.clone(), self.room.open().is_some_and(|d| d.id == id));
        self.talk_stop(true, cx);
        self.talk_stop(false, cx);
        // sem a sala, os agentes dela seriam ligações separadas: fica só uma
        self.room.change(|dens| dens.retain(|d| d.id != id));
        if let Some(keep) = calls.iter().find(|c| self.current.as_ref() == Some(c)).or(calls.first()) {
            self.keep_one_call(keep, cx);
        }
        // uma sala vazia não tinha conversa para continuar na tela
        if open && self.current.is_none() {
            self.open_project(&project, window, cx);
        }
        self.toast(Note::Info, format!("“{name}” deleted. The chats stay in their projects"), None, cx);
        cx.notify();
    }

    pub fn rename_room(&mut self, id: &str, name: &str) {
        self.room.change(|dens| {
            if let Some(d) = dens.iter_mut().find(|d| d.id == id) {
                d.name = name.into();
            }
        });
    }

    /// Diálogo de sala nova; `with` já vem marcada.
    pub fn new_room(&mut self, project: &str, with: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Room"));
        let typing = cx.subscribe_in(&name, window, |this, _, e: &InputEvent, window, cx| {
            if this.popup == Popup::RoomNew && matches!(e, InputEvent::PressEnter { .. }) {
                this.create_room(false, window, cx);
            }
        });
        name.update(cx, |s, cx| s.focus(window, cx));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search chats"));
        let looking = cx.subscribe(&search, |this, _, e: &InputEvent, cx| {
            if let (InputEvent::Change, Some(draft)) = (e, &this.room.draft) {
                draft.list.set_offset(Point::default());
                cx.notify();
            }
        });
        self.room.draft =
            Some(Draft { project: project.into(), pets: vec![], name, search, list: ScrollHandle::new(), _typing: [typing, looking] });
        self.popup = Popup::RoomNew;
        self.fx.forget("seat-");
        if let Some(chat) = with {
            self.toggle_pick(&chat, cx);
        }
        cx.notify();
    }

    /// O bichinho que a conversa já tem na sala dela.
    fn pet_of(&self, chat: &str) -> Option<Pet> {
        let den = self.room.owner(chat)?.id.clone();
        self.room.get(&den)?.1.iter().find(|p| p.chat == chat).cloned()
    }

    /// Marca ou desmarca uma conversa da sala nova.
    fn toggle_pick(&mut self, chat: &str, cx: &mut Context<Self>) {
        let old = self.pet_of(chat);
        let Some(agent) = self.store.head(chat).map(|c| c.agent.clone()) else { return };
        let Some(draft) = &mut self.room.draft else { return };
        self.tip_over = None;
        if let Some(i) = draft.pets.iter().position(|p| p.chat == chat) {
            draft.pets.remove(i);
        } else if draft.pets.len() < MOST {
            // o mesmo que ele terá na sala
            let pet = old.unwrap_or_else(|| newcomer(&draft.pets, &agent, chat));
            draft.pets.push(pet);
            // entra crescendo
            let key = format!("seat-{chat}");
            self.fx.forget(&key);
            self.fx.show(&key, false, 200);
        }
        cx.notify();
    }

    fn create_room(&mut self, sure: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.room.draft else { return };
        let (project, pets) = (draft.project.clone(), draft.pets.clone());
        let picks: Vec<String> = pets.iter().map(|p| p.chat.clone()).collect();
        let name: String = draft.name.read(cx).value().trim().chars().take(60).collect();
        let taken: Vec<String> = picks.iter().filter(|c| self.room.owns(c)).cloned().collect();
        if !taken.is_empty() && !sure {
            self.room.bring = Some(Bring { chats: taken, to: None });
            self.popup = Popup::RoomBring;
            return cx.notify();
        }
        self.popup = Popup::None;
        let id = fresh_id("r");
        let den = Den { id: id.clone(), name: if name.is_empty() { "Room".into() } else { name }, project: project.clone(), pets };
        // os lugares mudam: ninguém fica com o microfone aberto pelo número antigo
        self.talk_stop(true, cx);
        self.talk_stop(false, cx);
        self.room.change(|dens| found(dens, den));
        self.side.show(&project);
        self.join(picks, &id, window, cx);
    }

    /// Uma sala nova com estas conversas, sem passar pelo diálogo.
    pub fn found_room(&mut self, chats: [String; 2], open: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.store.head(open).map(|c| c.cwd.clone()) else { return };
        let mut pets = vec![];
        for (chat, agent) in self.with_agents(&chats) {
            pets.push(newcomer(&pets, &agent, &chat));
        }
        let id = fresh_id("r");
        self.talk_stop(true, cx);
        self.talk_stop(false, cx);
        self.room.change(|dens| found(dens, Den { id: id.clone(), name: "Room".into(), project: project.clone(), pets }));
        self.side.show(&project);
        self.open_in_room(open, &id, window, cx);
    }

    pub(super) fn open_room_add(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.tip_over = None;
        self.room.menu = at + point(px(0.), px(14.)); // abaixo do botão
        self.popup = Popup::RoomAdd;
        cx.notify();
    }

    /// Uma linha com a conversa, e a sala em que ela já está.
    fn choice(&self, c: &Chat, el: Stateful<Div>, d: &ds::Ds) -> Stateful<Div> {
        el.flex_none()
            .child(agent_logo(&c.agent, true, d))
            .child(div().flex_1().min_w_0().truncate().child(c.name()))
            .children(self.room.owner(&c.id).map(|r| small(format!("In {}", cut(&r.name, 18)), d).flex_none()))
    }

    /// "Add chat": as conversas do workspace que ainda não estão nesta sala.
    pub fn render_room_add(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.fx.show("room-add", self.popup == Popup::RoomAdd, 130)?;
        let den = self.room.open()?;
        let d = ds(cx);
        let _shade = ds::faded(t);
        let mut rows = div().id("room-add-list").v_flex().max_h(px(320.)).overflow_y_scroll();
        let mut n = 0usize;
        for (p, chats) in self.room_choices(&den.project) {
            let free: Vec<_> = chats.into_iter().filter(|c| self.room.owner(&c.id).is_none_or(|r| r.id != den.id)).collect();
            if free.is_empty() {
                continue;
            }
            rows = rows.child(small(p.name.clone(), &d).flex_none().truncate().px(px(8.)).pt(px(8.)).pb(px(4.)));
            for c in free {
                let (chat, to) = (c.id.clone(), den.id.clone());
                n += 1;
                rows = rows.child(self.choice(c, crate::menu_item(("room-add", n), &d), &d).on_click(cx.listener(move |this, _, window, cx| {
                    if this.popup == Popup::RoomAdd {
                        this.ask_join(&chat, &to, window, cx);
                    }
                })));
            }
        }
        let (project, to) = (den.project.clone(), den.id.clone());
        let list = div()
            .w(px(300.))
            .p(px(6.))
            .rounded(px(14.))
            .bg(d.surface_raised)
            .shadow(d.shadow_menu())
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this.popup == Popup::RoomAdd {
                    this.popup = Popup::None;
                    cx.notify();
                }
            }))
            .child(small(format!("Add to {}", cut(&den.name, 30)), &d).px(px(8.)).pt(px(4.)))
            .child(rows)
            .child(div().h(px(1.)).mx(px(8.)).my(px(6.)).bg(d.meter_track))
            .child(crate::menu_item("room-add-new", &d).child(icon("plus", 16., d.icon_default)).child("New chat").on_click(cx.listener(
                move |this, _, window, cx| {
                    if this.popup == Popup::RoomAdd {
                        this.new_chat(&project, window, cx);
                        this.room.joining = this.current.clone().map(|c| (c, to.clone()));
                    }
                },
            )));
        let list = div().opacity(t).pt(px(4. * t)).child(list);
        Some(deferred(anchored().position(self.room.menu).snap_to_window_with_margin(px(8.)).child(list)).with_priority(1).into_any_element())
    }

    /// Um lugar do palco: o bichinho, com o x para tirá-lo, ou o contorno de quem falta.
    fn seat(&mut self, pet: Option<Pet>, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        let place = div().relative().flex().flex_none().items_end().justify_center().w(px(90.)).h(px(100.));
        let Some(pet) = pet else {
            let hole = div().size(px(52.)).mb(px(8.)).rounded(px(20.)).border_1().border_dashed().border_color(d.neutral_300);
            return place.child(hole).into_any_element();
        };
        let key = format!("seat-{}", pet.chat);
        let t = self.fx.show(&key, true, 200).unwrap_or(1.);
        let image = self.portrait(&pet, 96., window, cx);
        let title = self.store.head(&pet.chat).map_or(String::new(), |c| cut(&c.name(), 40));
        let group = SharedString::from(key.clone());
        let chat = pet.chat;
        let off = div().absolute().right_0().top_0().opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)).child(
            ds::icon_button_tone(SharedString::from(format!("{key}-off")), "close", true, true, &d)
                .bg(d.surface_raised)
                .shadow(d.shadow_surface())
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_pick(&chat, cx))),
        );
        let place = place
            .id(group.clone())
            .group(group)
            .child(shown(image, 96.).opacity(t).mb(px(-10. * (1. - t))))
            .child(off);
        self.tip(place, &key, title, ds::Side::Bottom, cx).into_any_element()
    }

    pub fn render_room_new(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.popup == Popup::RoomNew;
        let fade = self.fx.show("room-new", open, 130)?;
        let lift = self.fx.show("room-new-card", open, 200).unwrap_or(0.);
        let draft = self.room.draft.as_ref()?;
        let (pets, name, search, scroll, project) =
            (draft.pets.clone(), draft.name.clone(), draft.search.clone(), draft.list.clone(), draft.project.clone());
        let _shade = ds::faded(fade);
        let d = ds(cx);
        let mut seats: Vec<AnyElement> = vec![];
        for i in 0..MOST {
            seats.push(self.seat(pets.get(i).cloned(), window, cx));
        }
        let low = seats.split_off(2);
        let row = |seats: Vec<AnyElement>| div().relative().h_flex().children(seats);
        let stage = ds::dotted(&d)
            .rounded_l(px(16.))
            .v_flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(24.))
            .w(px(300.))
            .child(div().absolute().right_0().top_0().bottom_0().w(px(1.)).bg(d.divider))
            .child(row(seats))
            .child(row(low));

        let mut list = div()
            .id("room-new-list")
            .track_scroll(&scroll)
            .v_flex()
            .flex_1()
            .min_h_0()
            .p(px(6.))
            .rounded(px(12.))
            .bg(d.surface)
            .shadow(d.shadow_surface())
            .overflow_y_scroll();
        let words = search.read(cx).value().trim().to_lowercase();
        let choices = self.room_choices(&project);
        let none = choices.is_empty();
        let mut n = 0usize;
        for (p, chats) in choices {
            // pelo nome do projeto vêm todas as conversas dele
            let whole = p.name.to_lowercase().contains(&words);
            let chats: Vec<_> = chats.into_iter().filter(|c| whole || c.name().to_lowercase().contains(&words)).collect();
            if chats.is_empty() {
                continue;
            }
            list = list.child(small(p.name.clone(), &d).flex_none().truncate().px(px(8.)).pt(px(8.)).pb(px(4.)));
            for c in chats {
                let on = pets.iter().any(|p| p.chat == c.id);
                let off = !on && pets.len() >= MOST;
                let chat = c.id.clone();
                n += 1;
                let tick = div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(16.))
                    .rounded(px(5.))
                    .map(|s| if on { s.bg(d.action).child(icon("check", 12., d.on_action)) } else { s.border_1().border_color(d.neutral_300) });
                let row = crate::menu_item(("room-new", n), &d).when(off, |s| s.opacity(0.4));
                list = list.child(self.choice(c, row, &d).child(tick).on_click(cx.listener(move |this, _, _, cx| this.toggle_pick(&chat, cx))));
            }
        }
        if n == 0 {
            let text = if none { "No chats here yet. You can create the room and add them later." } else { "No chats found" };
            list = list.child(small(text, &d).p(px(8.)));
        }
        let cancel = |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
            this.popup = Popup::None;
            cx.notify();
        };
        let title = div()
            .h_flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .child(div().flex_1().min_w_0().font_weight(FontWeight::MEDIUM).child(Self::bare_input(&name, 20., 28., d.text_primary)))
            .child(div().mr(px(-8.)).child(ds::icon_button("dialog-close", "close", false, &d).on_click(cx.listener(cancel))));
        let side = div()
            .v_flex()
            .flex_1()
            .min_w_0()
            .px(px(24.))
            .py(px(20.))
            .child(title)
            .child(
                div().flex_none().mb(px(16.)).text_size(px(13.)).line_height(px(20.)).text_color(d.text_secondary).child(format!("{} of {MOST} chats", pets.len())),
            )
            .child(
                // a lupa vai por cima, à esquerda do texto
                ds::field_box("room-search", &search, window, cx)
                    .relative()
                    .flex_none()
                    .mb(px(8.))
                    .pl(px(34.))
                    .child(div().absolute().left(px(12.)).top_0().bottom_0().flex().items_center().child(icon("search", 14., d.icon_default))),
            )
            .child(list)
            .child(
                div()
                    .h_flex()
                    .flex_none()
                    .justify_end()
                    .gap(px(8.))
                    .mt(px(16.))
                    .child(button("room-new-no", "Cancel", None, Variant::Secondary, &d).on_click(cx.listener(cancel)))
                    .child(button("room-new-yes", "Create room", None, Variant::Primary, &d).on_click(cx.listener(|this, _, window, cx| {
                        if this.popup == Popup::RoomNew {
                            this.create_room(false, window, cx);
                        }
                    }))),
            );
        // em janelas baixas a lista encolhe
        let high = (f32::from(window.viewport_size().height) - 64.).clamp(320., 460.);
        let content = div().flex().flex_none().h(px(high)).child(stage).child(side);
        Some(crate::dialog_bare(760., content, cx.listener(cancel), (fade, lift), &d))
    }

    /// Uma conversa fica em uma sala por vez: antes de tirá-la da outra, pergunta.
    pub fn render_room_bring(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.popup == Popup::RoomBring;
        let fade = self.fx.show("room-bring", open, 130)?;
        let lift = self.fx.show("room-bring-card", open, 200).unwrap_or(0.);
        let bring = self.room.bring.clone()?;
        let _shade = ds::faded(fade);
        let d = ds(cx);
        let name = |id: &String| self.store.head(id).map_or(String::new(), |c| cut(&c.name(), 40));
        let (title, text, yes) = match &bring.chats[..] {
            [one] => {
                let room = self.room.owner(one);
                let place = room.map_or(String::new(), |r| {
                    let project = self.store.project(&r.project).map_or(String::new(), |p| cut(&p.name, 40));
                    format!("the room “{}”, in {project}", r.name)
                });
                let text = format!("“{}” is already in {place}. If you bring it here, it leaves that room. The conversation itself does not change.", name(one));
                ("Bring this chat here?", text, "Bring it here")
            }
            many => {
                let names: Vec<_> = many.iter().map(|c| format!("“{}”", name(c))).collect();
                let text = format!("{} are already in other rooms. If you bring them here, they leave those rooms. The conversations themselves do not change.", names.join(", "));
                ("Bring these chats here?", text, "Bring them here")
            }
        };
        let back = if bring.to.is_none() { Popup::RoomNew } else { Popup::None };
        let cancel = move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
            this.popup = back;
            cx.notify();
        };
        // quem muda de sala; muitos cabem menores
        let size = if bring.chats.len() == 1 { 120. } else { 76. };
        let mut who = div().relative().h_flex().flex_wrap().justify_center();
        for chat in &bring.chats {
            if let Some(pet) = self.pet_of(chat) {
                who = who.child(shown(self.portrait(&pet, size, window, cx), size));
            }
        }
        let stage = ds::dotted(&d)
            .rounded_l(px(16.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(200.))
            .p(px(16.))
            .child(div().absolute().right_0().top_0().bottom_0().w(px(1.)).bg(d.divider))
            .child(who);
        let side = div()
            .v_flex()
            .flex_1()
            .min_w_0()
            .p(px(24.))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .h(px(24.))
                    .child(div().text_size(px(16.)).font_weight(FontWeight::MEDIUM).text_color(d.text_strong).child(title))
                    .child(div().mr(px(-8.)).child(ds::icon_button("dialog-close", "close", false, &d).on_click(cx.listener(cancel)))),
            )
            .child(div().mt(px(6.)).mb(px(24.)).text_size(px(14.)).line_height(px(20.)).text_color(d.text_on_muted).child(text))
            .child(div().flex_1())
            .child(
                div()
                    .h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(button("room-bring-no", "Cancel", None, Variant::Secondary, &d).on_click(cx.listener(cancel)))
                    .child(button("room-bring-yes", yes, None, Variant::Primary, &d).on_click(cx.listener(move |this, _, window, cx| {
                        if this.popup != Popup::RoomBring {
                            return;
                        }
                        this.popup = Popup::None;
                        match &bring.to {
                            Some(to) => this.join(bring.chats.clone(), to, window, cx),
                            None => this.create_room(true, window, cx),
                        }
                    }))),
            );
        let content = div().flex().flex_none().min_h(px(200.)).child(stage).child(side);
        Some(crate::dialog_bare(600., content, cx.listener(cancel), (fade, lift), &d))
    }

    /// A sala sem ninguém.
    pub fn render_room_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let gone = self.room.gone.is_some().then(|| self.render_gone(cx));
        let d = ds(cx);
        crate::empty::empty(crate::empty::Art::Room, "No one here yet", "Add chats from any project to talk to them side by side.", true, &d)
            .child(
                div().flex_none().mt(px(24.)).child(button("room-empty-add", "Add chat", Some("plus"), Variant::Primary, &d)
                    .on_click(cx.listener(|this, e: &ClickEvent, _, cx| this.open_room_add(e.position(), cx)))),
            )
            .children(gone.map(|g| div().mt(px(16.)).child(g)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Den, MOST, cut, found, seat};

    fn den(id: &str) -> Den {
        Den { id: id.into(), ..Default::default() }
    }

    fn who(d: &Den) -> Vec<&str> {
        d.pets.iter().map(|p| p.chat.as_str()).collect()
    }

    fn chats(ids: &[&str]) -> Vec<(String, String)> {
        ids.iter().map(|i| (i.to_string(), "claude".to_string())).collect()
    }

    #[test]
    fn a_chat_is_in_one_room_at_a_time() {
        let mut dens = vec![den("a"), den("b")];
        seat(&mut dens, "a", &chats(&["1", "2"]));
        let color = dens[0].pets[1].color.clone();
        seat(&mut dens, "b", &chats(&["2", "2", "3"]));
        assert_eq!((who(&dens[0]), who(&dens[1])), (vec!["1"], vec!["2", "3"]));
        // o bichinho veio junto, e o próximo não é igual a ele
        assert!(dens[1].pets[0].color == color && dens[1].pets[1].color != color);
    }

    #[test]
    fn a_new_room_opens_with_the_companions_of_the_dialog() {
        let mut dens = vec![den("a")];
        seat(&mut dens, "a", &chats(&["1", "2"]));
        let new = Den { pets: vec![dens[0].pets[1].clone()], ..den("b") };
        let look = new.pets[0].color.clone();
        found(&mut dens, new);
        // entrar na sala depois não troca o bichinho nem repete a conversa
        seat(&mut dens, "b", &chats(&["2"]));
        assert_eq!((who(&dens[0]), who(&dens[1]), &dens[1].pets[0].color), (vec!["1"], vec!["2"], &look));
    }

    #[test]
    fn a_full_room_takes_no_one_and_nobody_is_lost() {
        let mut dens = vec![den("a"), den("b")];
        seat(&mut dens, "a", &chats(&["1", "2", "3", "4", "5", "6"]));
        assert_eq!(dens[0].pets.len(), MOST);
        seat(&mut dens, "b", &chats(&["7"]));
        seat(&mut dens, "a", &chats(&["7"]));
        assert_eq!((dens[0].pets.len(), who(&dens[1])), (MOST, vec!["7"]));
    }

    #[test]
    fn long_titles_are_cut() {
        assert_eq!(cut("Olá, você", 9), "Olá, você");
        assert_eq!(cut("Olá, você aí", 6), "Olá,…");
    }
}
