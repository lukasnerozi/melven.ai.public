//! O menu de um projeto, de uma sala e de uma conversa, e o diálogo de mudar o nome.
use crate::ds::{self, Variant, agent_name, button, ds, icon};
use crate::sidebar::faces;
use crate::toast::Kind as Note;
use crate::workspaces::Gone;
use crate::{MelvenApp, Popup};
use gpui_kit::component::StyledExt;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

#[derive(Clone, PartialEq, Debug)]
pub enum What {
    Workspace(String),
    Project(String),
    Room(String),
    Chat(String),
    /// um cartão do Overview
    Card(String),
}

#[derive(Clone)]
pub struct Menu {
    what: What,
    /// aberto na sidebar, e não num cartão
    side: bool,
    at: Point<Pixels>,
    /// a segunda lista está aberta ao lado
    sub: bool,
}

impl Menu {
    pub fn is_on(&self, what: &What) -> bool {
        self.what == *what
    }
}

pub struct Rename {
    what: What,
    name: Entity<InputState>,
    _typing: Subscription,
}

pub fn rule(d: &ds::Ds) -> Div {
    div().h(px(1.)).mx(px(8.)).my(px(6.)).bg(d.meter_track)
}

pub fn note(text: impl Into<SharedString>, d: &ds::Ds) -> Div {
    div().flex_none().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(text.into())
}

/// Um menu solto na tela.
pub fn card(width: f32, d: &ds::Ds) -> Div {
    div().w(px(width)).p(px(6.)).rounded(px(14.)).bg(d.surface_raised).shadow(d.shadow_menu()).occlude()
}

impl MelvenApp {
    pub fn open_side_menu(&mut self, what: What, side: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.tip_over = None;
        self.side.menu = Some(Menu { what, side, at, sub: false });
        self.popup = Popup::SideMenu;
        cx.notify();
    }

    /// Durante a saída do menu, o segundo clique não conta.
    fn shut_side_menu(&mut self) -> bool {
        self.popup == Popup::SideMenu && std::mem::take(&mut self.popup) == Popup::SideMenu
    }

    fn side_item(
        &self,
        id: &'static str,
        glyph: &str,
        label: &'static str,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let d = ds(cx);
        let bad = label == "Delete";
        crate::menu_item_tone(id, bad, &d)
            .child(icon(glyph, 16., if bad { d.danger_text } else { d.icon_default }))
            .child(div().flex_1().child(label))
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.shut_side_menu() {
                    act(this, window, cx);
                    cx.notify();
                }
            }))
    }

    /// Um item que abre a segunda lista.
    fn side_more(&self, id: &'static str, glyph: &str, label: &'static str, open: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let d = ds(cx);
        crate::menu_item(id, &d)
            .when(open, |s| s.bg(d.hover))
            .child(icon(glyph, 16., d.icon_default))
            .child(div().flex_1().child(label))
            .child(icon("caret", 12., d.icon_default))
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(m) = &mut this.side.menu {
                    m.sub = !m.sub;
                }
                cx.notify();
            }))
    }

    pub fn render_side_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.fx.show("side-menu", self.popup == Popup::SideMenu, 130)?;
        let menu = self.side.menu.clone()?;
        let d = ds(cx);
        let _shade = ds::faded(t);
        let mut list = card(208., &d);
        let mut sub = None;
        let rename = menu.what.clone();
        let rename = self.side_item("side-rename", "edit", "Rename", move |this, window, cx| this.start_rename(rename.clone(), window, cx), cx);
        match &menu.what {
            What::Workspace(id) => {
                let (w1, w2) = (id.clone(), id.clone());
                list = list
                    .child(self.side_item("side-edit", "edit", "Edit workspace", move |this, window, cx| this.edit_workspace(&w1, window, cx), cx))
                    .child(rule(&d))
                    .child(self.side_item("side-delete", "trash", "Delete", move |this, window, cx| {
                        this.request_remove(Gone::Workspace(w2.clone()), window, cx)
                    }, cx));
            }
            What::Project(path) => {
                let [p1, p2, p3, p4, p5] = std::array::from_fn(|_| path.clone());
                if menu.side {
                    list = list
                        .child(self.side_item("side-chat", "chatplus", "New chat", move |this, window, cx| {
                            this.side.show(&p1);
                            this.new_chat(&p1, window, cx)
                        }, cx))
                        .child(self.side_item("side-room", "petsplus", "New room", move |this, window, cx| this.new_room(&p2, None, window, cx), cx))
                        .child(rule(&d));
                }
                list = list
                    .child(self.side_item("side-edit", "edit", "Edit project", move |this, window, cx| this.edit_project(&p5, window, cx), cx))
                    .child(self.side_item("side-reveal", "folder", "Show in file manager", move |_, _, cx| cx.reveal_path(std::path::Path::new(&p3)), cx));
                let home = self.store.project(path).map(|p| p.workspace.clone()).unwrap_or_default();
                let others: Vec<_> = self.store.workspaces.iter().filter(|w| w.id != home).collect();
                if !others.is_empty() {
                    list = list.child(self.side_more("side-move", "grid", "Move to workspace", menu.sub, cx));
                    if menu.sub {
                        let mut all = card(208., &d).id("side-move-list").max_h(px(320.)).overflow_y_scroll();
                        for (i, w) in others.into_iter().enumerate() {
                            let (path, to) = (path.clone(), w.id.clone());
                            all = all.child(
                                crate::menu_item(("side-to", i), &d)
                                    .child(icon("grid", 16., d.icon_default))
                                    .child(div().flex_1().min_w_0().truncate().child(w.name.clone()))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if this.shut_side_menu() {
                                            this.move_project(&path, &to, window, cx);
                                        }
                                    })),
                            );
                        }
                        sub = Some(all);
                    }
                }
                list = list.child(rule(&d)).child(self.side_item("side-delete", "trash", "Delete", move |this, window, cx| {
                    this.request_remove(Gone::Project(p4.clone()), window, cx)
                }, cx));
            }
            What::Card(id) => {
                let [c1, c2, c3, c4, c5] = std::array::from_fn(|_| id.clone());
                let (back, on) = self.card_room(id);
                let table = self.card_title(id).is_some_and(|c| !c.recipe.tables.is_empty());
                list = list
                    .child(self.side_item("card-edit", "edit", "Edit card", move |this, window, cx| this.edit_card(&c1, false, window, cx), cx))
                    .when(table, |s| s.child(self.side_item("card-type", "sliders", "Edit values", move |this, window, cx| this.edit_card(&c2, true, window, cx), cx)))
                    .when(back, |s| s.child(self.side_item("card-back", "back", "Move back", move |this, _, cx| this.move_card(&c3, -1, cx), cx)))
                    .when(on, |s| s.child(self.side_item("card-on", "arrow", "Move forward", move |this, _, cx| this.move_card(&c4, 1, cx), cx)))
                    .child(rule(&d))
                    .child(self.side_item("card-delete", "trash", "Delete", move |this, _, cx| this.delete_card(&c5, cx), cx));
            }
            What::Room(id) => {
                let id = id.clone();
                list = list.child(rename).child(rule(&d)).child(self.side_item("side-delete", "trash", "Delete", move |this, window, cx| {
                    this.delete_room(&id, window, cx)
                }, cx));
            }
            What::Chat(id) => {
                let chat = self.store.head(id)?;
                // uma conversa que ainda não começou não tem o que levar para uma sala
                if chat.picked || !chat.empty() {
                    list = list.child(self.side_more("side-to-room", "pets", "Add to room", menu.sub, cx));
                }
                if menu.sub {
                    let home = self.store.home_of(id).map(String::from);
                    let near = |project: &str| self.store.project(project).map(|p| p.workspace.clone()) == home;
                    let mut all = card(208., &d).id("side-room-list").max_h(px(320.)).overflow_y_scroll();
                    let rooms: Vec<_> = self.room.all().filter(|(r, _)| near(&r.project)).collect();
                    let any = !rooms.is_empty();
                    for (i, (den, pets)) in rooms.into_iter().enumerate() {
                        let (chat, to) = (id.clone(), den.id.clone());
                        let here = pets.iter().any(|p| p.chat == *id);
                        all = all.child(
                            crate::menu_item(("side-in", i), &d)
                                .child(faces(pets, 16., |_| true, &d))
                                .child(div().flex_1().min_w_0().truncate().child(den.name.clone()))
                                .when(here, |s| s.child(icon("check", 16., d.icon_default)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if this.shut_side_menu() {
                                        this.ask_join(&chat, &to, window, cx);
                                    }
                                })),
                        );
                    }
                    let (project, with) = (chat.cwd.clone(), id.clone());
                    sub = Some(all.when(any, |s| s.child(rule(&d))).child(self.side_item("side-in-new", "plus", "New room", move |this, window, cx| {
                        this.new_room(&project, Some(with.clone()), window, cx)
                    }, cx)));
                }
                let id = id.clone();
                list = list.child(rename).child(rule(&d)).child(self.side_item("side-delete", "trash", "Delete", move |this, window, cx| {
                    this.delete_chat(&id, window, cx)
                }, cx));
            }
        }
        let all = div().h_flex().items_start().gap(px(4.)).opacity(t).pt(px(4. * t)).child(list).children(sub);
        Some(deferred(anchored().position(menu.at).snap_to_window_with_margin(px(8.)).child(all)).with_priority(1).into_any_element())
    }

    fn move_project(&mut self, path: &str, to: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = |this: &Self| this.store.project(path).map_or(String::new(), |p| crate::ds::cut(&p.name, 40));
        if let Err(e) = self.store.move_project(path, to) {
            self.toasts.error(format!("Couldn't move the project. {e}"));
            return cx.notify();
        }
        self.settle_projects();
        // aberto na tela: ela vai junto para o workspace novo
        let main = self.side.project.clone();
        if main.as_deref() == Some(path) {
            self.workspace = Some(to.into());
            self.side.set_last(to);
        } else if let Some(main) = main
            && self.folder().is_some_and(|f| f == path)
        {
            self.open_project(&main, window, cx);
        }
        let place = self.store.workspace(to).map_or(String::new(), |w| crate::ds::cut(&w.name, 40));
        self.toast(Note::Success, format!("“{}” moved to {place}", name(self)), None, cx);
    }

    /// Depois de um projeto mudar de lugar ou sair: as salas e a sidebar esquecem o que não vale mais.
    pub fn settle_projects(&mut self) {
        self.room.prune(&self.store);
        self.side.prune(&self.store);
    }

    fn start_rename(&mut self, what: What, window: &mut Window, cx: &mut Context<Self>) {
        let (now, hint) = match &what {
            // têm um diálogo próprio
            What::Workspace(_) | What::Project(_) | What::Card(_) => return,
            What::Room(r) => (self.room.get(r).map(|(d, _)| d.name.clone()), "Room".to_string()),
            What::Chat(c) => (self.store.head(c).map(|c| c.title.clone()), self.store.head(c).map_or("Chat", |c| agent_name(&c.agent)).into()),
        };
        let name = cx.new(|cx| InputState::new(window, cx).default_value(now.unwrap_or_default()).placeholder(hint));
        let typing = cx.subscribe_in(&name, window, |this, _, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                this.finish_rename(window, cx);
            }
        });
        name.update(cx, |s, cx| s.focus(window, cx));
        self.side.rename = Some(Rename { what, name, _typing: typing });
        self.popup = Popup::Rename;
        cx.notify();
    }

    fn finish_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup != Popup::Rename {
            return;
        }
        let Some(r) = &self.side.rename else { return };
        let (what, name) = (r.what.clone(), r.name.read(cx).value().trim().chars().take(80).collect::<String>());
        self.popup = Popup::None;
        self.focus.focus(window, cx);
        if name.is_empty() {
            return cx.notify();
        }
        match what {
            What::Workspace(_) | What::Project(_) | What::Card(_) => {}
            What::Room(r) => self.rename_room(&r, &name),
            What::Chat(c) => {
                if let Some(c) = self.store.get_mut(&c) {
                    c.title = name;
                    c.titled = true;
                }
                self.save_chats(cx);
            }
        }
        cx.notify();
    }

    pub fn render_rename(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.popup == Popup::Rename;
        let fade = self.fx.show("rename", open, 130)?;
        let lift = self.fx.show("rename-card", open, 200).unwrap_or(0.);
        let r = self.side.rename.as_ref()?;
        let _shade = ds::faded(fade);
        let d = ds(cx);
        let title = if matches!(r.what, What::Room(_)) { "Rename room" } else { "Rename chat" };
        let cancel = |this: &mut Self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>| {
            this.popup = Popup::None;
            this.focus.focus(window, cx);
            cx.notify();
        };
        let body = div()
            .v_flex()
            .child(ds::field("Name", &r.name, window, cx))
            .child(
                div()
                    .h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .mt(px(28.))
                    .child(button("rename-no", "Cancel", None, Variant::Secondary, &d).on_click(cx.listener(cancel)))
                    .child(
                        button("rename-yes", "Save", None, Variant::Primary, &d)
                            .on_click(cx.listener(|this, _, window, cx| this.finish_rename(window, cx))),
                    ),
            );
        Some(crate::dialog(title, body, cx.listener(cancel), (fade, lift), &d))
    }
}
