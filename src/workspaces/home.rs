//! A lateral com os workspaces e a busca, e o que aparece ao lado dela: os projetos do workspace
//! escolhido (`projects`), o que foi usado por último em todos ou o que a busca achou.
use super::*;
use std::collections::HashMap;
use crate::room::porch;
use crate::ds::WindowCorners;
use crate::sidebar::menu::What;
use crate::sidebar::{Sign, line, small_button};
use crate::store::Project;
use gpui_kit::component::input::{InputEvent, InputState};

/// Quantas conversas e salas a tela oferece sem busca, e com ela.
const RECENT: usize = 20;
const FOUND: usize = 30;
/// Largura das colunas da direita.
const PLACE: f32 = 220.;
const USED: f32 = 76.;
/// A lateral, da largura da de um projeto, e a margem e a largura maior da página.
const SIDE: f32 = 264.;
const EDGE: f32 = 40.;
const PAGE: f32 = 1040.;
/// Quantas carinhas cabem na linha de um workspace.
const FACES: usize = 3;

/// Uma conversa ou uma sala.
pub(super) enum Recent<'a> {
    Chat(&'a Chat),
    Room(&'a crate::room::Den, &'a [crate::room::Pet]),
}

pub(super) struct Used<'a> {
    pub at: f64,
    workspace: &'a str,
    project: &'a str,
    pub what: Recent<'a>,
}

impl Used<'_> {
    pub fn id(&self) -> &str {
        match self.what {
            Recent::Chat(c) => &c.id,
            Recent::Room(den, _) => &den.id,
        }
    }
}

/// A inserção depois dos empates preserva a ordem original, com as salas antes dos chats.
fn offer<'a>(list: &mut Vec<Used<'a>>, item: Used<'a>, limit: usize) {
    let pos = list.partition_point(|old| !old.at.total_cmp(&item.at).is_lt());
    if pos < limit {
        if list.len() == limit {
            list.pop();
        }
        list.insert(pos, item);
    }
}

#[derive(Default)]
pub(super) struct CardItems<'a> {
    pub recent: Vec<Used<'a>>,
    pub chats: Vec<&'a Chat>,
    pub pets: Vec<&'a crate::room::Pet>,
}

pub(super) fn card_items<'a>(
    store: &'a Store,
    rooms: impl Iterator<Item = (&'a crate::room::Den, &'a [crate::room::Pet])>,
    workspace: &'a Workspace,
    limit: usize,
) -> HashMap<&'a str, CardItems<'a>> {
    let mut cards: HashMap<_, _> = store.projects.iter().filter(|p| p.workspace == workspace.id)
        .map(|p| (p.path.as_str(), (p.name.as_str(), CardItems::default()))).collect();
    let mut rooms = rooms.peekable();
    let times = chat_times(store, rooms.peek().is_some());
    for (den, pets) in rooms {
        let Some((project, card)) = cards.get_mut(den.project.as_str()) else { continue };
        card.pets.extend(pets);
        if let Some(at) = room_time(&times, pets) {
            offer(&mut card.recent, Used { at, workspace: &workspace.name, project, what: Recent::Room(den, pets) }, limit);
        }
    }
    for c in store.chats.iter().filter(|c| !c.empty()) {
        let Some((project, card)) = cards.get_mut(c.cwd.as_str()) else { continue };
        card.chats.push(c);
        offer(&mut card.recent, Used { at: c.updated, workspace: &workspace.name, project, what: Recent::Chat(c) }, limit);
    }
    cards.into_iter().map(|(path, (_, card))| (path, card)).collect()
}

fn chat_times(store: &Store, needed: bool) -> HashMap<&str, f64> {
    if !needed {
        return HashMap::new();
    }
    store.chats.iter().filter(|c| !c.empty()).map(|c| (c.id.as_str(), c.updated)).collect()
}

fn room_time(times: &HashMap<&str, f64>, pets: &[crate::room::Pet]) -> Option<f64> {
    pets.iter().filter_map(|p| times.get(p.chat.as_str()).copied()).reduce(f64::max)
}

fn recent<'a>(store: &'a Store, rooms: impl Iterator<Item = (&'a crate::room::Den, &'a [crate::room::Pet])>, text: &str) -> Vec<Used<'a>> {
    let limit = if text.is_empty() { RECENT } else { FOUND };
    let mut all = Vec::with_capacity(limit);
    let workspaces: HashMap<_, _> = store.workspaces.iter().map(|w| (w.id.as_str(), w.name.as_str())).collect();
    let projects: HashMap<_, _> = store.projects.iter().filter_map(|p| {
        Some((p.path.as_str(), (*workspaces.get(p.workspace.as_str())?, p.name.as_str())))
    }).collect();
    let mut add = |at, path: &str, what| {
        if let Some(&(workspace, project)) = projects.get(path) {
            offer(&mut all, Used { at, workspace, project, what }, limit);
        }
    };
    let mut rooms = rooms.peekable();
    let times = chat_times(store, rooms.peek().is_some());
    for (den, pets) in rooms {
        if has(&den.name, text) && let Some(at) = room_time(&times, pets) {
            add(at, &den.project, Recent::Room(den, pets));
        }
    }
    for c in &store.chats {
        if !c.empty() && (text.is_empty() || has(&c.name(), text)) {
            add(c.updated, &c.cwd, Recent::Chat(c));
        }
    }
    all
}

/// `text` já vem em minúsculas.
fn has(name: &str, text: &str) -> bool {
    text.is_empty() || name.to_lowercase().contains(text)
}

/// O que a busca achou, na ordem.
struct Found<'a> {
    cards: Vec<Card<'a>>,
    projects: Vec<&'a Project>,
    recent: Vec<Used<'a>>,
}

impl<'a> Found<'a> {
    fn new(store: &'a Store, rooms: impl Iterator<Item = (&'a crate::room::Den, &'a [crate::room::Pet])>, text: &str) -> Self {
        let mut cards = cards(store);
        cards.retain(|c| has(&c.workspace.name, text));
        let projects = store.projects.iter().filter(|p| has(&p.name, text) || has(p.path.rsplit('/').next().unwrap_or_default(), text)).collect();
        Self { cards, projects, recent: recent(store, rooms, text) }
    }

    /// As linhas como estão na tela; vazia é o título de cada parte.
    fn lines(&self) -> Vec<Vec<String>> {
        let cards: Vec<String> = self.cards.iter().map(|c| c.workspace.id.clone()).collect();
        let projects: Vec<String> = self.projects.iter().map(|p| project_row(&p.path)).collect();
        let recent: Vec<String> = self.recent.iter().map(|r| r.id().into()).collect();
        let mut lines = vec![];
        for part in [cards, projects, recent].into_iter().filter(|p| !p.is_empty()) {
            lines.push(vec![]);
            lines.extend(part.into_iter().map(|id| vec![id]));
        }
        lines
    }
}

/// A linha e a coluna seguintes para esta seta, pulando os títulos.
fn step(lines: &[Vec<String>], (y, x): (usize, usize), key: &str) -> (usize, usize) {
    let near = |mut rows: Box<dyn Iterator<Item = usize>>| rows.find(|i| !lines[*i].is_empty());
    match key {
        "left" => (y, x.saturating_sub(1)),
        "right" => (y, (x + 1).min(lines[y].len() - 1)),
        _ => {
            let to = if key == "up" { near(Box::new((0..y).rev())) } else { near(Box::new(y + 1..lines.len())) };
            to.map_or((y, x), |i| (i, x.min(lines[i].len() - 1)))
        }
    }
}

/// O nome da linha de um projeto: um workspace antigo tem a pasta como id, igual à do projeto dele.
pub(super) fn project_row(path: &str) -> String {
    format!("project {path}")
}

fn row(id: impl Into<ElementId>, on: bool, d: &ds::Ds) -> Stateful<Div> {
    let hover = d.hover;
    div()
        .id(id)
        .h_flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .h(px(40.))
        .px(px(10.))
        .mx(px(-10.))
        .rounded(px(10.))
        .when(on, |s| s.bg(d.hover))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
}

pub(super) fn name(text: String, d: &ds::Ds) -> Div {
    div().min_w_0().truncate().text_size(px(14.)).line_height(px(20.)).text_color(d.text_primary).child(text)
}

fn small(width: f32, text: impl Into<SharedString>, d: &ds::Ds) -> Div {
    div().flex_none().w(px(width)).truncate().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(text.into())
}

/// O título de cada parte.
fn title(text: &'static str, first: bool, d: &ds::Ds) -> Div {
    div()
        .flex_none()
        .when(!first, |s| s.mt(px(28.)))
        .mb(px(6.))
        .text_size(px(14.))
        .line_height(px(20.))
        .text_color(d.text_secondary)
        .child(text)
}

/// A página ao lado da lista.
pub(crate) fn page() -> Div {
    div().v_flex().size_full().max_w(px(PAGE)).mx_auto().px(px(EDGE)).pt(px(34.)).pb(px(24.))
}

/// O nome grande no alto da página.
pub(crate) fn headline(text: String, d: &ds::Ds) -> Div {
    div().min_w_0().truncate().text_size(px(24.)).line_height(px(32.)).font_weight(FontWeight::MEDIUM).text_color(d.text_primary).child(text)
}

impl MelvenApp {
    /// A tela dos workspaces é a que está à vista, sem nada por cima.
    fn at_home(&self) -> bool {
        self.current.is_none()
            && self.side.project.is_none()
            && self.popup == crate::Popup::None
            && self.home.form.is_none()
            && self.home.confirm.is_none()
            && !self.overview.making()
    }

    /// O cursor está no campo de busca.
    pub(crate) fn searching(&self, window: &Window, cx: &App) -> bool {
        self.home.search.as_ref().is_some_and(|(i, _)| i.read(cx).focus_handle(cx).is_focused(window))
    }

    fn home_text(&self, cx: &App) -> String {
        self.home.search.as_ref().map(|(i, _)| i.read(cx).value().trim().to_lowercase()).unwrap_or_default()
    }

    /// Apaga o que se procurava.
    pub(super) fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((input, _)) = &self.home.search
            && !input.read(cx).value().is_empty()
        {
            input.clone().update(cx, |s, cx| s.set_value("", window, cx));
        }
    }

    /// O que está à vista ao lado da lista, por linhas, para as setas andarem.
    fn home_lines(&self, cx: &App) -> Vec<Vec<String>> {
        let text = self.home_text(cx);
        if !text.is_empty() {
            return Found::new(&self.store, self.room.all(), &text).lines();
        }
        if self.workspace.is_some() {
            let ids: Vec<String> = self.project_cards().iter().map(|c| project_row(&c.project.path)).collect();
            return ids.chunks(self.home.cols.get()).map(|c| c.to_vec()).collect();
        }
        if self.overview.shown {
            return vec![];
        }
        recent(&self.store, self.room.all(), "").iter().map(|r| vec![r.id().into()]).collect()
    }

    /// Ctrl+K leva à busca; com o cursor nela, as setas andam pela lista.
    pub(super) fn home_key(&mut self, stroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.at_home() {
            return false;
        }
        let (key, mods) = (stroke.key.as_str(), stroke.modifiers);
        if key == "k" && mods.control && !mods.alt && !mods.shift {
            if let Some((input, _)) = &self.home.search {
                input.clone().update(cx, |s, cx| s.focus(window, cx));
            }
            return true;
        }
        if matches!(key, "up" | "down") && !mods.modified() && self.searching(window, cx) {
            self.home_step(key, cx);
            return true;
        }
        false
    }

    /// Anda com as setas pelos cartões e pelas linhas.
    pub(super) fn home_step(&mut self, key: &str, cx: &mut Context<Self>) {
        let lines = self.home_lines(cx);
        let at = lines.iter().enumerate().find_map(|(y, l)| Some((y, l.iter().position(|id| Some(id) == self.home.selected.as_ref())?)));
        let (y, x) = match at {
            // a primeira seta só mostra onde se está
            Some(at) if !self.home.kbd => at,
            Some(at) => step(&lines, at, key),
            None => (lines.iter().position(|l| !l.is_empty()).unwrap_or(0), 0),
        };
        let Some(id) = lines.get(y).and_then(|l| l.get(x)) else { return };
        self.home.selected = Some(id.clone());
        self.home.kbd = true;
        self.home.scroll.scroll_to_item(y);
        cx.notify();
    }

    /// Abre a linha: um workspace, um projeto, uma sala ou uma conversa.
    pub(super) fn open_row(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = id.strip_prefix("project ") {
            self.open_project(path, window, cx);
        } else if self.store.workspace(id).is_some() {
            self.open_workspace(id, window, cx);
        } else if self.room.all().any(|(den, _)| den.id == id) {
            self.enter_room(id, window, cx);
        } else {
            self.open_recent(id, window, cx);
        }
    }

    fn make_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.home.search.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let typing = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, _, cx| {
            if matches!(e, InputEvent::Change) {
                // o Enter abre a primeira que combina
                let text = this.home_text(cx);
                this.home.selected = this.home_lines(cx).into_iter().flatten().next();
                this.home.kbd = !text.is_empty();
                this.home.scroll.scroll_to_item(0);
                cx.notify();
            }
        });
        self.home.search = Some((input, typing));
        self.home.kbd = false;
        cx.notify();
    }

    pub fn render_home(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.home.search.is_none() {
            // o campo só é criado fora do desenho
            cx.defer_in(window, |this, window, cx| this.make_search(window, cx));
        }
        if self.store.workspaces.is_empty() {
            return div().id("home").relative().flex_1().min_h_0().child(welcome(self, cx)).into_any_element();
        }
        let text = self.home_text(cx);
        let width = (ds::inside(window).0 - SIDE).min(PAGE) - 2. * EDGE;
        let main = if !text.is_empty() {
            self.render_found(&text, cx)
        } else if self.workspace.is_some() {
            self.render_projects(width, window, cx)
        } else if self.overview.shown {
            self.render_overview(width, window, cx)
        } else {
            self.render_recent(cx)
        };
        div()
            .id("home")
            .relative()
            .h_flex()
            .flex_1()
            .min_h_0()
            .child(self.render_workspaces(&text, window, cx))
            .child(div().flex_1().min_w_0().h_full().child(main))
            .into_any_element()
    }

    /// A lateral: a busca, os recentes e os workspaces.
    fn render_workspaces(&self, text: &str, window: &Window, cx: &mut Context<Self>) -> Div {
        let d = ds(cx);
        let search = self.home.search.as_ref().map(|(input, _)| {
            div()
                .relative()
                .child(ds::field_box("home", input, window, cx).pl(px(34.)).pr(px(if text.is_empty() { 58. } else { 12. })))
                .child(div().absolute().left(px(11.)).top(px(9.)).child(icon("search", 14., d.text_secondary)))
                .when(text.is_empty(), |s| {
                    s.child(
                        div()
                            .absolute()
                            .right(px(6.))
                            .top(px(6.))
                            .h(px(20.))
                            .px(px(6.))
                            .rounded(px(6.))
                            .bg(d.surface_muted)
                            .text_size(px(11.))
                            .line_height(px(20.))
                            .text_color(d.text_secondary)
                            .child("Ctrl K"),
                    )
                })
        });
        let item = |id: ElementId, on: bool| {
            line(id, 10., on, &d).flex_none().h(px(36.)).text_size(px(14.)).line_height(px(20.)).text_color(d.text_primary)
        };
        // com a busca à vista, nenhum está aberto
        let here = |id: Option<&str>| text.is_empty() && self.workspace.as_deref() == id;
        let overview = item("home-overview".into(), here(None) && self.overview.shown)
            .child(icon("dash", 16., d.icon_default))
            .child("Overview")
            .child(ds::chip("Beta"))
            .on_click(cx.listener(|this, _, window, cx| this.show_overview(window, cx)));
        let recent = item("home-recent".into(), here(None) && !self.overview.shown)
            .child(icon("chat", 16., d.icon_default))
            .child("Recent")
            .on_click(cx.listener(|this, _, window, cx| this.show_home(window, cx)));
        let new = small_button("new-ws".into(), "plus", &d).on_click(cx.listener(|this, _, window, cx| {
            this.tip_over = None;
            this.new_workspace(window, cx)
        }));
        let mut list = div().id("workspaces").v_flex().flex_1().min_h_0().gap(px(2.)).overflow_y_scroll();
        // na ordem em que foram criados: a lista não muda de lugar com o uso
        let mut all: Vec<&Workspace> = self.store.workspaces.iter().collect();
        all.sort_by(|a, b| a.added.total_cmp(&b.added));
        let mut owners = HashMap::new();
        for p in &self.store.projects {
            owners.entry(p.path.as_str()).or_insert(p.workspace.as_str());
        }
        let mut by_workspace = HashMap::<_, Vec<_>>::new();
        for chat in &self.store.chats {
            if let Some(&id) = owners.get(chat.cwd.as_str()) {
                by_workspace.entry(id).or_default().push(chat);
            }
        }
        let mut pets_by_workspace = HashMap::<_, Vec<_>>::new();
        for (room, pets) in self.room.all() {
            if let Some(&id) = owners.get(room.project.as_str()) {
                pets_by_workspace.entry(id).or_default().extend(pets.iter());
            }
        }
        for (i, ws) in all.into_iter().enumerate() {
            let chats = by_workspace.remove(ws.id.as_str()).unwrap_or_default();
            let sign = self.sign_of(chats.iter().map(|c| c.id.as_str()));
            let members = pets_by_workspace.remove(ws.id.as_str()).unwrap_or_default();
            let guests = self.guests_from(chats.into_iter().filter(|c| !c.empty()), members.into_iter());
            let pets: Vec<_> = guests.0.into_iter().take(FACES).map(|g| g.pet).collect();
            let what = What::Workspace(ws.id.clone());
            let open = self.popup == crate::Popup::SideMenu && self.side.menu.as_ref().is_some_and(|m| m.is_on(&what));
            let group = SharedString::from(format!("ws-{i}"));
            let (id, w1, w2) = (ws.id.clone(), what.clone(), what);
            list = list.child(
                item(("workspace", i).into(), here(Some(&ws.id)))
                    .group(group.clone())
                    .on_click(cx.listener(move |this, _, window, cx| this.open_workspace(&id, window, cx)))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        this.open_side_menu(w1.clone(), true, e.position, cx)
                    }))
                    .child(div().min_w_0().truncate().child(ws.name.clone()))
                    .children(sign.map(|s| self.render_sign(s, cx)))
                    .child(div().flex_1())
                    .child(
                        crate::sidebar::faces(&pets, 16., |_| true, &d)
                            .when(open, |s| s.opacity(0.))
                            .group_hover(group.clone(), |s| s.opacity(0.)),
                    )
                    .child(
                        div()
                            .absolute()
                            .right(px(5.))
                            .top(px(5.))
                            .when(!open, |s| s.opacity(0.).group_hover(group, |s| s.opacity(1.)))
                            .child(small_button(("ws-menu", i).into(), "dots", &d).on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                                this.open_side_menu(w2.clone(), true, e.position() + point(px(-12.), px(12.)), cx)
                            }))),
                    ),
            );
        }
        div()
            .v_flex()
            .flex_none()
            .w(px(SIDE))
            .h_full()
            .p(px(8.))
            .bg(d.surface_side)
            .window_bottom_left()
            .shadow(d.shadow_surface())
            .child(div().flex_none().h(px(32.)).mt(px(4.)).mb(px(8.)).children(search))
            .child(overview)
            .child(recent.mt(px(2.)))
            .child(
                div()
                    .h_flex()
                    .flex_none()
                    .items_center()
                    .h(px(26.))
                    .mt(px(14.))
                    .mb(px(4.))
                    .pl(px(10.))
                    .pr(px(5.))
                    .child(div().flex_1().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child("Workspaces"))
                    .child(self.tip(new, "new-ws", "New workspace", ds::Side::Bottom, cx)),
            )
            .child(list)
            .children(self.render_calling(cx))
    }

    /// O que foi usado por último, de todos os workspaces.
    fn render_recent(&self, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        let used = recent(&self.store, self.room.all(), "");
        let mut items: Vec<AnyElement> = used.iter().enumerate().map(|(i, used)| self.recent_row(i, used, cx).into_any_element()).collect();
        if items.is_empty() {
            items.push(crate::sidebar::menu::note("The chats and rooms you use show up here.", &d).text_size(px(14.)).into_any_element());
        }
        let news = self.news(|p| self.store.project(p).is_some()).unwrap_or("Pick up where you left off".into());
        page()
            .gap(px(18.))
            .child(
                div()
                    .v_flex()
                    .flex_none()
                    .child(headline(format!("{}, {}", ds::greeting(now()), self.name), &d))
                    .child(div().truncate().text_size(px(13.)).line_height(px(20.)).text_color(d.text_secondary).child(news)),
            )
            .child(self.home_list(items))
            .into_any_element()
    }

    fn render_found(&self, text: &str, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        let found = Found::new(&self.store, self.room.all(), text);
        let mut items: Vec<AnyElement> = vec![];
        if !found.cards.is_empty() {
            items.push(title("Workspaces", true, &d).into_any_element());
            for (i, card) in found.cards.iter().enumerate() {
                let id = card.workspace.id.clone();
                items.push(
                    row(("found-ws", i), self.lit(&id), &d)
                        .on_click(cx.listener(move |this, _, window, cx| this.open_workspace(&id, window, cx)))
                        .child(mark(icon("grid", 16., d.icon_default).into_any_element()))
                        .child(name(card.workspace.name.clone(), &d).flex_1())
                        .child(small(PLACE, count(card.projects, "project"), &d))
                        .child(small(USED, ago(card.last, now()), &d).text_right())
                        .into_any_element(),
                );
            }
        }
        if !found.projects.is_empty() {
            items.push(title("Projects", items.is_empty(), &d).into_any_element());
            for (i, p) in found.projects.iter().enumerate() {
                let path = p.path.clone();
                let ws = self.store.workspace(&p.workspace).map(|w| w.name.clone()).unwrap_or_default();
                items.push(
                    row(("found-project", i), self.lit(&project_row(&p.path)), &d)
                        .on_click(cx.listener(move |this, _, window, cx| this.open_project(&path, window, cx)))
                        .child(mark(crate::picture::project(p, 18.).into_any_element()))
                        .child(name(p.name.clone(), &d).flex_1())
                        .child(small(PLACE, ws, &d))
                        .child(div().flex_none().w(px(USED)))
                        .into_any_element(),
                );
            }
        }
        if !found.recent.is_empty() {
            items.push(title("Chats and rooms", items.is_empty(), &d).into_any_element());
            for (i, used) in found.recent.iter().enumerate() {
                items.push(self.recent_row(i, used, cx).into_any_element());
            }
        }
        if items.is_empty() {
            items.push(crate::sidebar::menu::note("Nothing with this name", &d).text_size(px(14.)).into_any_element());
        }
        page().child(self.home_list(items)).into_any_element()
    }

    fn home_list(&self, items: Vec<AnyElement>) -> Stateful<Div> {
        div()
            .id("home-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.home.scroll)
            .v_flex()
            // folga para o realce das linhas
            .px(px(12.))
            .mx(px(-12.))
            .children(items)
    }

    /// A linha escolhida pelo teclado.
    pub(super) fn lit(&self, id: &str) -> bool {
        self.home.kbd && self.home.selected.as_deref() == Some(id)
    }

    /// A frase embaixo da saudação: quem precisa de você.
    pub(super) fn news(&self, here: impl Fn(&str) -> bool) -> Option<String> {
        let (mut wait, mut work, mut done) = (0, 0, 0);
        for chat in self.store.chats.iter().filter(|c| here(&c.cwd)) {
            match self.sign(&chat.id) {
                Some(Sign::Wait) => wait += 1,
                Some(Sign::Work) => work += 1,
                Some(Sign::Done) => done += 1,
                _ => {}
            }
        }
        news(wait, work, done)
    }

    /// Os bichinhos lado a lado, à direita; com o mouse no cartão, pulam um depois do outro.
    pub(super) fn lineup(&self, guests: &[porch::Guest], over: Option<f32>, sides: &[f32], window: &Window, cx: &mut Context<Self>) -> Div {
        let d = ds(cx);
        let line = div().absolute().left_0().right(px(14.)).h_flex().items_end().justify_end();
        if guests.is_empty() {
            return line;
        }
        // o orbe enche o quadrado, e o bichinho tem folga dos lados; sem olhos, o orbe parado fica apagado
        let orbs = crate::pets::kind() != crate::pets::Kind::Pets;
        let (scale, lap) = if orbs { (0.68, 0.12) } else { (1., 0.3) };
        let side = sides[guests.len() - 1] * scale;
        let nap = !orbs && guests.iter().all(|g| !g.awake) && over.is_none();
        let last = guests.len() - 1;
        line.bottom(px(if orbs { 14. } else { -9. })).children(guests.iter().enumerate().map(|(i, guest)| {
            let up = over.map_or(0., |t| hop(t - i as f32 * 0.12));
            // o mouse em cima acorda quem dorme
            let awake = guest.awake || over.is_some();
            let image = self.standing(guest, awake || orbs, side, window, cx);
            div()
                .relative()
                .flex_none()
                .size(px(side))
                // o desenho tem folga dos lados
                .when(i > 0, |s| s.ml(px(-side * lap)))
                .children(image.map(|m| img(ImageSource::Render(m)).absolute().left_0().top(px(-up)).size(px(side)).when(orbs && !awake, |s| s.opacity(0.55))))
                .when(nap && i == last, |s| {
                    s.child(div().absolute().right(px(side * 0.16)).top(px(-8.)).text_size(px(11.)).line_height(px(14.)).text_color(d.text_secondary).child("z z"))
                })
        }))
    }

    fn recent_row(&self, i: usize, used: &Used, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let d = ds(cx);
        let id = used.id().to_string();
        let (logo, text, faces, sign) = match used.what {
            Recent::Chat(c) => (ds::agent_logo(&c.agent, true, &d), c.name(), None, self.sign(&c.id)),
            Recent::Room(den, pets) => (
                icon("pets", 16., d.icon_default).into_any_element(),
                den.name.clone(),
                Some(crate::sidebar::faces(pets, 14., |_| true, &d)),
                self.sign_of(pets.iter().map(|p| p.chat.as_str())),
            ),
        };
        let place = if used.workspace == used.project { used.project.into() } else { format!("{} / {}", used.workspace, used.project) };
        row(("recent", i), self.lit(&id), &d)
            .on_click(cx.listener(move |this, _, window, cx| this.open_row(&id, window, cx)))
            .child(mark(logo))
            .child(div().h_flex().flex_1().min_w_0().items_center().gap(px(8.)).child(name(text, &d)).children(faces).children(sign.map(|s| self.render_sign(s, cx))))
            .child(small(PLACE, place, &d))
            .child(small(USED, ago(used.at, now()), &d).text_right())
    }
}

/// O ícone do começo da linha.
pub(super) fn mark(el: AnyElement) -> Div {
    div().flex().flex_none().items_center().justify_center().size(px(20.)).child(el)
}

/// A altura do pulo neste instante: um a cada 1,6 s.
fn hop(t: f32) -> f32 {
    let t = t.max(0.) % 1.6 / 0.42;
    if t < 1. { 9. * 4. * t * (1. - t) } else { 0. }
}

/// Os pontinhos do fundo da capa, os mesmos da sala.
pub(crate) fn dots(b: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let gap = 12.;
    // na grade de pixels da tela: num cartão de posição quebrada, o ponto sairia esticado
    let scale = window.scale_factor();
    let snap = |v: Pixels| px((f32::from(v) * scale).round() / scale);
    let size = (1.5 * scale).floor().max(1.) / scale;
    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
    let (nx, ny) = ((w / gap) as usize, (h / gap) as usize);
    let left = (w - (nx - 1) as f32 * gap) / 2.;
    for y in 0..ny {
        for x in 0..nx {
            let at = b.origin + point(px(left + x as f32 * gap - size / 2.), px((y as f32 + 0.5) * gap));
            let at = point(snap(at.x), snap(at.y));
            window.paint_quad(fill(Bounds::new(at, gpui_kit::size(px(size), px(size))), color).corner_radii(px(size / 2.)));
        }
    }
}

pub(super) fn news(wait: usize, work: usize, done: usize) -> Option<String> {
    Some(match (wait, work, done) {
        (1, ..) => "One chat is waiting for your answer".into(),
        (2.., ..) => format!("{wait} chats are waiting for your answer"),
        (_, 1, _) => "One chat is working".into(),
        (_, 2.., _) => format!("{work} chats are working"),
        (.., 1) => "One chat has a new reply".into(),
        (.., 2..) => format!("{done} chats have new replies"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{Found, Store, step};

    #[test]
    fn the_search_looks_in_everything_by_name() {
        let tmp = tempfile::tempdir().unwrap();
        let chat = |id: &str, cwd: &str, title: &str, at: i32| {
            serde_json::json!({"id":id,"cwd":cwd,"agent":"claude","title":title,"updated":at,"items":[{"k":"user","t":title}]})
        };
        let all = serde_json::json!([chat("1", "/loja", "Fix the cart", 10), chat("2", "/loja", "Menu", 30), chat("3", "/site", "Loja page", 20)]);
        std::fs::write(tmp.path().join("chats.json"), all.to_string()).unwrap();
        let store = Store::load(tmp.path().into()).unwrap();
        let id = |name: &str| vec![store.workspaces.iter().find(|w| w.name == name).unwrap().id.clone()];
        let one = |id: &str| vec![id.to_string()];
        let lines = |text: &str| Found::new(&store, std::iter::empty(), text).lines();
        assert_eq!(lines("loja"), [vec![], id("loja"), vec![], one(&super::project_row("/loja")), vec![], one("3")]);
        assert_eq!(lines("cart"), [vec![], one("1")]);
        assert!(lines("zzz").is_empty());
    }

    #[test]
    fn project_rows_keep_stable_ties_and_only_the_latest() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::load(tmp.path().into()).unwrap();
        let id = store.add_workspace("ws").unwrap();
        store.add_project(&id, "/a", "A", 1).unwrap();
        for (id, at) in [("a", 2), ("b", 2), ("c", 1), ("d", 3)] {
            store.chats.push(serde_json::from_value(serde_json::json!({
                "id":id, "cwd":"/a", "updated":at, "items":[{"k":"user","t":"oi"}]
            })).unwrap());
        }
        let cards = super::card_items(&store, std::iter::empty(), store.workspace(&id).unwrap(), 3);
        let card = &cards["/a"];
        assert_eq!(card.chats.len(), 4);
        assert_eq!(card.recent.iter().map(|r| r.id()).collect::<Vec<_>>(), ["d", "a", "b"]);
    }

    #[test]
    #[ignore = "mede o custo de montar os dados dos cartões com histórico sintético"]
    fn measure_project_rows() {
        use std::time::Instant;
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::load(tmp.path().into()).unwrap();
        let id = store.add_workspace("ws").unwrap();
        for i in 0..100 {
            let path = format!("/project-{i}");
            store.projects.push(super::Project::new(&path, &path, &id, 0.));
        }
        for i in 0..10000 {
            let cwd = store.projects[i % 100].path.clone();
            store.chats.push(crate::store::Chat {
                id: i.to_string(), cwd, updated: ((i * 97) % 9999) as f64,
                items: vec![crate::store::Item::User { t: "oi".into(), at: 0., voice: false, files: vec![] }].into(),
                ..Default::default()
            });
        }
        let ws = store.workspace(&id).unwrap();
        let mut old = Vec::new();
        let mut new = Vec::new();
        for _ in 0..11 {
            let start = Instant::now();
            let mut reference = Vec::new();
            for project in &store.projects {
                let mut chats: Vec<_> = store.chats.iter().filter(|c| !c.empty() && c.cwd == project.path).collect();
                chats.sort_by(|a, b| b.updated.total_cmp(&a.updated));
                reference.extend(chats.into_iter().take(3).map(|c| c.id.as_str()));
            }
            old.push(start.elapsed());
            let start = Instant::now();
            let cards = super::card_items(&store, std::iter::empty(), ws, 3);
            let rows: Vec<_> = store.projects.iter().flat_map(|p| cards[p.path.as_str()].recent.iter().map(|r| r.id())).collect();
            new.push(start.elapsed());
            assert_eq!(reference, rows);
        }
        old.sort();
        new.sort();
        eprintln!("100 projetos, 10 mil chats, mediana de 11 amostras: referência {:?}, agrupado {:?}", old[5], new[5]);
    }

    #[test]
    fn the_arrows_walk_over_cards_and_rows() {
        let l = |n: usize| vec![String::new(); n];
        let all = [l(4), l(1), l(0), l(1), l(1)];
        let go = |at, key| step(&all, at, key);
        assert_eq!((go((0, 3), "right"), go((0, 3), "left"), go((0, 0), "up")), ((0, 3), (0, 2), (0, 0)));
        assert_eq!((go((0, 3), "down"), go((1, 0), "down"), go((3, 0), "up"), go((4, 0), "down")), ((1, 0), (3, 0), (1, 0), (4, 0)));
    }
}
