//! Os terminais do painel, em abas: cada projeto tem os seus, que seguem
//! rodando escondidos.
use super::*;
use crate::Popup;
use crate::shell::{self, Ended, Shell};

/// Os terminais de um workspace.
#[derive(Default)]
pub(super) struct Slot {
    tabs: Vec<Tab>,
    /// o que está à vista
    shown: u64,
    /// abas saindo de cena: lugar, número, nome e se estava à vista
    leaving: Vec<(usize, u64, String, bool)>,
    scroll: ScrollHandle,
}

struct Tab {
    id: u64,
    name: String,
    view: Entity<Shell>,
    _ended: Subscription,
}

impl Slot {
    fn tab(&self) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == self.shown)
    }
}

/// Quem fica à vista depois de fechar a aba `at`: a da direita ou, na ponta, a da esquerda.
fn beside(ids: &[u64], at: usize) -> Option<u64> {
    ids.get(at + 1).or(at.checked_sub(1).and_then(|i| ids.get(i))).copied()
}

/// O nome da aba até alguém olhar o que roda nela.
fn shell_name() -> String {
    let path = std::env::var("SHELL").unwrap_or_default();
    path.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or("Terminal").into()
}

fn key(id: u64) -> PathBuf {
    format!("terminal:{id}").into()
}

impl Files {
    fn shell(&self) -> Option<&Slot> {
        self.shells.get(&self.root)
    }

    pub(super) fn shell_open(&self) -> bool {
        self.tool == Tool::Shell
    }

    /// Esquece os terminais de um workspace removido; o que rodava neles termina.
    pub(crate) fn drop_shell(&mut self, root: &Path) {
        self.shells.remove(root);
    }
}

impl MelvenApp {
    pub(crate) fn in_shell(&self, window: &Window, cx: &App) -> bool {
        self.files.open && self.files.shell_open() && self.files.shell().is_some_and(|s| s.tab().is_some_and(|t| t.view.read(cx).focus.is_focused(window)))
    }

    /// Com o cursor no terminal, o teclado é dele: `Some` diz se a tecla já foi usada.
    pub(crate) fn shell_key(&mut self, stroke: &Keystroke, window: &Window, cx: &mut Context<Self>) -> Option<bool> {
        if self.popup != Popup::None || self.files.ask.is_some() || !self.in_shell(window, cx) {
            return None;
        }
        let view = self.files.shell()?.tab()?.view.clone();
        Some(view.update(cx, |s, cx| s.key(stroke, cx)))
    }

    /// Mostra os terminais; o primeiro shell nasce aqui, na pasta do projeto.
    pub(super) fn open_shell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if self.files.shell().is_none_or(|s| s.tabs.is_empty()) && !self.new_shell(window, cx) {
            return;
        }
        self.files.tool = Tool::Shell;
        self.focus_shell(window, cx);
    }

    /// Mais um terminal neste workspace, já à vista. Devolve se abriu.
    fn new_shell(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let root = self.files.root.clone();
        let view = match Shell::open(&root, window, cx) {
            Ok(view) => view,
            Err(e) => {
                self.toasts.error(format!("Couldn't open the terminal. {e}"));
                cx.notify();
                return false;
            }
        };
        self.files.shell_next += 1;
        let id = self.files.shell_next;
        let ended = cx.subscribe_in(&view, window, move |this, _, _: &Ended, window, cx| this.close_shell(id, true, window, cx));
        view.read(cx).focus.clone().focus(window, cx);
        let s = self.files.shells.entry(root).or_default();
        // a primeira aba entra junto com o painel, sem crescer
        self.fx.smooth(&tab_key(&key(id)), s.tabs.is_empty(), TAB_MS);
        s.shown = id;
        s.tabs.push(Tab { id, name: shell_name(), view, _ended: ended });
        cx.notify();
        true
    }

    /// Põe o cursor no terminal à vista, se houver um.
    pub(super) fn focus_shell(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.files.shell().filter(|_| self.files.shell_open()).and_then(|s| s.tab()) {
            t.view.read(cx).focus.clone().focus(window, cx);
        }
    }

    fn show_shell(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.files.shells.get_mut(&self.files.root) else { return };
        s.shown = id;
        self.focus_shell(window, cx);
        cx.notify();
    }

    /// Fecha a aba e encerra o que roda nela, perguntando antes. A última volta para Files.
    pub(super) fn close_shell(&mut self, id: u64, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.files.shells.iter().find_map(|(r, s)| Some((r.clone(), s.tabs.iter().position(|t| t.id == id)?)));
        let Some((root, at)) = found else { return };
        cx.notify();
        let view = self.files.shells[&root].tabs[at].view.clone();
        if !force {
            let busy = shell::running(std::iter::once(view.read(cx)));
            if !busy.is_empty() {
                self.files.ask = Some(Ask::Stop(id, busy));
                self.files.ask_error = false;
                return;
            }
        }
        // terminou sozinho com a pergunta na tela
        if matches!(self.files.ask, Some(Ask::Stop(asked, _)) if asked == id) {
            self.files.ask = None;
        }
        view.update(cx, |s, _| s.stop());
        let held = view.read(cx).focus.is_focused(window);
        let Some(s) = self.files.shells.get_mut(&root) else { return };
        let ids: Vec<u64> = s.tabs.iter().map(|t| t.id).collect();
        let gone = s.tabs.remove(at);
        let Some(next) = beside(&ids, at) else {
            // o último: o terminal não tem o que mostrar
            s.leaving.clear();
            let f = &mut self.files;
            let tool = if f.root == root { Some(&mut f.tool) } else { f.shelves.get_mut(&root).map(|s| &mut s.tool) };
            if let Some(tool) = tool.filter(|t| **t == Tool::Shell) {
                *tool = Tool::Files;
            }
            if held {
                self.input.update(cx, |s, cx| s.focus(window, cx));
            }
            return;
        };
        let on = s.shown == id;
        s.leaving.retain(|(_, id, ..)| self.fx.smooth(&tab_key(&key(*id)), false, TAB_MS).is_some());
        s.leaving.push((at, id, gone.name, on));
        if on {
            s.shown = next;
        }
        if held
            && let Some(t) = s.tab()
        {
            t.view.read(cx).focus.clone().focus(window, cx);
        }
    }

    /// Com o terminal à vista, olha uma vez por segundo o que roda em cada aba, para o nome dela.
    fn watch_shells(&self, cx: &mut Context<Self>) {
        if self.files.shell_watch.replace(true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let pids = this.update(cx, |me, cx| {
                    let slot = me.files.shell().filter(|_| me.files.shell_open() && me.files.open);
                    if slot.is_none() {
                        me.files.shell_watch.set(false);
                    }
                    slot.map(|s| s.tabs.iter().map(|t| (t.id, t.view.read(cx).pid)).collect::<Vec<_>>())
                });
                let Ok(Some(all)) = pids else { return };
                let (ids, pids): (Vec<u64>, Vec<u32>) = all.into_iter().unzip();
                let names = cx.background_spawn(async move { shell::names(&pids) }).await;
                let _ = this.update(cx, |me, cx| {
                    for t in me.files.shells.values_mut().flat_map(|s| &mut s.tabs) {
                        let name = ids.iter().position(|id| *id == t.id).and_then(|i| names[i].as_ref());
                        if let Some(name) = name.filter(|n| **n != t.name) {
                            t.name = name.clone();
                            cx.notify();
                        }
                    }
                });
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
            }
        })
        .detach();
    }

    /// O que ainda roda nos terminais, para avisar antes de fechar o app.
    pub(super) fn shells_busy(&self, cx: &App) -> Vec<String> {
        shell::running(self.files.shells.values().flat_map(|s| &s.tabs).map(|t| t.view.read(cx)))
    }

    pub(super) fn render_shell(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some((slot, tab)) = self.files.shell().and_then(|s| Some((s, s.tab()?))) else {
            return div().flex_1().into_any_element();
        };
        let view = tab.view.clone();
        self.watch_shells(cx);
        let d = ds(cx);
        let more = icon_button("shell-new", "plus", true, &d).on_click(cx.listener(|this, _, window, cx| {
            this.new_shell(window, cx);
        }));
        let head = div()
            .h_flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(44.))
            .px(px(8.))
            .child(self.render_shell_tabs(slot, &d, cx))
            .child(div().flex_none().child(self.tip(more, "shell-new", "New terminal", ds::Side::Bottom, cx)));
        div()
            .v_flex()
            .flex_1()
            .min_h_0()
            .child(head)
            .child(div().flex_1().min_h_0().w_full().child(AnyView::from(view).cached(StyleRefinement::default().size_full())))
            .into_any_element()
    }

    /// Uma aba por terminal, com o nome do que roda nele; rolam para o lado.
    fn render_shell_tabs(&self, slot: &Slot, d: &ds::Ds, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = |el: Stateful<Div>, name: &str| {
            el.pl(px(8.))
                .pr(px(4.))
                .gap(px(6.))
                .child(icon("terminal", 14., d.icon_default))
                .child(div().max_w(px(160.)).truncate().child(name.to_string()))
        };
        let mut growing = None;
        let mut tabs = vec![];
        for (i, tab) in slot.tabs.iter().enumerate() {
            let (id, on) = (tab.id, slot.shown == tab.id);
            let group = SharedString::from(format!("shell-tab-{id}"));
            let t = self.fx.smooth(&tab_key(&key(id)), true, TAB_MS).unwrap_or(1.);
            if on && t < 1. {
                growing = Some(i);
            }
            let cross = tab_cross(&format!("shell-x-{id}"), &group, !on, d).on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.close_shell(id, false, window, cx);
            }));
            let el = look(pill(ElementId::Name(group.clone()), on, d).group(group), &tab.name)
                .child(cross)
                .on_click(cx.listener(move |this, _, window, cx| this.show_shell(id, window, cx)))
                .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.close_shell(id, false, window, cx)));
            tabs.push(zoom(el, &key(id), t, &self.files.tabs_wide));
        }
        for (i, id, name, on) in &slot.leaving {
            if let Some(t) = self.fx.smooth(&tab_key(&key(*id)), false, TAB_MS) {
                let ghost = look(pill(ElementId::Name(format!("shell-out-{id}").into()), *on, d), name)
                    .child(div().flex().flex_none().items_center().justify_center().size(px(20.)).child(icon("close", 14., d.text_secondary)));
                tabs.insert((*i).min(tabs.len()), zoom(ghost, &key(*id), t, &self.files.tabs_wide));
            }
        }
        if let Some(i) = growing {
            slot.scroll.scroll_to_item(i);
        }
        div().id("shell-tabs").h_flex().min_w_0().items_center().gap(px(4.)).overflow_x_scroll().track_scroll(&slot.scroll).children(tabs)
    }

}

#[cfg(test)]
mod tests {
    use super::beside;

    #[test]
    fn closing_a_tab_shows_its_neighbour() {
        assert_eq!(beside(&[1, 2, 3], 0), Some(2));
        assert_eq!(beside(&[1, 2, 3], 1), Some(3));
        assert_eq!(beside(&[1, 2, 3], 2), Some(2));
        assert_eq!(beside(&[1], 0), None);
    }
}
