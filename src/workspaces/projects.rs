//! Os projetos do workspace escolhido, em cartões, cada um com as últimas conversas.
use super::home::{self, Recent, Used};
use super::*;
use crate::Popup;
use crate::sidebar::{Sort, menu};
use crate::store::Project;

/// Quantas conversas e salas cabem no cartão.
const LINES: usize = 3;
/// A altura do alto do cartão e a do cartão todo.
const HEAD: f32 = 84.;
const TALL: f32 = HEAD + LINES as f32 * 36. + 16.;
/// O bichinho no alto do cartão, conforme quantos são.
const SIDES: [f32; crate::room::porch::SHOWN] = [80., 74., 66., 60.];

pub(super) struct ProjectCard<'a> {
    pub project: &'a Project,
    chats: usize,
    rooms: usize,
    last: f64,
}

fn arrange(cards: &mut [ProjectCard], sort: Sort) {
    match sort {
        Sort::Recent => cards.sort_by(|a, b| b.last.total_cmp(&a.last)),
        Sort::Added => cards.sort_by(|a, b| b.project.added.total_cmp(&a.project.added)),
        Sort::Name => cards.sort_by_cached_key(|c| c.project.name.to_lowercase()),
    }
}

impl MelvenApp {
    /// Os projetos do workspace aberto, na ordem da página.
    pub(super) fn project_cards(&self) -> Vec<ProjectCard<'_>> {
        let Some(ws) = self.workspace.as_deref() else { return vec![] };
        let stats = self.store.chat_stats();
        let mut rooms = std::collections::HashMap::new();
        for (den, _) in self.room.all() {
            *rooms.entry(den.project.as_str()).or_insert(0) += 1;
        }
        let mut cards: Vec<_> = self
            .store
            .projects_in(ws)
            .into_iter()
            .map(|project| {
                let path = project.path.as_str();
                let (chats, last) = stats.get(path).copied().unwrap_or((0, project.added));
                ProjectCard { project, chats, rooms: rooms.get(path).copied().unwrap_or(0), last }
            })
            .collect();
        arrange(&mut cards, self.side.sort());
        cards
    }

    pub(super) fn render_projects(&self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        let Some(ws) = self.workspace.as_deref().and_then(|id| self.store.workspace(id)) else { return div().into_any_element() };
        let id = ws.id.clone();
        let hover = d.hover;
        let none = self.store.projects_in(&ws.id).is_empty();
        let edit = ds::icon_button_quiet("edit-ws", "edit", &d)
            .map(|el| self.tip(el, "edit-ws", "Edit workspace", ds::Side::Bottom, cx))
            .on_click(cx.listener(move |this, _, window, cx| this.edit_workspace(&id, window, cx)));
        let sort = icon_button("sort", "sort", false, &d)
            .when(self.popup == Popup::Sort, |s| s.bg(hover))
            .map(|el| self.tip(el, "sort", "Sort by", ds::Side::Bottom, cx))
            .on_click(cx.listener(|this, _, _, cx| {
                this.popup = if this.popup == Popup::Sort { Popup::None } else { Popup::Sort };
                cx.notify();
            }));
        let new = |id: &'static str, cx: &mut Context<Self>| {
            button(id, "New project", Some("folderplus"), Variant::Primary, &d)
                .on_click(cx.listener(|this, _, window, cx| this.new_project(false, window, cx)))
        };
        let head = div()
            .h_flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .v_flex()
                    .min_w_0()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(home::headline(ws.name.clone(), &d))
                            .child(edit),
                    )
                    .when(!none, |s| {
                        s.child(div().truncate().text_size(px(13.)).line_height(px(20.)).text_color(d.text_secondary).child(self.about(&ws.id)))
                    }),
            )
            .child(div().flex_1())
            .when(!none, |s| {
                s.child(div().relative().flex_none().child(sort).children(self.render_sort(cx)))
                    .child(new("new-project", cx))
            });
        if self.home.over.is_some() {
            window.request_animation_frame();
        }
        let cards = self.project_cards();
        // numa janela estreita, um por linha
        let cols = if width >= 600. { 2 } else { 1 };
        self.home.cols.set(cols);
        let body = if none {
            crate::empty::empty(crate::empty::Art::Projects, "No projects yet", "Add the folder of a project to start chatting with your agents in it.", true, &d)
                .child(div().flex_none().mt(px(24.)).child(new("empty-project", cx)))
                .into_any_element()
        } else {
            let mut list = div()
                .id("project-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.home.scroll)
                // folga para a sombra dos cartões não ser cortada
                .p(px(6.))
                .m(px(-6.))
                .v_flex()
                .gap(px(14.));
            let items = home::card_items(&self.store, self.room.all(), ws, LINES);
            for (n, pair) in cards.chunks(cols).enumerate() {
                let mut row = div().h_flex().flex_none().gap(px(14.)).w_full();
                for i in 0..cols {
                    let cell = div().flex_1().min_w_0();
                    row = row.child(match pair.get(i) {
                        Some(card) => cell.child(self.project_card(n * cols + i, card, &items[card.project.path.as_str()], window, cx)),
                        None => cell.child(self.vacant(cx)),
                    });
                }
                list = list.child(row);
            }
            list.into_any_element()
        };
        home::page().child(head).child(div().v_flex().flex_1().min_h_0().mt(px(22.)).child(body)).into_any_element()
    }

    /// "4 projects · one chat is waiting for your answer"
    fn about(&self, workspace: &str) -> String {
        let paths: std::collections::HashSet<_> = self.store.projects_in(workspace).iter().map(|p| p.path.as_str()).collect();
        let all = count(paths.len(), "project");
        match self.news(|path| paths.contains(path)) {
            Some(news) => format!("{all} · {}", news.replacen("One", "one", 1)),
            None => all,
        }
    }

    /// O lugar que sobra na última linha: um projeto novo.
    fn vacant(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let d = ds(cx);
        let hover = d.surface_side;
        div()
            .id("project-vacant")
            .v_flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .h(px(TALL))
            .rounded(px(16.))
            .border_1()
            .border_dashed()
            .border_color(d.neutral_300)
            .text_size(px(13.))
            .line_height(px(20.))
            .text_color(d.text_secondary)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(|this, _, window, cx| this.new_project(false, window, cx)))
            .child(icon("folderplus", 20., d.icon_default))
            .child("New project")
    }

    /// O alto é o projeto, com a imagem e os bichinhos dele; embaixo, as últimas conversas e salas.
    fn project_card(&self, i: usize, card: &ProjectCard, items: &home::CardItems, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let d = ds(cx);
        let p = card.project;
        let selected = self.lit(&home::project_row(&p.path));
        let open = self.popup == Popup::SideMenu && self.side.menu.as_ref().is_some_and(|m| m.is_on(&menu::What::Project(p.path.clone())));
        let over = self.home.over.as_ref().filter(|(id, _)| *id == p.path).map(|(_, at)| at.elapsed().as_secs_f32());
        let mut shadow = if selected { d.shadow_focus() } else { vec![] };
        shadow.extend(if over.is_some() { d.shadow_hover() } else { d.shadow_surface() });
        let mut holds = vec![if card.chats == 0 { "No chats yet".into() } else { count(card.chats, "chat") }];
        if card.rooms > 0 {
            holds.push(count(card.rooms, "room"));
        }
        let (guests, more) = self.guests_from(items.chats.iter().copied(), items.pets.iter().copied());
        let dot = d.text_subtle.opacity(0.5);
        let [p1, p2, p3, p4] = std::array::from_fn(|_| p.path.clone());
        let head = div()
            .relative()
            .h_flex()
            .items_center()
            .h(px(HEAD))
            .px(px(16.))
            .rounded_t(px(16.))
            .bg(d.surface_side)
            .child(canvas(|_, _, _| {}, move |b, _, window, _| home::dots(b, dot, window)).absolute().inset_0())
            .child(div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(d.divider))
            .child(self.lineup(&guests, over, &SIDES, window, cx))
            .when(more > 0 && over.is_none() && !open, |s| {
                s.child(div().absolute().right(px(16.)).top(px(8.)).text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(format!("+{more}")))
            })
            .child(
                div()
                    .relative()
                    .h_flex()
                    .items_center()
                    .gap(px(12.))
                    // o resto é dos bichinhos
                    .max_w(relative(if guests.len() > 2 { 0.54 } else { 0.68 }))
                    .child(crate::picture::project(p, 44.).rounded(px(12.)))
                    .child(
                        div()
                            .v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(15.))
                                    .line_height(px(22.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(d.text_primary)
                                    .child(p.name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .text_color(d.text_secondary)
                                    .child(if over.is_some() { holds.join(" · ") } else { short_path(&p.path) }),
                            ),
                    ),
            );
        let last = &items.recent;
        let list = div()
            .v_flex()
            .p(px(8.))
            // a mesma altura com menos conversas
            .h(px(TALL - HEAD))
            .when(last.is_empty(), |s| s.child(div().h_flex().items_center().h(px(36.)).px(px(8.)).child(menu::note("No chats yet", &d))))
            .children(last.iter().enumerate().map(|(n, used)| self.card_line(i * LINES + n, used, cx)));
        div()
            .id(("project", i))
            .relative()
            .v_flex()
            .w_full()
            .rounded(px(16.))
            .bg(d.surface_raised)
            .shadow(shadow)
            .cursor_pointer()
            .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                if *on {
                    this.home.over = Some((p4.clone(), std::time::Instant::now()));
                } else if this.home.over.as_ref().is_some_and(|(id, _)| *id == p4) {
                    this.home.over = None;
                }
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.open_project(&p1, window, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                this.open_side_menu(menu::What::Project(p2.clone()), false, e.position, cx)
            }))
            .child(head)
            .child(list)
            .child(
                div()
                    .absolute()
                    .right(px(8.))
                    .top(px(8.))
                    .rounded(px(8.))
                    .bg(d.surface_raised)
                    .shadow(d.shadow_surface())
                    .when(!open && over.is_none(), |s| s.opacity(0.))
                    .child(icon_button(("project-menu", i), "dots", false, &d).when(open, |s| s.bg(d.hover)).on_click(cx.listener(
                        move |this, e: &ClickEvent, _, cx| {
                            let at = e.position() + point(px(-190.), px(14.));
                            this.open_side_menu(menu::What::Project(p3.clone()), false, at, cx)
                        },
                    ))),
            )
    }

    /// Uma conversa ou uma sala no cartão do projeto; o clique vai direto para ela.
    fn card_line(&self, i: usize, used: &Used, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let d = ds(cx);
        let (id, hover) = (used.id().to_string(), d.hover);
        let (logo, text, sign) = match used.what {
            Recent::Chat(c) => (ds::agent_logo(&c.agent, true, &d), c.name(), self.sign(&c.id)),
            Recent::Room(den, pets) => {
                (icon("pets", 16., d.icon_default).into_any_element(), den.name.clone(), self.sign_of(pets.iter().map(|p| p.chat.as_str())))
            }
        };
        div()
            .id(("project-line", i))
            .h_flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(36.))
            .px(px(8.))
            .rounded(px(8.))
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open_row(&id, window, cx)
            }))
            .child(home::mark(logo))
            .child(div().h_flex().flex_1().min_w_0().items_center().gap(px(6.)).child(home::name(text, &d).text_size(px(13.))).children(sign.map(|s| self.render_sign(s, cx))))
            .child(menu::note(ago(used.at, now()), &d))
    }

    fn render_sort(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let t = self.fx.show("sort", self.popup == Popup::Sort, 130)?;
        let d = ds(cx);
        let _shade = ds::faded(t);
        let mut list = menu::card(184., &d);
        for (i, (sort, label)) in [(Sort::Recent, "Last used"), (Sort::Name, "Name"), (Sort::Added, "Date added")].into_iter().enumerate() {
            list = list.child(
                crate::menu_item(("sort", i), &d)
                    .child(div().flex_1().child(label))
                    .when(self.side.sort() == sort, |s| s.child(icon("check", 16., d.icon_default)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.popup == Popup::Sort {
                            this.popup = Popup::None;
                            this.side.set_sort(sort);
                            cx.notify();
                        }
                    })),
            );
        }
        Some(deferred(div().absolute().right_0().top(px(32. + 4. * t)).opacity(t).child(list)).with_priority(1))
    }
}

#[cfg(test)]
mod tests {
    use super::{Project, ProjectCard, Sort, arrange};

    #[test]
    fn projects_are_sorted_three_ways() {
        let make = |name: &str, added: f64| Project::new(&format!("/{name}"), name, "w", added);
        let all = [make("beta", 1.), make("Alfa", 2.), make("gama", 3.)];
        let names = |sort| {
            let last = [30., 10., 20.];
            let mut cards: Vec<_> =
                all.iter().zip(last).map(|(project, last)| ProjectCard { project, chats: 0, rooms: 0, last }).collect();
            arrange(&mut cards, sort);
            cards.iter().map(|c| c.project.name.as_str()).collect::<Vec<_>>()
        };
        assert_eq!(names(Sort::Recent), ["beta", "gama", "Alfa"]);
        assert_eq!(names(Sort::Name), ["Alfa", "beta", "gama"]);
        assert_eq!(names(Sort::Added), ["gama", "Alfa", "beta"]);
    }
}
