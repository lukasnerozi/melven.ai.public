//! A sidebar de um projeto: as salas com as conversas delas, as conversas soltas e, se a pessoa
//! quiser, outros projetos do mesmo workspace ao lado.
pub mod menu;

use crate::ds::{self, WindowCorners, agent_logo_side, ds, icon};
use crate::room::Den;
use crate::store::{Chat, Project};
use crate::{MelvenApp, Popup, picture, room, services};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::*;
use gpui_kit::*;
use menu::What;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;

/// Altura de uma linha (32) com o espaço de 1 acima dela.
const ROW: f32 = 33.;
/// Espaço entre a última sala e as conversas soltas.
const GAP: f32 = 10.;
/// Quantas salas e conversas soltas aparecem antes do "Show more".
const ROOMS: usize = 3;
const CHATS: usize = 8;
/// Duração do zoom de uma linha que sai.
const ROW_MS: u64 = 340;

const WAIT: u32 = 0xff6a13;
const DONE: u32 = 0x1a80ff;

/// A ordem dos cartões na página de projetos.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Default, Debug)]
pub enum Sort {
    #[default]
    Recent,
    Name,
    Added,
}

/// O que fica em `sidebar.json`.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Saved {
    /// projeto → os que foram trazidos para o lado dele
    beside: BTreeMap<String, Vec<String>>,
    /// projetos recolhidos, quando há mais de um
    shut: BTreeSet<String>,
    sort: Sort,
    /// o workspace usado por último, em que o app abre
    last: Option<String>,
}

#[derive(Default)]
pub struct Side {
    /// o projeto aberto; sem ele, a tela é a página de projetos ou a inicial
    pub project: Option<String>,
    saved: Saved,
    /// listas inteiras à vista, depois do "Show more"
    more: HashSet<String>,
    /// conversas que terminaram e ainda não foram lidas
    pub unread: HashSet<String>,
    pub menu: Option<menu::Menu>,
    pub rename: Option<menu::Rename>,
}

fn file() -> PathBuf {
    crate::store::data_dir().join("sidebar.json")
}

impl Side {
    pub fn load() -> Self {
        let saved = std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { saved, ..Default::default() }
    }

    fn save(&self) {
        let write = || crate::store::replace(&file(), &serde_json::to_vec(&self.saved)?);
        if let Err(e) = write() {
            eprintln!("sidebar: {e}");
        }
    }

    /// Um projeto está aberto; sem ele, é a tela inicial.
    pub fn open(&self) -> bool {
        self.project.is_some()
    }

    pub fn sort(&self) -> Sort {
        self.saved.sort
    }

    pub fn set_sort(&mut self, sort: Sort) {
        self.saved.sort = sort;
        self.save();
    }

    pub fn last(&self) -> Option<&str> {
        self.saved.last.as_deref()
    }

    pub fn set_last(&mut self, workspace: &str) {
        if self.last() != Some(workspace) {
            self.saved.last = Some(workspace.into());
            self.save();
        }
    }

    /// O projeto aberto e os trazidos para o lado dele.
    pub fn paths(&self) -> Vec<&str> {
        let Some(main) = self.project.as_deref() else { return vec![] };
        let beside = self.saved.beside.get(main).into_iter().flatten().map(String::as_str).filter(|p| *p != main);
        std::iter::once(main).chain(beside).collect()
    }

    fn add(&mut self, path: &str) {
        let Some(main) = self.project.clone().filter(|m| m != path) else { return };
        let list = self.saved.beside.entry(main).or_default();
        if !list.iter().any(|p| p == path) {
            list.push(path.into());
        }
        self.saved.shut.remove(path);
        self.save();
    }

    fn take_out(&mut self, path: &str) {
        let Some(main) = self.project.clone() else { return };
        if let Some(list) = self.saved.beside.get_mut(&main) {
            list.retain(|p| p != path);
        }
        self.saved.beside.retain(|_, l| !l.is_empty());
        self.save();
    }

    /// Esquece o que não vale mais: projetos apagados, ou que foram para outro workspace.
    pub fn prune(&mut self, store: &crate::store::Store) {
        let home = |p: &str| store.project(p).map(|p| p.workspace.clone());
        self.saved.beside.retain(|main, list| {
            let ws = home(main);
            list.retain(|p| ws.is_some() && home(p) == ws);
            !list.is_empty()
        });
        self.saved.shut.retain(|p| home(p).is_some());
        self.save();
    }

    /// Deixa o projeto aberto na lista, para algo novo dele aparecer.
    pub fn show(&mut self, path: &str) {
        if self.saved.shut.remove(path) {
            self.save();
        }
    }

    fn toggle(&mut self, path: &str) {
        if !self.saved.shut.remove(path) {
            self.saved.shut.insert(path.into());
        }
        self.save();
    }
}

/// Uma linha e quanto dela aparece (1 = inteira; menos, saindo ou voltando).
struct Row {
    t: f32,
    el: AnyElement,
    /// as que vêm logo embaixo, presas a ela: quem está na ligação
    under: Vec<Row>,
}

impl Row {
    fn new(t: f32, el: impl IntoElement) -> Self {
        Self { t, el: el.into_any_element(), under: vec![] }
    }

    /// Encolhe na altura e nos lados, e some, como um zoom para trás.
    fn into_element(self) -> AnyElement {
        let t = self.t;
        div()
            .flex_none()
            .h(px(ROW * t))
            .pt(px(t))
            .overflow_hidden()
            .when(t < 1., |s| s.opacity(t).px(px(16. * (1. - t))))
            .child(self.el)
            .into_any_element()
    }
}

fn row_key(id: &str) -> String {
    format!("chat-row-{id}")
}

/// Uma conversa apagada, só enquanto a saída dela anda.
pub struct Leaving {
    id: String,
    project: String,
    /// a sala em que ela estava
    room: Option<String>,
    at: usize,
    agent: String,
    title: String,
}

/// O sinal no fim de uma linha: um só, o mais importante.
#[derive(Clone, Copy, PartialEq, PartialOrd, Debug)]
pub enum Sign {
    /// um serviço que o agente deixou rodando
    Service,
    Work,
    Done,
    Wait,
}

/// Os rostinhos de uma sala; `on` diz quais ficam com a cor deles.
pub fn faces(pets: &[room::Pet], size: f32, on: impl Fn(&room::Pet) -> bool, d: &ds::Ds) -> Div {
    div().h_flex().flex_none().items_center().children(pets.iter().enumerate().map(|(i, p)| {
        let color = if on(p) { p.color() } else { gray(p.color(), d.dark) };
        let eye = || div().w(px(size / 8.)).h(px(size / 5.)).rounded(px(1.)).bg(gpui_kit::black().opacity(0.75));
        div()
            .h_flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(size / 6.))
            .size(px(size))
            .rounded(px(size * 0.42))
            .when(i > 0, |s| s.ml(px(-size / 5.)))
            .bg(rgb(color))
            .child(eye())
            .child(eye())
    }))
}

fn gray(color: u32, dark: bool) -> u32 {
    let part = |n: u32| (color >> n & 255) as f32;
    let light = (0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)) * if dark { 0.65 } else { 1.35 };
    let v = light.clamp(0., 225.) as u32;
    v << 16 | v << 8 | v
}

/// Linha da lista: 32px, texto de 12px, mais claro só no que está em uso.
pub fn line(id: impl Into<ElementId>, left: f32, on: bool, d: &ds::Ds) -> Stateful<Div> {
    let hover = d.hover;
    div()
        .id(id)
        .relative()
        .h_flex()
        .items_center()
        .gap(px(8.))
        .h(px(32.))
        .pl(px(left))
        .pr(px(10.))
        .rounded(px(10.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(if on { d.text_primary } else { d.text_secondary })
        .cursor_pointer()
        .when(on && d.dark, |s| s.bg(rgb(0x262626)))
        // no claro, o cinza some no fundo da sidebar: branco com contorno, por dentro da linha
        .when(on && !d.dark, |s| s.bg(d.surface).child(div().absolute().inset_0().rounded(px(10.)).border_1().border_color(d.neutral_300)))
        .when(!on, |s| s.hover(move |s| s.bg(hover)))
}

/// Botão de 26px das linhas de projeto.
pub fn small_button(id: ElementId, glyph: &str, d: &ds::Ds) -> Stateful<Div> {
    let hover = if d.dark { d.meter_track } else { d.divider };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(26.))
        .rounded(px(8.))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(icon(glyph, 16., d.text_secondary))
}

impl MelvenApp {
    /// A pasta em que a tela está: a da conversa aberta ou, numa sala vazia, a do projeto.
    pub fn folder(&self) -> Option<String> {
        self.current.as_deref().and_then(|id| self.store.head(id)).map(|c| c.cwd.clone()).or_else(|| self.side.project.clone())
    }

    /// Os projetos na sidebar.
    pub fn side_projects(&self) -> Vec<&Project> {
        self.side.paths().into_iter().filter_map(|p| self.store.project(p)).collect()
    }

    /// Passa a tela para este projeto, se ele ainda não está na sidebar.
    pub fn place(&mut self, path: &str) {
        if !self.side.paths().contains(&path) {
            self.side.project = Some(path.into());
        }
        self.workspace = self.store.project(path).map(|p| p.workspace.clone());
        if let Some(id) = &self.workspace {
            self.side.set_last(id);
        }
    }

    /// Abre um projeto na conversa mais recente dele, ou numa nova.
    pub fn open_project(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_open(path, cx) {
            return;
        }
        self.toasts.retry();
        self.close_form();
        self.home.confirm = None;
        self.close_room(cx);
        self.side.project = Some(path.into());
        let last = self.store.in_project(path).into_iter().find(|c| !c.empty()).map(|c| c.id.clone());
        match last {
            Some(id) => self.switch_chat(Some(id), window, cx),
            None => self.new_chat(path, window, cx),
        }
    }

    /// A pasta ainda existe? Se não, avisa.
    pub fn can_open(&mut self, path: &str, cx: &mut Context<Self>) -> bool {
        let ok = std::path::Path::new(path).is_dir();
        if !ok {
            self.toasts.slip(format!("Folder unavailable: {path}"));
            cx.notify();
        }
        ok
    }

    /// Fecha a sala à vista; as conversas dela continuam.
    pub fn close_room(&mut self, cx: &mut Context<Self>) {
        if self.room.on() {
            self.talk_stop(true, cx);
            self.talk_stop(false, cx);
            self.room.close();
        }
    }

    /// Clique numa conversa da lista: ela sozinha, mesmo que esteja numa sala.
    pub fn open_listed(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.close_room(cx);
        self.switch_chat(Some(id), window, cx);
    }

    /// Traz outro projeto do workspace para o lado.
    pub fn add_beside(&mut self, path: &str, cx: &mut Context<Self>) {
        self.side.add(path);
        cx.notify();
    }

    /// Tira da sidebar um projeto trazido; nada dele é apagado.
    pub fn take_beside(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.tip_over = None;
        self.side.take_out(path);
        // a conversa aberta era dele: volta para uma do projeto principal
        let here = self.current.as_deref().and_then(|id| self.store.head(id)).is_some_and(|c| c.cwd == path);
        let theirs = self.room.open().is_some_and(|r| r.project == path);
        if (theirs || here && !self.room.on())
            && let Some(main) = self.side.project.clone()
        {
            self.open_project(&main, window, cx);
        }
        cx.notify();
    }

    /// O que esta conversa tem a dizer.
    pub fn sign(&self, id: &str) -> Option<Sign> {
        let running = self.running.contains_key(id);
        if running && self.menus.contains_key(id) {
            Some(Sign::Wait)
        } else if running {
            Some(Sign::Work)
        } else if self.side.unread.contains(id) {
            Some(Sign::Done)
        } else {
            self.services.running(id).then_some(Sign::Service)
        }
    }

    /// O mais importante entre várias.
    pub fn sign_of<'a>(&self, ids: impl Iterator<Item = &'a str>) -> Option<Sign> {
        ids.filter_map(|id| self.sign(id)).fold(None, |a, b| if a.is_none_or(|a| b > a) { Some(b) } else { a })
    }

    pub fn render_sign(&self, sign: Sign, cx: &App) -> Div {
        let d = ds(cx);
        let dot = |c: Hsla| div().size(px(7.)).rounded_full().bg(c).into_any_element();
        div().flex().flex_none().items_center().justify_center().size(px(16.)).child(match sign {
            Sign::Wait => dot(rgb(WAIT).into()),
            Sign::Done => dot(rgb(DONE).into()),
            Sign::Work => icon("spinner", 14., d.text_secondary)
                .with_animation("sign-work", ds::spin(), |i, t| i.with_transformation(Transformation::rotate(radians(t * std::f32::consts::TAU))))
                .into_any_element(),
            Sign::Service => services::dot(services::green(&d)).into_any_element(),
        })
    }

    /// Guarda o que a linha mostrava, antes de a conversa ser apagada.
    pub fn leave(&mut self, id: &str) {
        self.leaving.retain(|g| g.id != id && self.fx.smooth(&row_key(&g.id), false, ROW_MS).is_some());
        // uma vazia nem estava na lista (ou dá lugar a outra igual)
        let Some(chat) = self.store.head(id).filter(|c| !c.empty()) else { return };
        let den = self.room.all().find(|(_, pets)| pets.iter().any(|p| p.chat == id));
        let here = den.filter(|(d, _)| self.side.paths().contains(&d.project.as_str()));
        let (project, room, at) = match here {
            Some((d, pets)) => (d.project.clone(), Some(d.id.clone()), pets.iter().position(|p| p.chat == id)),
            None => (chat.cwd.clone(), None, self.loose(&chat.cwd).iter().position(|c| c.id == id)),
        };
        let gone = Leaving { id: id.into(), project, room, at: at.unwrap_or(0), agent: chat.agent.clone(), title: chat.name() };
        self.leaving.push(gone);
    }

    /// A conversa voltou: a linha que estava saindo não segura mais a dela.
    pub fn stay(&mut self, id: &str) {
        self.leaving.retain(|g| g.id != id);
    }

    /// As conversas do projeto que não estão numa sala dele.
    fn loose(&self, path: &str) -> Vec<&Chat> {
        let current = |c: &Chat| self.current.as_ref() == Some(&c.id);
        self.store
            .in_project(path)
            .into_iter()
            .filter(|c| !c.empty() || current(c))
            .filter(|c| self.room.owner(&c.id).is_none_or(|r| r.project != path))
            .collect()
    }

    fn chat_row(&self, c: &Chat, nested: bool, project: &str, cx: &mut Context<Self>) -> Row {
        let d = ds(cx);
        let on = self.current.as_deref() == Some(&c.id) && !self.room.on();
        let over = self.chat_over.as_deref() == Some(&c.id);
        let choosing = c.empty() && !c.picked;
        let t = self.fx.smooth(&row_key(&c.id), true, ROW_MS).unwrap_or(1.);
        let (open, menu, hover, gone) = (c.id.clone(), c.id.clone(), c.id.clone(), c.id.clone());
        let small = |text: String| div().flex_none().max_w(px(90.)).truncate().text_color(d.text_secondary).child(text);
        let place = self.store.project(&c.cwd).filter(|p| p.path != project).map(|p| p.name.clone());
        let call = self.in_call(&c.id);
        // numa sala em ligação, a linha é de quem está nela: o rosto, e o clique leva à sala
        let caller = call && nested;
        let logo = if caller {
            self.call_avatar(&c.id, &d).ml(px(-3.)).mr(px(-3.)).into_any_element()
        } else if choosing { icon("chat", 14., d.text_secondary).into_any_element() } else { agent_logo_side(&c.agent, on, &d) };
        let id = ElementId::Name(format!("chat-{project}-{}", c.id).into());
        let el = line(id, if nested { 39. } else { 19. }, on, &d)
            .on_click(cx.listener(move |this, _, window, cx| {
                if caller { this.open_caller(&open, window, cx) } else { this.open_listed(open.clone(), window, cx) }
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                this.open_side_menu(What::Chat(menu.clone()), true, e.position, cx)
            }))
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over {
                    this.chat_over = Some(hover.clone());
                } else if this.chat_over.as_ref() == Some(&hover) {
                    this.chat_over = None;
                }
                cx.notify();
            }))
            .child(div().flex().flex_none().w(px(16.)).justify_center().child(logo))
            .child(div().flex_1().min_w_0().truncate().child(c.name()))
            .children(place.map(small))
            .children(caller.then(|| self.ear_button(&c.id, cx)))
            .when(call && !nested, |s| s.child(icon("sound", 14., d.success)))
            .map(|row| {
                // na ligação, o lugar é do microfone: apagar ali seria um clique errado
                if over && !call {
                    row.child(
                        ds::icon_button(("delchat", 0usize), "close", true, &d)
                            .mr(px(-5.))
                            .map(|el| self.tip(el, "delchat", "Delete chat", ds::Side::Top, cx))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.delete_chat(&gone, window, cx);
                            })),
                    )
                } else {
                    row.children(self.sign(&c.id).map(|s| self.render_sign(s, cx)))
                }
            });
        Row::new(t, el)
    }

    /// Põe de volta, no lugar delas, as linhas que estão saindo.
    fn with_leaving(&self, rows: &mut Vec<Row>, project: &str, room: Option<&str>, cx: &App) {
        let d = ds(cx);
        for g in self.leaving.iter().filter(|g| g.project == project && g.room.as_deref() == room) {
            if let Some(t) = self.fx.smooth(&row_key(&g.id), false, ROW_MS) {
                let el = line(ElementId::Name(format!("gone-{}", g.id).into()), if room.is_some() { 39. } else { 19. }, false, &d)
                    .child(div().flex().flex_none().w(px(16.)).justify_center().child(agent_logo_side(&g.agent, false, &d)))
                    .child(div().flex_1().min_w_0().truncate().child(g.title.clone()));
                rows.insert(g.at.min(rows.len()), Row::new(t, el));
            }
        }
    }

    fn room_row(&self, den: &Den, pets: &[room::Pet], cx: &mut Context<Self>) -> Row {
        let d = ds(cx);
        let on = self.room.open().is_some_and(|r| r.id == den.id);
        let (id, menu) = (den.id.clone(), den.id.clone());
        let call = pets.iter().any(|p| self.voices.contains(&p.chat));
        let current = self.current.clone();
        // aberta, as conversas dela já mostram cada uma o seu
        let sign = (!self.unfolded(den, pets)).then(|| self.sign_of(pets.iter().map(|p| p.chat.as_str()))).flatten();
        let el = line(ElementId::Name(format!("room-{id}").into()), 19., on, &d)
            .on_click(cx.listener(move |this, _, window, cx| this.enter_room(&id, window, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                this.open_side_menu(What::Room(menu.clone()), true, e.position, cx)
            }))
            .child(div().flex().flex_none().w(px(16.)).justify_center().child(icon("pets", 15., d.text_secondary)))
            .child(div().min_w_0().truncate().child(den.name.clone()))
            .child(faces(pets, 12., |p| on || current.as_ref() == Some(&p.chat), &d))
            .child(div().flex_1())
            .when(call, |s| s.child(icon("sound", 14., d.success)))
            .children(sign.map(|s| self.render_sign(s, cx)));
        Row::new(1., el)
    }

    /// A sala à vista, a da conversa aberta e a da ligação.
    fn room_used(&self, den: &Den, pets: &[room::Pet]) -> bool {
        self.room.open().is_some_and(|r| r.id == den.id) || pets.iter().any(|p| self.current.as_ref() == Some(&p.chat) || self.in_call(&p.chat))
    }

    /// Embaixo de uma conversa em ligação: o agente e você.
    fn call_rows(&self, c: &Chat, cx: &mut Context<Self>) -> Vec<Row> {
        if !self.in_call(&c.id) {
            return vec![];
        }
        let d = ds(cx);
        let id = c.id.clone();
        let agent = line(ElementId::Name(format!("caller-{id}").into()), 40., false, &d)
            .on_click(cx.listener(move |this, _, window, cx| this.open_caller(&id, window, cx)))
            .child(self.call_avatar(&c.id, &d))
            .child(div().flex_1().min_w_0().truncate().child(ds::agent_name(&c.agent).to_string()))
            .child(self.ear_button(&c.id, cx));
        let you = self.call_you(&[&c.id], (40., 8.), &d).id(ElementId::Name(format!("caller-you-{}", c.id).into()));
        vec![Row::new(1., agent), Row::new(1., you)]
    }

    /// As conversas de uma sala aparecem embaixo dela se ela está em uso, ou se são poucas salas.
    fn unfolded(&self, den: &Den, pets: &[room::Pet]) -> bool {
        self.room_used(den, pets) || self.room.all().filter(|(d, _)| d.project == den.project).count() < ROOMS
    }

    /// "Show 3 more rooms" e "Show less".
    fn more_row(&self, key: String, left: usize, what: &str, cx: &mut Context<Self>) -> Row {
        let d = ds(cx);
        let open = self.side.more.contains(&key);
        let text = if open { "Show less".to_string() } else { format!("Show {left} more {what}{}", if left == 1 { "" } else { "s" }) };
        let el = line(ElementId::Name(format!("more-{key}").into()), 43., false, &d).child(text).on_click(cx.listener(move |this, _, _, cx| {
            if !this.side.more.remove(&key) {
                this.side.more.insert(key.clone());
            }
            cx.notify();
        }));
        Row::new(1., el)
    }

    /// Tudo de um projeto, e a altura que ocupa.
    fn project_rows(&self, path: &str, cx: &mut Context<Self>) -> (Vec<AnyElement>, f32) {
        let d = ds(cx);
        let mut out: Vec<AnyElement> = vec![];
        let mut tall = 0.;
        let mut push = |out: &mut Vec<AnyElement>, rows: Vec<Row>| {
            for mut r in rows {
                let under = std::mem::take(&mut r.under);
                for r in std::iter::once(r).chain(under) {
                    tall += ROW * r.t;
                    out.push(r.into_element());
                }
            }
        };
        let rooms: Vec<_> = self.room.all().filter(|(d, _)| d.project == path).collect();
        let key = format!("rooms:{path}");
        let all = self.side.more.contains(&key);
        let mut hidden = 0;
        for (i, (den, pets)) in rooms.iter().enumerate() {
            if i >= ROOMS && !all && !self.room_used(den, pets) {
                hidden += 1;
                continue;
            }
            push(&mut out, vec![self.room_row(den, pets, cx)]);
            if !self.unfolded(den, pets) {
                continue;
            }
            let mut rows: Vec<Row> =
                pets.iter().filter_map(|p| self.store.head(&p.chat)).map(|c| self.chat_row(c, true, path, cx)).collect();
            self.with_leaving(&mut rows, path, Some(&den.id), cx);
            let on: Vec<&str> = pets.iter().map(|p| p.chat.as_str()).filter(|c| self.in_call(c)).collect();
            if !on.is_empty() {
                let you = self.call_you(&on, (36., 5.), &d).id(ElementId::Name(format!("caller-you-{}", den.id).into()));
                rows.push(Row::new(1., you));
            }
            let inner: f32 = rows.iter().map(|r| ROW * r.t).sum();
            let mut group = vec![];
            push(&mut group, rows);
            if !group.is_empty() {
                out.push(
                    div()
                        .relative()
                        .flex_none()
                        .h(px(inner))
                        .children(group)
                        // a linha que liga as conversas à sala
                        .child(div().absolute().left(px(27.)).top(px(4.)).bottom(px(4.)).w(px(1.)).bg(d.meter_track))
                        .into_any_element(),
                );
            }
        }
        if hidden > 0 || (all && rooms.len() > ROOMS) {
            push(&mut out, vec![self.more_row(key, hidden, "room", cx)]);
        }
        let key = format!("chats:{path}");
        let all = self.side.more.contains(&key);
        let chats = self.loose(path);
        let many = chats.len() > CHATS + 1;
        let shown = |i: usize, c: &Chat| !many || all || i < CHATS || self.current.as_ref() == Some(&c.id) || self.in_call(&c.id);
        let left = chats.iter().enumerate().filter(|(i, c)| !shown(*i, c)).count();
        let mut rows: Vec<Row> = chats.iter().enumerate().filter(|(i, c)| shown(*i, c)).map(|(_, c)| Row { under: self.call_rows(c, cx), ..self.chat_row(c, false, path, cx) }).collect();
        self.with_leaving(&mut rows, path, None, cx);
        if many && (left > 0 || all) {
            rows.push(self.more_row(key, left, "chat", cx));
        }
        let gap = !rooms.is_empty() && !rows.is_empty();
        if gap {
            out.push(div().flex_none().h(px(GAP)).into_any_element());
        }
        push(&mut out, rows);
        (out, tall + if gap { GAP } else { 0. })
    }

    /// "New room" e "New chat" de um projeto.
    fn new_buttons(&self, path: &str, name: &str, cx: &mut Context<Self>) -> [Stateful<Div>; 2] {
        let d = ds(cx);
        let (p1, p2) = (path.to_string(), path.to_string());
        let id = |what: &str| format!("{what}-{path}");
        let name = ds::cut(name, 24);
        let room = small_button(ElementId::Name(id("newroom").into()), "petsplus", &d).on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.tip_over = None;
            this.new_room(&p1, None, window, cx)
        }));
        let chat = small_button(ElementId::Name(id("newchat").into()), "chatplus", &d).on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.side.show(&p2);
            this.new_chat(&p2, window, cx)
        }));
        [
            self.tip(room, &id("newroom"), format!("New room in {name}"), ds::Side::Top, cx),
            self.tip(chat, &id("newchat"), format!("New chat in {name}"), ds::Side::Top, cx),
        ]
    }

    /// Um dos projetos da sidebar, quando há mais de um: o nome, que abre e fecha, e o que tem dentro.
    fn render_project(&self, p: &Project, main: bool, cx: &mut Context<Self>) -> Div {
        let d = ds(cx);
        let path = p.path.clone();
        let open = !self.side.saved.shut.contains(&path);
        let size = self.fx.slide(&format!("project-{path}"), open);
        let fade = self.fx.show(&format!("project-fade-{path}"), open, if open { 260 } else { 130 }).unwrap_or(0.);
        let turn = std::f32::consts::FRAC_PI_2 * size.unwrap_or(0.);
        let group = SharedString::from(format!("project-head-{path}"));
        let chats: Vec<&str> = self.store.in_project(&path).into_iter().map(|c| c.id.as_str()).collect();
        let current = self.current.as_deref().is_some_and(|c| chats.contains(&c));
        let sign = (!open).then(|| self.sign_of(chats.into_iter())).flatten();
        let hover = d.hover;
        let (p1, p2, p3) = (path.clone(), path.clone(), path.clone());
        let out = (!main).then(|| {
            let id = format!("takeout-{path}");
            let el = small_button(ElementId::Name(id.clone().into()), "close", &d).on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.take_beside(&p1, window, cx)
            }));
            self.tip(el, &id, "Take out of the sidebar", ds::Side::Bottom, cx)
        });
        let head = div()
            .id(ElementId::Name(format!("project-{path}").into()))
            .group(group.clone())
            .relative()
            .h_flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .mt(px(6.))
            .pl(px(8.))
            .pr(px(10.))
            .rounded(px(10.))
            .cursor_pointer()
            // recolhido com a conversa aberta dentro: marca o projeto no lugar dela
            .when(!open && current, |s| s.bg(hover))
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.side.toggle(&p2);
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                this.open_side_menu(What::Project(p3.clone()), true, e.position, cx)
            }))
            .child(icon("caret", 12., d.icon_default).with_transformation(Transformation::rotate(radians(turn))))
            .child(div().flex_1().min_w_0().truncate().text_size(px(14.)).line_height(px(20.)).text_color(d.text_primary).child(p.name.clone()))
            .children(sign.map(|s| self.render_sign(s, cx).group_hover(group.clone(), |s| s.opacity(0.))))
            .child(
                div()
                    .absolute()
                    .right(px(4.))
                    .top(px(3.))
                    .h_flex()
                    .gap(px(2.))
                    .rounded(px(8.))
                    .bg(d.hover)
                    .opacity(0.)
                    .group_hover(group, |s| s.opacity(1.))
                    .children(out)
                    .children(self.new_buttons(&path, &p.name, cx)),
            );
        let body = size.map(|t| {
            let (rows, tall) = self.project_rows(&path, cx);
            div().v_flex().flex_none().overflow_hidden().opacity(fade).when(t < 1., |s| s.h(px(tall * t))).children(rows)
        });
        div().v_flex().flex_none().child(head).children(body)
    }

    pub fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        let projects = self.side_projects();
        let Some(main) = projects.first().copied() else { return div().into_any_element() };
        let mut list = div().id("chatlist").v_flex().flex_1().min_h_0().overflow_y_scroll();
        let mut title = None;
        if projects.len() == 1 {
            list = list.children(self.project_rows(&main.path, cx).0);
            title = Some(
                div()
                    .h_flex()
                    .flex_none()
                    .items_center()
                    .h(px(26.))
                    .mt(px(12.))
                    .mb(px(4.))
                    .pl(px(8.))
                    .pr(px(4.))
                    .gap(px(2.))
                    .child(div().flex_1().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child("Chats"))
                    .children(self.new_buttons(&main.path, &main.name, cx)),
            );
        } else {
            for (i, p) in projects.iter().enumerate() {
                list = list.child(self.render_project(p, i == 0, cx));
            }
        }
        div()
            .v_flex()
            .flex_none()
            .w(px(264.))
            .h_full()
            .p(px(8.))
            .bg(d.surface_side)
            .window_bottom_left()
            .shadow(d.shadow_surface())
            .child(self.render_switcher(main, cx))
            .children(title)
            .child(list)
            .child(self.render_side_add(main, cx))
            .children(self.render_calling(cx))
            .into_any_element()
    }

    /// O alto da sidebar: volta para os projetos, e o nome troca de projeto.
    fn render_switcher(&self, main: &Project, cx: &mut Context<Self>) -> Div {
        let d = ds(cx);
        let open = self.popup == Popup::Switcher;
        let hover = d.hover;
        let path = main.path.clone();
        let name = div()
            .id("switcher")
            .h_flex()
            .items_center()
            .gap(px(8.))
            .min_w_0()
            .h(px(28.))
            .px(px(8.))
            .rounded(px(8.))
            .when(open, |s| s.bg(hover))
            .hover(move |s| s.bg(hover))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.popup = if this.popup == Popup::Switcher { Popup::None } else { Popup::Switcher };
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                this.open_side_menu(What::Project(path.clone()), true, e.position, cx)
            }))
            .child(picture::project(main, 18.))
            .child(div().min_w_0().truncate().text_size(px(14.)).line_height(px(20.)).text_color(d.text_primary).child(main.name.clone()))
            .child(icon("updown", 14., d.icon_default));
        let back = ds::icon_button_quiet("allprojects", "back", &d)
            .map(|el| self.tip(el, "allprojects", "All projects", ds::Side::Bottom, cx))
            .on_click(cx.listener(|this, _, window, cx| this.show_projects(window, cx)));
        let hide = ds::icon_button_quiet("hideside", "sidebar", &d)
            .map(|el| self.tip(el, "hideside", "Hide sidebar", ds::Side::Bottom, cx))
            .on_click(cx.listener(|this, _, _, cx| {
                this.side_shut = true;
                cx.notify();
            }));
        let mut wrap = div()
            .relative()
            .h_flex()
            .flex_none()
            .items_center()
            .h(px(40.))
            .mt(px(8.))
            .child(back)
            .child(div().h_flex().flex_1().min_w_0().child(name))
            .child(hide);
        if let Some(t) = self.fx.show("switcher", open, 130) {
            let _shade = ds::faded(t);
            let ws = self.store.workspace(&main.workspace);
            let mut items = div().id("switcher-list").v_flex().max_h(px(320.)).overflow_y_scroll();
            for (i, p) in self.store.projects_in(&main.workspace).into_iter().enumerate() {
                let path = p.path.clone();
                items = items.child(
                    crate::menu_item(("switch", i), &d)
                        .flex_none()
                        .child(picture::project(p, 16.))
                        .child(div().flex_1().min_w_0().truncate().child(p.name.clone()))
                        .when(p.path == main.path, |s| s.child(icon("check", 16., d.icon_default)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.popup = Popup::None;
                            this.open_project(&path, window, cx);
                        })),
                );
            }
            let list = self
                .side_list(&d)
                .top(px(40. + 4. * t))
                .opacity(t)
                .child(items)
                .child(menu::rule(&d))
                .child(crate::menu_item("switch-new", &d).child(icon("folderplus", 16., d.icon_default)).child("New project").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.popup = Popup::None;
                        this.new_project(false, window, cx)
                    },
                )))
                .child(
                    crate::menu_item("switch-projects", &d)
                        .child(icon("list", 16., d.icon_default))
                        .child(div().flex_1().min_w_0().truncate().child(format!("All projects in {}", ws.map_or("", |w| &w.name))))
                        .child(crate::kbd("Ctrl+G", &d))
                        .on_click(cx.listener(|this, _, window, cx| this.show_projects(window, cx))),
                );
            wrap = wrap.child(deferred(list).with_priority(1));
        }
        wrap
    }

    /// Um menu da largura da sidebar.
    fn side_list(&self, d: &ds::Ds) -> Div {
        div().absolute().left_0().right_0().p(px(6.)).rounded(px(14.)).bg(d.surface_raised).shadow(d.shadow_menu()).occlude()
    }

    /// O pé: trazer outro projeto do mesmo workspace para o lado.
    fn render_side_add(&self, main: &Project, cx: &mut Context<Self>) -> Div {
        let d = ds(cx);
        let open = self.popup == Popup::SideAdd;
        let hover = d.hover;
        let btn = line("side-add", 8., false, &d)
            .when(open, |s| s.bg(hover))
            .child(icon("folderplus", 15., d.text_secondary))
            .child("Add project")
            .on_click(cx.listener(|this, _, _, cx| {
                this.popup = if this.popup == Popup::SideAdd { Popup::None } else { Popup::SideAdd };
                cx.notify();
            }));
        let mut wrap = div().relative().flex_none().mt(px(8.)).child(btn);
        if let Some(t) = self.fx.show("side-add", open, 130) {
            let _shade = ds::faded(t);
            let here = self.side.paths();
            let free: Vec<&Project> = self.store.projects_in(&main.workspace).into_iter().filter(|p| !here.contains(&p.path.as_str())).collect();
            let mut items = div().id("side-add-list").v_flex().max_h(px(320.)).overflow_y_scroll();
            let none = free.is_empty();
            let stats = self.store.chat_stats();
            for (i, p) in free.into_iter().enumerate() {
                let path = p.path.clone();
                let n = stats.get(p.path.as_str()).map_or(0, |s| s.0);
                items = items.child(
                    crate::menu_item(("side-add", i), &d)
                        .flex_none()
                        .child(icon("folder", 16., d.icon_default))
                        .child(div().flex_1().min_w_0().truncate().child(p.name.clone()))
                        .child(menu::note(crate::workspaces::count(n, "chat"), &d))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.popup == Popup::SideAdd {
                                this.popup = Popup::None;
                                this.add_beside(&path, cx);
                            }
                        })),
                );
            }
            let list = self
                .side_list(&d)
                .bottom(px(40. - 4. * (1. - t)))
                .opacity(t)
                .when(!none, |s| {
                    s.child(menu::note(format!("Work next to {}", main.name), &d).truncate().px(px(8.)).pt(px(4.)).pb(px(4.))).child(items).child(menu::rule(&d))
                })
                .child(crate::menu_item("side-add-new", &d).child(icon("folderplus", 16., d.icon_default)).child("New project").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.popup = Popup::None;
                        this.new_project(true, window, cx)
                    },
                )));
            wrap = wrap.child(deferred(list).with_priority(1));
        }
        wrap
    }

    /// `ChatRail`: com a sidebar recolhida, a pílula com as salas, as conversas e "New chat".
    pub fn render_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        let Some(path) = self.side.project.clone() else { return div().into_any_element() };
        let hover = d.hover;
        let round = |id: ElementId, on: bool| {
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(32.))
                .rounded(px(16.))
                .cursor_pointer()
                .when(on, |s| s.bg(if d.dark { hover } else { d.meter_track }))
                .when(!on, |s| s.hover(move |s| s.bg(hover)))
        };
        let mut list = div().id("rail-list").v_flex().gap(px(2.)).max_h(px(408.)).rounded(px(16.)).overflow_y_scroll();
        let paths: Vec<String> = self.side.paths().into_iter().map(String::from).collect();
        for (i, (den, _)) in self.room.all().filter(|(r, _)| paths.contains(&r.project)).enumerate() {
            let id = den.id.clone();
            list = list.child(
                round(("rail-room", i).into(), false)
                    .child(icon("pets", 16., d.icon_default))
                    .map(|el| self.tip(el, &format!("rail-{id}"), ds::cut(&den.name, 40), ds::Side::Right, cx))
                    .on_click(cx.listener(move |this, _, window, cx| this.enter_room(&id, window, cx))),
            );
        }
        for (i, c) in paths.iter().flat_map(|p| self.store.in_project(p)).enumerate() {
            let current = self.current.as_deref() == Some(c.id.as_str());
            if c.empty() && !current {
                continue;
            }
            let title = ds::cut(&c.name(), 40);
            let tip = if self.running.contains_key(&c.id) { format!("{title} (Working)") } else { title };
            let id = c.id.clone();
            let glyph = if c.empty() && !c.picked {
                icon("chat", 16., d.icon_default).into_any_element()
            } else {
                ds::agent_logo(&c.agent, true, &d)
            };
            list = list.child(
                round(("rail-chat", i).into(), current)
                    .child(glyph)
                    .map(|el| self.tip(el, &format!("rail-{id}"), tip, ds::Side::Right, cx))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_listed(id.clone(), window, cx))),
            );
        }
        div()
            .absolute()
            .left(px(14.))
            .top_0()
            .bottom_0()
            .flex()
            .items_center()
            .child(
                div()
                    .v_flex()
                    .items_center()
                    .w(px(44.))
                    .p(px(6.))
                    .rounded(px(22.))
                    .bg(d.surface_raised)
                    .shadow(d.shadow_surface())
                    .child(list)
                    .child(div().w(px(16.)).h(px(1.)).my(px(6.)).bg(d.meter_track))
                    .child(
                        round("railnew".into(), false)
                            .child(icon("plus", 16., d.icon_default))
                            .map(|el| self.tip(el, "railnew", "New chat", ds::Side::Right, cx))
                            .on_click(cx.listener(move |this, _, window, cx| this.new_chat(&path, window, cx))),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Side, Sign, gray};

    #[test]
    fn the_most_urgent_sign_wins() {
        assert!(Sign::Wait > Sign::Done && Sign::Done > Sign::Work && Sign::Work > Sign::Service);
        assert_eq!((gray(0xffffff, true), gray(0x000000, false)), (0xa5a5a5, 0));
    }

    #[test]
    fn the_open_project_comes_first_and_once() {
        let mut side = Side::default();
        side.saved.beside.insert("/a".into(), vec!["/b".into(), "/a".into(), "/c".into()]);
        assert!(side.paths().is_empty());
        side.project = Some("/a".into());
        assert_eq!(side.paths(), ["/a", "/b", "/c"]);
        side.project = Some("/b".into());
        assert_eq!(side.paths(), ["/b"]);
    }
}
