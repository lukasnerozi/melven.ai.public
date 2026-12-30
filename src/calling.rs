//! A ligação, como no Discord: uma por vez, e uma sala é uma ligação só.
//! O painel no pé da sidebar aparece quando ela não está à vista: diz onde é, leva de volta, silencia e sai.
//! Com a sidebar recolhida, é um botão redondo no canto. Ligar em outro lugar pergunta antes (`Ask`).
use crate::ds::{self, Variant, button, ds, icon};
use crate::sidebar::{faces, small_button};
use crate::term::{Call, Cmd};
use crate::toast::Kind as Note;
use crate::wave::{Part, Slice, Wave};
use crate::{MelvenApp, Popup, agent_name};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::collections::{BTreeSet, HashMap};
use std::time::Instant;

/// Quantos rostos de uma sala cabem no lugar do logo.
const FACES: usize = 3;
const DOT: f32 = 44.;

pub struct Calling {
    /// separadas das do campo de mensagem: a ligação de lá pode ser outra
    pub wave: Entity<Wave>,
    /// as do aviso
    wide: Entity<Slice>,
    clock: Entity<Slice>,
    few: Entity<Slice>,
    /// de cada sala, quem estava com o microfone aberto ao silenciar
    muted: HashMap<String, Vec<String>>,
    ask: Option<Ask>,
    ears: Ears,
    /// a conversa que espera a ligação atual desligar para começar a dela
    next: Option<String>,
}

/// Quem ouve você. O que você escolheu fica aqui; segurar Ctrl+1 a 5 muda só por um instante.
#[derive(Default)]
struct Ears {
    on: BTreeSet<String>,
    /// chamados segurando a tecla: ouvem só enquanto ela está apertada
    called: BTreeSet<String>,
    /// segurando agora
    held: Option<String>,
}

impl Ears {
    /// Você abriu ou fechou o microfone para um. Com a tecla apertada, vale ao soltar.
    fn set(&mut self, id: &str, open: bool) -> Vec<(String, Cmd)> {
        if open { self.on.insert(id.into()) } else { self.on.remove(id) };
        if self.held.is_some() { vec![] } else { vec![(id.into(), Cmd::Mute(!open))] }
    }

    /// Alguém entrou na ligação. Quem você ligou começa sozinho no microfone.
    fn joined(&mut self, id: &str) -> Vec<(String, Cmd)> {
        if self.called.remove(id) {
            return vec![];
        }
        let others: Vec<String> = std::mem::take(&mut self.on).into_iter().filter(|c| c != id).collect();
        self.on.insert(id.into());
        others.into_iter().map(|c| (c, Cmd::Mute(true))).collect()
    }

    fn left(&mut self, id: &str) {
        self.on.remove(id);
        self.called.remove(id);
        self.held.take_if(|h| h == id);
    }

    /// Segurou: só este ouve. `open`: quem está com o microfone aberto; `live`: este já está na ligação.
    fn hold(&mut self, id: &str, live: bool, open: impl IntoIterator<Item = String>) -> Vec<(String, Cmd)> {
        self.held = Some(id.into());
        if !live {
            self.called.insert(id.into());
        }
        let mut out: Vec<_> = self.on.iter().filter(|c| *c != id).map(|c| (c.clone(), Cmd::Mute(true))).collect();
        out.extend(open.into_iter().filter(|c| c != id && !self.on.contains(c)).map(|c| (c, Cmd::Mic(false))));
        out.push((id.into(), Cmd::Mic(true)));
        out
    }

    /// Soltou: cada um volta a como estava.
    fn release(&mut self, id: &str) -> Vec<(String, Cmd)> {
        // já está segurando outro: este só fecha
        if self.held.take_if(|h| h == id).is_none() {
            return if self.on.contains(id) { vec![] } else { vec![(id.into(), Cmd::Mic(false))] };
        }
        let mut out: Vec<_> = self.on.iter().map(|c| (c.clone(), Cmd::Mute(false))).collect();
        if !self.on.contains(id) {
            out.push((id.into(), Cmd::Mic(false)));
        }
        out
    }
}

/// A pergunta de quem liga com outra ligação em andamento. Guarda os textos: some devagar, já com tudo mudado.
#[derive(Clone)]
struct Ask {
    to: String,
    spot: Spot,
    way: Way,
    text: String,
}

/// Como os dois podem ficar na mesma ligação.
#[derive(Clone, Debug, PartialEq)]
enum Way {
    /// uma sala nova com os dois
    Found,
    /// esta conversa entra nesta sala
    Join { chat: String, den: String },
    /// não dá, e o motivo
    Never(&'static str),
}

/// `room` é a sala da ligação, `mine` a de quem se quer chamar.
fn way(call: &str, room: Option<(&str, bool)>, to: &str, mine: Option<(&str, bool)>, near: bool) -> Way {
    if !near {
        return Way::Never("Chats from different workspaces can't share a room.");
    }
    match (room, mine) {
        (Some((_, true)), _) | (None, Some((_, true))) => Way::Never("The room is full."),
        (Some((den, _)), _) => Way::Join { chat: to.into(), den: den.into() },
        // quem se quer chamar já tem sala: a ligação vai para lá, e ninguém sai de onde está
        (None, Some((den, _))) => Way::Join { chat: call.into(), den: den.into() },
        (None, None) => Way::Found,
    }
}

impl Calling {
    pub fn new(cx: &mut Context<MelvenApp>) -> Self {
        let wave = cx.new(|_| Wave::new());
        let mut part = |p| cx.new(|cx| Slice::new(wave.clone(), p, cx));
        Self { wide: part(Part::Wide), clock: part(Part::Clock), few: part(Part::Few), muted: HashMap::new(), ask: None, ears: Ears::default(), next: None, wave }
    }
}

/// Uma ligação com uma conversa, ou com as de uma sala.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    room: Option<String>,
    /// a mais recente primeiro
    chats: Vec<String>,
}

impl Spot {
    fn key(&self) -> &str {
        self.room.as_ref().unwrap_or(&self.chats[0])
    }

    /// Já está na tela: a sala aberta, ou a conversa, sozinha.
    fn seen(&self, room: Option<&str>, chat: Option<&str>) -> bool {
        match room {
            Some(r) => self.room.as_deref() == Some(r),
            None => chat.is_some_and(|c| self.chats == [c]),
        }
    }
}

/// Junta as conversas da mesma sala. `calls` vem com a mais recente primeiro.
fn gather(calls: impl IntoIterator<Item = (String, Option<String>)>) -> Vec<Spot> {
    let mut all: Vec<Spot> = Vec::new();
    for (chat, room) in calls {
        match all.iter_mut().find(|s| room.is_some() && s.room == room) {
            Some(s) => s.chats.push(chat),
            None => all.push(Spot { room, chats: vec![chat] }),
        }
    }
    all
}

/// Quem representa a sala: quem fala, depois quem ouve.
fn lead(chats: &[String], call: impl Fn(&str) -> Call) -> &String {
    let rank = |c: Call| if c.speaking { 0 } else if c.mic { 1 } else if c.thinking || c.waiting { 2 } else { 3 };
    chats.iter().min_by_key(|id| rank(call(id))).unwrap_or(&chats[0])
}

impl MelvenApp {
    /// Onde há ligação, a mais recente primeiro. Só há mais de uma enquanto a outra desliga.
    fn spots(&self) -> Vec<Spot> {
        let mut on: Vec<(&String, Option<&Instant>)> = self.voices.iter().map(|id| (id, self.call_since.get(id))).collect();
        on.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        gather(on.into_iter().map(|(id, _)| (id.clone(), self.room.owner(id).map(|d| d.id.clone()))))
    }

    /// A ligação, se não está à vista.
    fn call_away(&self) -> Option<Spot> {
        let spot = self.spots().into_iter().next()?;
        let room = self.room.open().map(|d| d.id.as_str());
        // na tela inicial nenhuma conversa está à vista
        (!self.in_sight() || !spot.seen(room, self.current.as_deref())).then_some(spot)
    }

    /// Um projeto está aberto, e não a tela inicial.
    pub fn in_sight(&self) -> bool {
        self.side.open()
    }

    fn call_of(&self, id: &str) -> Call {
        self.calls.get(id).copied().unwrap_or_default()
    }

    /// A ligação do cartão, e quando ela começou. Numa sala, a de quem fala.
    pub fn carded_call(&self) -> Option<(Call, Instant)> {
        let spot = self.call_away()?;
        let since = spot.chats.iter().filter_map(|id| self.call_since.get(id)).min().copied();
        Some((self.call_of(lead(&spot.chats, |id| self.call_of(id))), since.unwrap_or_else(Instant::now)))
    }

    /// Uma conversa desligou, ou fechou.
    pub fn call_ended(&mut self, id: &str, cx: &mut Context<Self>) {
        self.calling.ears.left(id);
        if !self.voices.is_empty() {
            return;
        }
        if matches!(self.popup, Popup::Calls | Popup::CallAsk) {
            self.popup = Popup::None;
        }
        if let Some(to) = self.calling.next.take() {
            self.dial(&to, cx);
        }
    }

    /// Só uma ligação por vez: fica a desta conversa, com a sala dela, e as outras desligam.
    pub fn keep_one_call(&mut self, id: &str, cx: &mut Context<Self>) {
        let gone: Vec<Spot> = self.spots().into_iter().filter(|s| !s.chats.iter().any(|c| c == id)).collect();
        for spot in &gone {
            let name = ds::cut(&self.call_name(spot), 40);
            self.end_spot(spot, cx);
            self.toast(Note::Info, format!("The call in “{name}” ended: one call at a time"), None, cx);
        }
    }

    /// Liga para esta conversa ou, se há ligação em outro lugar, pergunta antes. `true` se ela não vai ligar agora.
    pub fn busy_line(&mut self, to: &str, cx: &mut Context<Self>) -> bool {
        // a que ainda está chamando não tem como ser desligada
        if let Some((id, _)) = self.dialling.as_ref().filter(|(id, _)| id != to && !self.same_call(id, to)) {
            let name = self.store.head(id).map_or("the other chat", |c| agent_name(&c.agent)).to_string();
            self.toast(Note::Info, format!("Still calling {name}"), None, cx);
            cx.notify();
            return true;
        }
        let Some(spot) = self.spots().into_iter().find(|s| !s.chats.iter().any(|c| c == to || self.same_call(c, to))) else { return false };
        let near = self.store.home_of(&spot.chats[0]) == self.store.home_of(to);
        let den = |id: Option<String>| id.and_then(|id| self.room.get(&id).map(|(d, pets)| (d.id.clone(), pets.len() >= crate::room::MOST)));
        let (room, mine) = (den(spot.room.clone()), den(self.room.owner(to).map(|d| d.id.clone())));
        let of = |d: &Option<(String, bool)>| d.as_ref().map(|(id, full)| (id.clone(), *full));
        let (room, mine) = (of(&room), of(&mine));
        let way = way(
            &spot.chats[0],
            room.as_ref().map(|(id, full)| (id.as_str(), *full)),
            to,
            mine.as_ref().map(|(id, full)| (id.as_str(), *full)),
            near,
        );
        let new = self.agent_of(to);
        let place = ds::cut(&self.call_name(&spot), 40);
        let now = match &spot.room {
            Some(_) => format!("You are talking in “{place}”."),
            None => format!("You are talking to {} in “{place}”.", self.agent_of(&spot.chats[0])),
        };
        let rest = match &way {
            Way::Found => format!("Bring {new} in, or leave and start a new call."),
            Way::Join { chat, .. } if chat == to => match self.room.owner(to) {
                // ela muda de sala, e isso é dito antes
                Some(old) => format!("If you bring {new} in, this chat leaves the room “{}”.", ds::cut(&old.name, 30)),
                None => format!("Bring {new} in, or leave and start a new call."),
            },
            Way::Join { den, .. } => {
                let name = self.room.get(den).map_or(String::new(), |(d, _)| ds::cut(&d.name, 30));
                format!("Continue the call in the room “{name}”, or leave and start a new one.")
            }
            Way::Never(why) => why.to_string(),
        };
        self.calling.ask = Some(Ask { to: to.into(), spot, way, text: format!("{now} {rest}") });
        self.popup = Popup::CallAsk;
        self.tip_over = None;
        cx.notify();
        true
    }

    fn agent_of(&self, chat: &str) -> String {
        self.store.head(chat).map_or("", |c| agent_name(&c.agent)).into()
    }

    /// As duas estão na mesma sala.
    fn same_call(&self, a: &str, b: &str) -> bool {
        let of = |id| self.room.owner(id).map(|d| &d.id);
        of(a).is_some() && of(a) == of(b)
    }

    /// Os dois na mesma sala: quem já estava continua na ligação, e o novo é chamado.
    fn share_call(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.calling.ask.clone().filter(|_| self.popup == Popup::CallAsk) else { return };
        self.popup = Popup::None;
        // só um microfone aberto por vez: o do novo abre quando ele atender
        for id in &ask.spot.chats {
            self.set_mic(id, false, cx);
        }
        match &ask.way {
            Way::Found => self.found_room([ask.spot.chats[0].clone(), ask.to.clone()], &ask.to, window, cx),
            Way::Join { chat, den } => self.join(vec![chat.clone()], den, window, cx),
            Way::Never(_) => return cx.notify(),
        }
        if let Some(den) = self.room.owner(&ask.to).map(|d| d.id.clone()) {
            self.open_in_room(&ask.to, &den, window, cx);
        }
        self.dial(&ask.to, cx);
    }

    /// Sai da atual e, quando ela desligar, liga para o novo.
    fn swap_call(&mut self, cx: &mut Context<Self>) {
        const WAIT: std::time::Duration = std::time::Duration::from_secs(15);
        let Some(ask) = self.calling.ask.clone().filter(|_| self.popup == Popup::CallAsk) else { return };
        self.popup = Popup::None;
        if self.voices.is_empty() {
            return self.dial(&ask.to, cx);
        }
        self.calling.next = Some(ask.to.clone());
        for spot in self.spots() {
            self.end_spot(&spot, cx);
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WAIT).await;
            let _ = this.update(cx, |me, cx| {
                if me.calling.next.take_if(|to| *to == ask.to).is_some() {
                    me.toast(Note::Warning, "The other call didn't end, so the new one didn't start", None, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn go_to_call(&mut self, spot: &Spot, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = Popup::None;
        self.tip_over = None;
        match &spot.room {
            // a sala inteira, ou a conversa que já estava aberta fora dela
            Some(room) => self.open_in_room(lead(&spot.chats, |id| self.call_of(id)).clone().as_str(), room, window, cx),
            None => self.open_listed(spot.chats[0].clone(), window, cx),
        }
        cx.notify();
    }

    fn mute_spot(&mut self, spot: &Spot, cx: &mut Context<Self>) {
        let open: Vec<String> = spot.chats.iter().filter(|id| self.call_of(id).mic).cloned().collect();
        if open.is_empty() {
            // voltam só os que ouviam
            let mut back = self.calling.muted.remove(spot.key()).unwrap_or_default();
            back.retain(|id| spot.chats.contains(id));
            if back.is_empty() {
                back.push(spot.chats[0].clone());
            }
            for id in &back {
                self.set_mic(id, true, cx);
            }
        } else {
            for id in &open {
                self.set_mic(id, false, cx);
            }
            self.calling.muted.insert(spot.key().into(), open);
        }
    }

    fn tell(&self, all: Vec<(String, Cmd)>) {
        for (id, cmd) in all {
            if let Some(term) = self.terms.get(&id) {
                term.send(cmd);
            }
        }
    }

    /// Este agente ouve você, ou não. Os outros ficam como estão.
    pub fn set_mic(&mut self, id: &str, open: bool, cx: &mut Context<Self>) {
        let all = self.calling.ears.set(id, open);
        self.tell(all);
        cx.notify();
    }

    /// Atendeu.
    pub fn call_joined(&mut self, id: &str) {
        let all = self.calling.ears.joined(id);
        self.tell(all);
    }

    /// Ligou pelo botão: não vale mais o pedido de quem só segurou a tecla.
    pub fn call_dialled(&mut self, id: &str) {
        self.calling.ears.called.remove(id);
    }

    /// Segurou a tecla ou o bichinho: só este ouve, e é chamado se ainda não está na ligação.
    pub fn hold_mic(&mut self, id: &str) {
        let open: Vec<String> = self.calls.iter().filter(|(_, c)| c.mic).map(|(id, _)| id.clone()).collect();
        let all = self.calling.ears.hold(id, self.voices.contains(id), open);
        self.tell(all);
    }

    pub fn release_mic(&mut self, id: &str) {
        let all = self.calling.ears.release(id);
        self.tell(all);
    }

    /// O microfone de um agente, na linha dele.
    pub fn ear_button(&self, chat: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let d = ds(cx);
        let call = self.call_of(chat);
        let open = call.mic || call.connecting;
        let (key, id, name) = (format!("ear-{chat}"), chat.to_string(), self.agent_of(chat));
        let tip = if open { format!("Mute yourself for {name}") } else { format!("Let {name} hear you") };
        let el = small_button(ElementId::Name(key.clone().into()), if open { "mic" } else { "micoff" }, &d)
            .mr(px(-6.))
            // ainda chamando, não há o que fechar
            .when(!call.connecting, |s| {
                s.on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.set_mic(&id, !open, cx)
                }))
            });
        self.tip(el, &key, tip, ds::Side::Right, cx)
    }

    /// Numa sala, desliga todos.
    fn end_spot(&mut self, spot: &Spot, cx: &mut Context<Self>) {
        self.calling.muted.remove(spot.key());
        for term in spot.chats.iter().filter_map(|id| self.terms.get(id)) {
            term.send(Cmd::HangUp);
        }
        self.tip_over = None;
        cx.notify();
    }

    fn call_name(&self, spot: &Spot) -> String {
        match spot.room.as_ref().and_then(|id| self.room.get(id)) {
            Some((den, _)) => den.name.clone(),
            None => self.store.head(&spot.chats[0]).map(|c| c.name()).unwrap_or_default(),
        }
    }

    /// Os rostos da sala, ou o logo do agente.
    fn call_face(&self, spot: &Spot, side: f32, d: &ds::Ds) -> AnyElement {
        if let Some((_, pets)) = spot.room.as_ref().and_then(|id| self.room.get(id)) {
            let on: Vec<_> = pets.iter().filter(|p| spot.chats.contains(&p.chat)).take(FACES).cloned().collect();
            return faces(&on, side, |_| true, d).into_any_element();
        }
        ds::agent_logo(self.store.head(&spot.chats[0]).map_or("", |c| &c.agent), true, d)
    }

    fn call_button(&self, id: &'static str, glyph: &str, text: &'static str, leave: bool, d: &ds::Ds) -> Stateful<Div> {
        let (bg, over, fg) = if leave { (d.danger, d.danger_hover, gpui_kit::white()) } else { (d.surface_muted, d.hover, d.text_primary) };
        div()
            .id(id)
            .h_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .h(px(32.))
            .rounded(px(10.))
            .bg(bg)
            .hover(move |s| s.bg(over))
            .cursor_pointer()
            .text_size(px(13.))
            .line_height(px(18.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .child(icon(glyph, 16., fg))
            .child(text)
    }

    /// O painel: onde é a ligação, há quanto tempo, Mute e Leave.
    fn call_card(&self, spot: &Spot, d: &ds::Ds, cx: &mut Context<Self>) -> Div {
        let calls: Vec<Call> = spot.chats.iter().map(|id| self.call_of(id)).collect();
        let dialling = calls.iter().all(|c| c.connecting);
        let open = calls.iter().any(|c| c.mic || c.connecting);
        let (to, quiet, end) = (spot.clone(), spot.clone(), spot.clone());
        let (hover, tone) = (d.hover, if dialling || !open { d.text_secondary } else { d.success });
        let who = div()
            .id("call-back")
            .h_flex()
            .items_center()
            .gap(px(8.))
            .p(px(6.))
            .rounded(px(8.))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, window, cx| this.go_to_call(&to, window, cx)))
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(tone)
                            .child(icon(if open { "sound" } else { "micoff" }, 14., tone))
                            .child(if dialling { "Connecting" } else if open { "Voice connected" } else { "Muted" }),
                    )
                    .child(div().truncate().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(self.call_name(spot))),
            )
            .child(self.calling.clock.clone());
        div()
            .v_flex()
            .p(px(6.))
            .rounded(px(12.))
            .bg(d.surface_raised)
            .child(who)
            .child(
                div()
                    .h_flex()
                    .gap(px(8.))
                    .p(px(6.))
                    .child(
                        self.call_button("call-mute", if open { "mic" } else { "micoff" }, if open { "Mute" } else { "Unmute" }, false, d)
                            .on_click(cx.listener(move |this, _, _, cx| this.mute_spot(&quiet, cx))),
                    )
                    .child(self.call_button("call-leave", "phone", "Leave", true, d).on_click(cx.listener(move |this, _, _, cx| this.end_spot(&end, cx)))),
            )
    }

    /// No pé da sidebar e da tela inicial.
    pub fn render_calling(&self, cx: &mut Context<Self>) -> Option<Div> {
        let spot = self.call_away()?;
        let d = ds(cx);
        Some(self.call_card(&spot, &d, cx).flex_none().mt(px(8.)).shadow(d.shadow_surface()))
    }

    /// Com a sidebar recolhida: um botão no canto. O clique leva de volta; o direito abre o painel.
    pub fn render_calling_dot(&self, cx: &mut Context<Self>) -> Option<Div> {
        let t = self.fx.show("calling-dot", self.side_shut, 260)?;
        let spot = self.call_away()?;
        let d = ds(cx);
        let to = spot.clone();
        let hover = d.hover;
        // numa sala estreita o campo de mensagem ocupa o canto
        let low = if self.room.on() && self.room.width() < 810. { 148. } else { 24. };
        let tip = format!("On a call in {}", ds::cut(&self.call_name(&spot), 40));
        let dot = div()
            .id("calling-dot")
            .v_flex()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .size(px(DOT))
            .rounded(px(DOT / 2.))
            .bg(d.surface_raised)
            .shadow(d.shadow_surface())
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(self.call_face(&spot, 12., &d))
            .child(self.calling.few.clone())
            .map(|el| self.tip(el, "calling-dot", tip, ds::Side::Right, cx))
            .on_click(cx.listener(move |this, _, window, cx| this.go_to_call(&to, window, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.popup = if this.popup == Popup::Calls { Popup::None } else { Popup::Calls };
                    this.tip_over = None;
                    cx.notify();
                }),
            );
        let card = self.fx.show("calls", self.popup == Popup::Calls, 130).map(|t| {
            let _shade = ds::faded(t);
            let card = self.call_card(&spot, &d, cx).absolute().left_0().bottom(px(DOT + 8.)).w(px(248.)).shadow(d.shadow_menu()).occlude().opacity(t);
            deferred(card).with_priority(1)
        });
        Some(div().absolute().left(px(14. - 16. * (1. - t))).bottom(px(low)).opacity(t).child(dot).children(card))
    }

    /// Esta conversa está em ligação.
    pub fn in_call(&self, chat: &str) -> bool {
        self.voices.contains(chat)
    }

    /// O anel verde de quem está falando.
    fn ring(el: Div, on: bool, d: &ds::Ds) -> Div {
        el.when(on, |s| s.shadow(vec![BoxShadow::new(px(0.), px(0.), ds::shade(d.success)).spread_radius(px(1.5))]))
    }

    /// O rosto de quem está na ligação, no lugar do logo da linha dele.
    pub fn call_avatar(&self, chat: &str, d: &ds::Ds) -> Div {
        let pet = self.room.owner(chat).and_then(|r| self.room.get(&r.id)).and_then(|(_, pets)| pets.iter().find(|p| p.chat == chat).cloned());
        let inner = match pet {
            Some(pet) => faces(&[pet], 16., |_| true, d).into_any_element(),
            None => ds::agent_logo(self.store.head(chat).map_or("", |c| &c.agent), true, d),
        };
        let disc = div().flex().flex_none().items_center().justify_center().size(px(22.)).rounded_full().bg(d.surface_muted).child(inner);
        Self::ring(disc, self.call_of(chat).speaking, d)
    }

    /// Você, embaixo de quem está na ligação.
    pub fn call_you(&self, chats: &[&str], (left, gap): (f32, f32), d: &ds::Ds) -> Div {
        let open = chats.iter().any(|id| self.call_of(id).mic);
        let letter: String = self.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "Y".into());
        let disc = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(22.))
            .rounded_full()
            .bg(d.surface_muted)
            .text_size(px(11.))
            .text_color(d.text_primary)
            .child(letter);
        div()
            .h_flex()
            .items_center()
            .gap(px(gap))
            .h(px(32.))
            .pl(px(left))
            // no centro do microfone de cada agente, que é um botão
            .pr(px(9.))
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(d.text_secondary)
            .child(disc)
            .child(div().flex_1().child("You"))
            .when(!open, |s| s.child(icon("micoff", 16., d.text_secondary)))
    }

    /// O clique em quem está na ligação: a sala dele, já com ele escolhido, ou a conversa.
    pub fn open_caller(&mut self, chat: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.room.owner(chat).map(|d| d.id.clone()) {
            Some(den) => self.open_in_room(chat, &den, window, cx),
            None => self.open_listed(chat.into(), window, cx),
        }
    }

    /// "You are already on a call": os dois juntos, sair e ligar, ou nada.
    pub fn render_call_ask(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.popup == Popup::CallAsk;
        let fade = self.fx.show("call-ask", open, 130)?;
        let lift = self.fx.show("call-ask-card", open, 200).unwrap_or(0.);
        let ask = self.calling.ask.as_ref()?;
        let _shade = ds::faded(fade);
        let d = ds(cx);
        let new = self.agent_of(&ask.to);
        let disc = |inner: AnyElement| div().flex().flex_none().items_center().justify_center().size(px(60.)).rounded_full().bg(d.surface_raised).child(inner);
        let agent = |id: &str| ds::agent_logo(self.store.head(id).map_or("", |c| &c.agent), false, &d);
        let here = match ask.spot.room {
            Some(_) => self.call_face(&ask.spot, 18., &d),
            None => agent(&ask.spot.chats[0]),
        };
        let art = ds::dotted(&d)
            .h_flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .h(px(136.))
            .rounded(px(12.))
            .overflow_hidden()
            .child(Self::ring(disc(here), true, &d))
            .child(self.calling.wide.clone())
            // ainda fora da ligação
            .child(disc(agent(&ask.to)).border_1().border_dashed().border_color(d.text_secondary));
        let both = match &ask.way {
            Way::Found => Some("Create a room with both".to_string()),
            Way::Join { chat, .. } if *chat == ask.to => Some(format!("Add {new} to the room")),
            Way::Join { .. } => Some("Continue in the room".into()),
            Way::Never(_) => None,
        };
        let cancel = |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
            this.popup = Popup::None;
            cx.notify();
        };
        let main = both.is_none();
        let content = div()
            .v_flex()
            .flex_none()
            .p(px(16.))
            .pb(px(12.))
            .child(art)
            .child(div().mt(px(18.)).text_center().text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::MEDIUM).text_color(d.text_strong).child("You are already on a call"))
            .child(div().mt(px(4.)).mb(px(20.)).px(px(16.)).text_center().text_size(px(14.)).line_height(px(20.)).text_color(d.text_on_muted).child(ask.text.clone()))
            .child(
                div()
                    .v_flex()
                    .gap(px(8.))
                    .children(both.map(|t| {
                        button("call-both", t, None, Variant::Primary, &d).w_full().on_click(cx.listener(|this, _, window, cx| this.share_call(window, cx)))
                    }))
                    .child(
                        button("call-swap", format!("Leave and call {new}"), None, if main { Variant::Primary } else { Variant::Secondary }, &d)
                            .w_full()
                            .on_click(cx.listener(|this, _, _, cx| this.swap_call(cx))),
                    )
                    .child(button("call-stay", "Cancel", None, Variant::Ghost, &d).w_full().on_click(cx.listener(cancel))),
            );
        Some(crate::dialog_bare(400., content, cx.listener(cancel), (fade, lift), &d))
    }
}

#[cfg(test)]
mod tests {
    use super::{Cmd, Ears, Spot, Way, gather, lead, way};
    use crate::term::Call;

    fn spot(room: Option<&str>, chats: &[&str]) -> Spot {
        Spot { room: room.map(Into::into), chats: chats.iter().map(|c| c.to_string()).collect() }
    }

    #[test]
    fn a_room_is_one_call() {
        let calls = [("a", None), ("b", Some("r")), ("c", None), ("d", Some("r"))].map(|(c, r): (&str, Option<&str>)| (c.to_string(), r.map(String::from)));
        assert_eq!(gather(calls), [spot(None, &["a"]), spot(Some("r"), &["b", "d"]), spot(None, &["c"])]);
    }

    #[test]
    fn the_card_hides_only_where_the_call_is() {
        let (one, room) = (spot(None, &["a"]), spot(Some("r"), &["b", "d"]));
        assert!(one.seen(None, Some("a")) && !one.seen(None, Some("b")) && !one.seen(None, None));
        // dentro de um grupo, a ligação de outra conversa continua no cartão
        assert!(!one.seen(Some("r"), Some("b")) && room.seen(Some("r"), Some("x")) && !room.seen(Some("s"), Some("x")));
        // uma das duas, aberta fora da sala: a outra não está à vista
        assert!(!room.seen(None, Some("b")) && spot(Some("r"), &["b"]).seen(None, Some("b")));
    }

    #[test]
    fn who_speaks_stands_for_the_room() {
        let chats = ["a", "b", "c"].map(String::from);
        let call = |id: &str| Call { mic: id == "b", speaking: id == "c", ..Default::default() };
        assert_eq!(lead(&chats, call), "c");
        assert_eq!(lead(&chats, |id| Call { mic: id == "b", ..Default::default() }), "b");
        assert_eq!(lead(&chats, |_| Call::default()), "a");
    }

    fn said(all: Vec<(String, Cmd)>) -> Vec<String> {
        let mut out: Vec<String> = all.into_iter().map(|(id, c)| match c {
            Cmd::Mute(shut) => format!("{id} mute {shut}"),
            Cmd::Mic(open) => format!("{id} mic {open}"),
            _ => unreachable!(),
        }).collect();
        out.sort();
        out
    }

    #[test]
    fn each_agent_has_its_own_microphone() {
        let mut e = Ears::default();
        assert!(e.joined("a").is_empty());
        // quem entra começa sozinho no microfone, e o outro abre à parte
        assert_eq!(said(e.joined("b")), ["a mute true"]);
        assert_eq!(said(e.set("a", true)), ["a mute false"]);
        assert_eq!(said(e.set("b", false)), ["b mute true"]);
        assert_eq!(e.on.iter().collect::<Vec<_>>(), ["a"]);
        e.left("a");
        assert!(e.on.is_empty());
    }

    #[test]
    fn holding_the_key_puts_the_microphones_back() {
        let mut e = Ears::default();
        e.joined("a");
        e.joined("b");
        e.set("a", true);
        // c nem estava na ligação: é chamado, e só ele ouve
        assert_eq!(said(e.hold("c", false, ["a".into(), "b".into()])), ["a mute true", "b mute true", "c mic true"]);
        assert!(e.joined("c").is_empty());
        // um clique no meio vale ao soltar
        assert!(e.set("b", false).is_empty());
        assert_eq!(said(e.release("c")), ["a mute false", "c mic false"]);
        // quem já ouvia continua ouvindo; passar direto de um para outro não abre ninguém no meio
        assert_eq!(said(e.hold("a", true, ["a".into()])), ["a mic true"]);
        assert_eq!(said(e.hold("c", true, ["a".into()])), ["a mute true", "c mic true"]);
        assert!(e.release("a").is_empty());
        assert_eq!(said(e.release("c")), ["a mute false", "c mic false"]);
    }

    #[test]
    fn calling_someone_else_offers_one_call_for_both() {
        let join = |chat: &str, den: &str| Way::Join { chat: chat.into(), den: den.into() };
        assert_eq!(way("a", None, "b", None, true), Way::Found);
        // a ligação já é numa sala: o novo entra nela, mesmo que venha de outra
        assert_eq!(way("a", Some(("r", false)), "b", None, true), join("b", "r"));
        assert_eq!(way("a", Some(("r", false)), "b", Some(("s", true)), true), join("b", "r"));
        // só o novo tem sala: a ligação vai para lá
        assert_eq!(way("a", None, "b", Some(("s", false)), true), join("a", "s"));
        for never in [way("a", Some(("r", true)), "b", None, true), way("a", None, "b", Some(("s", true)), true), way("a", None, "b", None, false)] {
            assert!(matches!(never, Way::Never(_)));
        }
    }
}
