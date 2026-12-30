//! A página viva de uma aba: um HTML do workspace, um servidor desta máquina (`localhost:3000`) ou um site.
use super::{Files, Mode, Opened, TAB_MS, View, fit, tab_key};
use crate::ds::{self, Variant, button, ds};
use crate::live::{self, Button, Do, Kind, Live, News};
use crate::{MelvenApp, preview, settings};
use gpui_kit::component::StyledExt;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

pub(super) struct Page {
    /// muda quando a página é aberta de novo: novidades da antiga são ignoradas
    turn: u64,
    live: Option<Live>,
    /// em qual dos dois navegadores ela está
    kind: Kind,
    /// a última página que não era de entrar numa conta: para onde voltar depois do login
    wanted: String,
    /// fechada enquanto a pessoa entra numa conta pela janela do Chrome
    waiting: bool,
    /// a barra de espaço está apertada na página
    space: bool,
    /// o último clique ou tecla: só quem usa leva a página de um navegador para o outro
    touched: Option<Instant>,
    screen: Entity<Screen>,
    scale: f32,
    /// o endereço à vista
    at: String,
    loading: bool,
    /// o servidor não respondeu, ou o Chrome não abriu
    wrong: Option<String>,
    /// um link que a página abriu sozinha, ou um endereço que não existe
    note: Option<(String, Option<String>)>,
    pub focus: FocusHandle,
    pub address: Entity<InputState>,
    _typing: Subscription,
    place: Rc<Cell<Bounds<Pixels>>>,
    size: (u32, u32),
    shown: bool,
    pub stamp: Option<SystemTime>,
}

/// A imagem da página, numa view só dela: um quadro novo não redesenha a conversa.
struct Screen {
    frame: Option<Arc<RenderImage>>,
    scale: f32,
}

impl Screen {
    fn show(&mut self, frame: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        self.frame = frame;
        cx.notify();
    }
}

impl Render for Screen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let d = ds(cx);
        let Some(f) = self.frame.clone() else {
            return div().size_full().bg(d.surface).child(
                div().px(px(16.)).py(px(8.)).text_size(px(12.)).text_color(d.text_secondary).child("Opening the page…"),
            );
        };
        let size = f.size(0);
        let (w, h) = (size.width.0 as f32 / self.scale, size.height.0 as f32 / self.scale);
        div()
            .size_full()
            .relative()
            .child(img(ImageSource::Render(f)).absolute().top_0().left_0().w(px(w)).h(px(h)).object_fit(ObjectFit::Fill))
    }
}

impl Page {
    pub fn server(&self) -> Option<String> {
        let rest = self.at.split_once("://").filter(|_| web(&self.at))?.1;
        Some(rest.split('/').next().unwrap_or(rest).to_string())
    }
}

/// Uma tela de entrar numa conta, ou de verificação: não é para lá que a pessoa quer voltar.
fn entrance(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url).splitn(4, '/').nth(3).unwrap_or("").to_lowercase();
    let host = url.split('/').nth(2).unwrap_or("");
    ["login", "signin", "sign-in", "sign_in", "oauth", "challenge"].iter().any(|w| path.contains(w))
        || ["accounts.", "login.", "auth."].iter().any(|w| host.starts_with(w))
}

/// "a%20b" vira "a b".
fn decoded(raw: &str) -> String {
    let raw = raw.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < raw.len() {
        let hex = raw.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex.filter(|_| raw[i] == b'%') {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(raw[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `http://localhost:3000/a` vira `localhost:3000/a`; um arquivo, o caminho dentro do workspace.
fn label(at: &str, root: &Path) -> String {
    if let Some(raw) = at.strip_prefix("file://") {
        let path = PathBuf::from(decoded(raw.split(['?', '#']).next().unwrap_or(raw)));
        return path.strip_prefix(root).unwrap_or(&path).display().to_string();
    }
    if at == "about:blank" {
        return String::new();
    }
    at.strip_prefix("http://").unwrap_or(at).trim_end_matches('/').to_string()
}

/// O arquivo de um link do texto: "PERFORMANCE.md", "src/main.rs:12", "file:///a/b%20c.png#L3". Só se ele existe.
fn local(url: &str, dir: &Path) -> Option<PathBuf> {
    let raw = url.strip_prefix("file://").unwrap_or(url);
    if raw.is_empty() || raw.contains("://") {
        return None;
    }
    let find = |raw: &str| {
        let raw = decoded(raw);
        let path = match raw.strip_prefix("~/") {
            Some(rest) => std::env::home_dir()?.join(rest),
            None => dir.join(raw),
        };
        // sem os "..", para a aba ser a mesma da lista
        let path = if path.components().any(|c| c == std::path::Component::ParentDir) { path.canonicalize().ok()? } else { path.components().collect() };
        path.is_file().then_some(path)
    };
    // o nome inteiro primeiro: um arquivo pode ter "#" ou ":" no nome
    let bare = raw.split('#').next().unwrap_or(raw);
    let line = |s: &str| s.rsplit_once(':').filter(|(_, n)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())).map(|(s, _)| s.to_string());
    let once = line(bare);
    let twice = once.as_deref().and_then(line);
    [Some(raw.to_string()), Some(bare.to_string()), once, twice].into_iter().flatten().filter(|s| !s.is_empty()).find_map(|s| find(&s))
}

fn web(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

impl Files {
    /// A página da aba à vista, se é ela que está na tela.
    pub(super) fn page(&self) -> Option<&Page> {
        self.current().filter(|o| self.open && o.page && o.mode == Mode::Preview).and_then(|o| o.web.as_deref())
    }

    /// O nome interno de uma aba sem endereço: a que ainda não foi a lugar nenhum, ou uma nova.
    fn blank(&self) -> String {
        let free = |o: &&Opened| o.site() && o.web.as_ref().is_some_and(|p| p.at.is_empty() && p.live.is_none());
        if let Some(o) = self.tabs.iter().find(free) {
            return o.path.to_string_lossy().into_owned();
        }
        let name = |n: usize| format!("http://new-page-{n}");
        (1..).map(name).find(|n| !self.tabs.iter().any(|o| o.path == Path::new(n))).unwrap_or_default()
    }

    fn pages(&mut self) -> impl Iterator<Item = &mut Opened> {
        self.tabs.iter_mut().chain(self.shelves.values_mut().flat_map(|s| &mut s.tabs))
    }

    fn page_turn(&mut self, turn: u64) -> Option<&mut Page> {
        self.pages().filter_map(|o| o.web.as_deref_mut()).find(|p| p.turn == turn)
    }
}

impl MelvenApp {
    /// Um link clicado no chat: no painel, ou no navegador da pessoa com Ctrl.
    pub(crate) fn open_link(&mut self, url: &str, outside: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !web(url) && !url.starts_with("mailto:") {
            // o caminho parte da pasta da conversa ou, num arquivo aberto no painel, da pasta dele
            let near = self.files.shown.as_deref().and_then(Path::parent).map(Path::to_path_buf);
            let dirs = self.folder().map(PathBuf::from).into_iter().chain(near);
            if let Some(path) = dirs.into_iter().find_map(|d| local(url, &d)) {
                self.files.open = true;
                let folder = self.folder();
                self.sync_files(folder.as_deref(), window, cx);
                return self.open_file(path, window, cx);
            }
            if !url.contains("://") && !url.starts_with('#') {
                return self.toast(crate::toast::Kind::Warning, format!("Couldn't find {}", ds::cut(url, 60)), None, cx);
            }
        }
        match live::address(url).filter(|_| web(url) && !outside && preview::chrome().is_some()) {
            Some(url) => self.open_site(Some(url), window, cx),
            // de um texto escrito por um agente só saem endereços comuns, e não o que abre outro programa
            None if web(url) || url.starts_with("mailto:") || url.starts_with("file://") => cx.open_url(url),
            None => {}
        }
    }

    /// Fecha as páginas da internet, que ficam com o aviso. O que elas ainda mandarem não vale mais.
    fn close_web(&mut self, why: &str, cx: &mut Context<Self>) {
        for p in self.files.pages().filter_map(|o| o.web.as_deref_mut()).filter(|p| p.live.is_some() && p.kind != Kind::Here) {
            (p.turn, p.live, p.loading) = (0, None, false);
            p.screen.update(cx, |s, cx| s.show(None, cx));
            p.waiting = true;
            (p.wrong, p.note) = (Some(why.into()), None);
        }
    }

    /// Entrar numa conta numa janela comum do Chrome, com o perfil do painel; fechada ela, as páginas voltam.
    fn sign_in(&mut self, tab: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(url) = self.files.get(tab).and_then(|o| o.web.as_deref()).map(|p| p.wanted.clone()) else { return };
        let Some(chrome) = preview::chrome() else { return };
        self.close_web(live::SIGN_IN, cx);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let done = smol::unblock(move || live::sign_in(&chrome, &live::profile_dir(), &url)).await;
            // já havia uma janela aberta: é ela que devolve as páginas
            if done == Err(live::SIGN_IN) {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let back: Vec<_> = this.files.tabs.iter().filter_map(|o| {
                    let p = o.web.as_deref().filter(|p| p.waiting)?;
                    Some((o.path.clone(), p.wanted.clone()))
                }).collect();
                for (tab, url) in back {
                    this.visit(&tab, url, window, cx);
                }
                // as de outros workspaces voltam pelo "Try again"
                for p in this.files.pages().filter_map(|o| o.web.as_deref_mut()).filter(|p| p.waiting) {
                    p.waiting = false;
                    p.at = p.wanted.clone();
                    p.wrong = Some("This page was closed while you signed in.".into());
                }
                if let Err(why) = done {
                    this.toasts.error(why);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Fecha as páginas da internet e apaga os logins do painel.
    pub(crate) fn forget_logins(&mut self, cx: &mut Context<Self>) {
        self.close_web("Signed out. Try again to open this page.", cx);
        self.settings.logins = settings::Logins::Erasing;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let done = smol::unblock(|| live::forget(&live::profile_dir())).await;
            let _ = this.update(cx, |this, cx| {
                this.settings.logins = match done {
                    Ok(()) => settings::Logins::Erased,
                    Err(_) => settings::Logins::Failed,
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Abre um endereço no painel; sem endereço, uma aba para digitar um.
    pub(crate) fn open_site(&mut self, url: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        // a pasta certa antes de criar a aba: o painel fechado pode estar em outro workspace
        self.files.open = true;
        let folder = self.folder();
        self.sync_files(folder.as_deref(), window, cx);
        let origin = url.as_deref().map(|u| u.splitn(4, '/').take(3).collect::<Vec<_>>().join("/"));
        let path = PathBuf::from(origin.unwrap_or_else(|| self.files.blank()));
        if self.files.get(&path).is_none() {
            self.files.leaving.retain(|g| g.path != path);
            self.fx.smooth(&tab_key(&path), false, TAB_MS);
            let mut opened = Opened::new(path.clone(), cx);
            opened.view = View::Site;
            opened.mode = Mode::Preview;
            opened.page = true;
            opened.web = Some(Box::new(self.new_page(&path, window, cx)));
            self.files.tabs.push(opened);
        }
        match url {
            Some(url) => self.visit(&path, url, window, cx),
            None => {
                if let Some(p) = self.files.get(&path).and_then(|o| o.web.as_deref()) {
                    p.address.clone().update(cx, |s, cx| s.focus(window, cx));
                }
            }
        }
        self.show_file(path, window, cx);
    }

    fn new_page(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) -> Page {
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("example.com or localhost:3000"));
        let tab = path.to_path_buf();
        let _typing = cx.subscribe_in(&address, window, move |this, state, ev: &InputEvent, window, cx| {
            if !matches!(ev, InputEvent::PressEnter { .. }) {
                return;
            }
            let typed = state.read(cx).value().to_string();
            // pelo campo, e não pelo caminho, que pode ser renomeado
            let found = this.files.tabs.iter().find(|o| o.web.as_ref().is_some_and(|p| p.address == *state));
            let tab = found.map_or_else(|| tab.clone(), |o| o.path.clone());
            let root = this.files.root.clone();
            let Some(p) = this.files.get(&tab).and_then(|o| o.web.as_deref_mut()) else { return };
            if !p.at.is_empty() && typed.trim() == label(&p.at, &root) {
                let at = p.at.clone();
                this.visit(&tab, at, window, cx);
            } else if let Some(url) = live::address(&typed) {
                this.visit(&tab, url, window, cx);
            } else {
                p.note = Some(("Type an address, like example.com or localhost:3000".into(), None));
                cx.notify();
            }
        });
        Page {
            turn: 0,
            live: None,
            kind: Kind::Here,
            wanted: String::new(),
            waiting: false,
            space: false,
            touched: None,
            screen: cx.new(|_| Screen { frame: None, scale: 1. }),
            scale: 1.,
            at: String::new(),
            loading: false,
            wrong: None,
            note: None,
            focus: cx.focus_handle(),
            address,
            _typing,
            place: Default::default(),
            size: (0, 0),
            shown: false,
            stamp: None,
        }
    }

    fn visit(&mut self, tab: &Path, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.files.root.clone();
        let Some(p) = self.files.get(tab).and_then(|o| o.web.as_deref_mut()) else { return };
        (p.wrong, p.note, p.loading, p.waiting) = (None, None, true, false);
        if !entrance(&url) || p.wanted.is_empty() {
            p.wanted = url.clone();
        }
        let text = label(&url, &root);
        p.address.clone().update(cx, |s, cx| s.set_value(text, window, cx));
        let typing = p.address.read(cx).focus_handle(cx).is_focused(window);
        if typing {
            // o teclado passa do endereço para a página
            p.focus.clone().focus(window, cx);
        }
        let kind = Kind::of(&url);
        if let Some(live) = p.live.as_ref().filter(|_| p.kind == kind) {
            live.send(Do::Go(url));
            cx.notify();
            return;
        }
        static TURN: AtomicU64 = AtomicU64::new(1);
        let turn = TURN.fetch_add(1, Ordering::Relaxed);
        p.turn = turn;
        p.scale = window.scale_factor();
        (p.size, p.shown) = ((0, 0), false);
        (p.at, p.kind) = (url.clone(), kind.clone());
        let scale = p.scale;
        p.screen.update(cx, |s, cx| {
            s.scale = scale;
            s.show(None, cx);
        });
        let (live, news) = Live::open(url, kind, p.scale);
        p.live = Some(live);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            // cada quadro ocupa a placa de vídeo até ser solto
            let mut last: Option<Arc<RenderImage>> = None;
            // Só o quadro mais recente de uma sequência precisa chegar à GPU.
            // Um evento de navegação, erro ou cópia preserva a ordem original.
            let mut pending = None;
            while let Some(new) = crate::live::next_news(&news, &mut pending).await {
                let old = if let News::Frame(f) = &new { last.replace(f.clone()) } else { None };
                let alive = this.update_in(cx, |this, window, cx| {
                    this.page_news(turn, new, window, cx);
                    if let Some(old) = old {
                        cx.drop_image(old, Some(window));
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(p) = this.files.page_turn(turn) {
                    p.screen.update(cx, |s, cx| s.show(None, cx));
                }
                if let Some(last) = last {
                    cx.drop_image(last, Some(window));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn page_news(&mut self, turn: u64, new: News, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.files.root.clone();
        let Some(p) = self.files.page_turn(turn) else { return };
        match new {
            News::Frame(f) => {
                // só a imagem se redesenha; o resto do app não mudou
                p.screen.update(cx, |s, cx| s.show(Some(f), cx));
                return;
            }
            News::At(url) => {
                p.wrong = None;
                if !entrance(&url) {
                    p.wanted = url.clone();
                }
                p.at = url;
                if !p.address.read(cx).focus_handle(cx).is_focused(window) {
                    let text = label(&p.at, &root);
                    p.address.clone().update(cx, |s, cx| s.set_value(text, window, cx));
                }
            }
            News::Loading(on) => p.loading = on,
            News::Failed(url) => {
                p.wrong = Some(format!("Nothing answered at {}", label(&url, &root)));
                p.at = url;
            }
            News::Window(url) => {
                if live::address(&url).is_some() {
                    self.open_site(Some(url), window, cx);
                }
                return;
            }
            // clicado, o link abre no outro navegador; sozinha, a página não sai de onde está
            News::Blocked(url) if web(&url) && p.touched.take().is_some_and(|t| t.elapsed() < Duration::from_secs(3)) => {
                let tab = self.files.pages().find(|o| o.web.as_ref().is_some_and(|p| p.turn == turn)).map(|o| o.path.clone());
                if let Some(tab) = tab {
                    self.visit(&tab, url, window, cx);
                }
                return;
            }
            News::Blocked(url) => {
                let to = crate::backend::short(url.split_once("://").map_or(url.as_str(), |(_, r)| r), 48);
                p.note = Some((format!("This page tried to open {to}"), web(&url).then_some(url)));
            }
            News::Copied(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            News::Gone(why) => {
                p.wrong = Some(why.into());
                p.waiting = why == live::SIGN_IN;
                p.live = None;
                p.loading = false;
            }
        }
        cx.notify();
    }

    /// A cada desenho: abre a página que apareceu, acerta o tamanho dela e pausa as que não estão à vista.
    pub(super) fn tend_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = self.files.page().is_some_and(|p| p.live.is_some()).then(|| self.files.current().map(|o| o.path.clone())).flatten();
        let scale = window.scale_factor();
        let dark = ds(cx).dark;
        if live::DARK.swap(dark, Ordering::Relaxed) != dark {
            for live in self.files.pages().filter_map(|o| o.web.as_deref()?.live.as_ref()) {
                live.send(Do::Dark(dark));
            }
        }
        // durante a animação e o arrasto a largura muda a cada quadro
        let still = self.files.dragging.is_none() && self.fx.show("files", self.files.open, 260).is_some_and(|t| t >= 1.);
        let wide = fit(self.files.width, self.files_room(window)).round();
        let open = self.files.open && self.scene_visible(window);
        let tabs = self.files.tabs.len();
        for (i, o) in self.files.pages().enumerate() {
            let Some(p) = o.web.as_deref_mut() else { continue };
            let Some(live) = &p.live else { continue };
            // o teclado foi para outro lugar com a tecla apertada
            if p.space && !p.focus.is_focused(window) {
                p.space = false;
                live.send(Do::Space(false));
            }
            let seen = open && i < tabs && on.as_ref() == Some(&o.path);
            if seen && still {
                let b = p.place.get().size;
                let size = (f32::from(b.width).round() as u32, f32::from(b.height).round() as u32);
                if size.0 > 0 && size.1 > 0 && size.0 as f32 <= wide + 1. && size != p.size {
                    p.size = size;
                    live.send(Do::Size(size.0, size.1, scale));
                }
            }
            if seen != p.shown && (!seen || p.size.0 > 0) {
                p.shown = seen;
                live.send(Do::Show(seen));
            }
        }
        // um arquivo com o Preview à vista pela primeira vez
        let Some(path) = self.files.current().map(|o| o.path.clone()).filter(|_| open && still) else { return };
        let Some(o) = self.files.get(&path) else { return };
        if o.page && o.mode == Mode::Preview && o.web.is_none() && matches!(o.view, View::Text(_)) {
            let mut page = self.new_page(&path, window, cx);
            page.stamp = preview::stamp(&path);
            if let Some(o) = self.files.get(&path) {
                o.web = Some(Box::new(page));
            }
            self.visit(&path, preview::url(&path), window, cx);
        }
    }

    /// Um arquivo da página mudou no disco: recarrega, se é ele que está à vista.
    pub(super) fn page_changed(&mut self, path: &Path, stamp: Option<SystemTime>) {
        let Some(p) = self.files.get(path).and_then(|o| o.web.as_deref_mut()).filter(|p| p.stamp != stamp) else { return };
        p.stamp = stamp;
        if let Some(live) = p.live.as_ref().filter(|_| p.at.starts_with("file:")) {
            live.send(Do::Reload);
        }
    }

    /// Teclas com o cursor dentro da página: são dela.
    pub(super) fn page_key(&mut self, stroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(turn) = self.files.page().filter(|p| p.focus.is_focused(window)).map(|p| p.turn) else { return false };
        let Some(p) = self.files.page_turn(turn) else { return false };
        p.touched = Some(Instant::now());
        let Some(live) = &p.live else { return false };
        if stroke.key == "space" && !stroke.modifiers.modified() {
            p.space = true;
            live.send(Do::Space(true));
            return true;
        }
        let m = &stroke.modifiers;
        let control = m.control && !m.alt && !m.platform;
        match stroke.key.as_str() {
            "c" if control && !m.shift => live.send(Do::Copy(false)),
            "x" if control && !m.shift => live.send(Do::Copy(true)),
            "v" if control => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    live.send(Do::Text(text));
                }
            }
            "r" if control => live.send(Do::Reload),
            "f5" => live.send(Do::Reload),
            "left" if m.alt => live.send(Do::Back),
            _ => {
                if let Some(key) = live::key(stroke) {
                    live.send(key);
                }
            }
        }
        true
    }

    pub(super) fn render_page(&self, opened: &Opened, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        let small = |text: String| div().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(text);
        let Some(p) = opened.web.as_deref() else { return div().flex_1().into_any_element() };
        let file = (!web(&opened.path.to_string_lossy())).then(|| opened.path.clone());
        let ask = |what: Do| {
            let tab = opened.path.clone();
            cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| {
                let Some(p) = this.files.get(&tab).and_then(|o| o.web.as_deref_mut()) else { return };
                match &p.live {
                    Some(live) => live.send(what.clone()),
                    None if !p.at.is_empty() => {
                        let at = p.at.clone();
                        this.visit(&tab, at, window, cx);
                    }
                    None => {}
                }
                cx.notify();
            })
        };
        let at = p.at.clone();
        let typing = p.address.read(cx).focus_handle(cx).is_focused(window);
        let bar = div()
            .h_flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .pb(px(8.))
            .child(ds::icon_button_quiet("page-back", "back", &d).on_click(ask(Do::Back)))
            .child(ds::icon_button_quiet("page-reload", "reload", &d).on_click(ask(Do::Reload)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_flex()
                    .items_center()
                    .h(px(28.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .bg(d.surface_muted)
                    .when(typing, |s| s.bg(d.hover))
                    .child(Input::new(&p.address).appearance(false).w_full().h(px(20.)).p_0().text_size(px(12.))),
            )
            .children(web(&p.at).then_some(()).filter(|_| matches!(p.kind, Kind::Web(_)) && !p.waiting).map(|_| {
                let tab = opened.path.clone();
                button("page-sign-in", "Sign in", None, Variant::Quiet, &d)
                    .text_size(px(12.))
                    .on_click(cx.listener(move |this, _, window, cx| this.sign_in(&tab, window, cx)))
            }))
            .child(button("page-browser", "Open in browser", None, Variant::Quiet, &d).text_size(px(12.)).on_click(
                move |_, _, cx| {
                    if web(&at) {
                        cx.open_url(&at);
                        return;
                    }
                    let Some(path) = file.clone() else { return };
                    cx.spawn(async move |cx| {
                        let page = path.clone();
                        if !smol::unblock(move || preview::browse(&page)).await {
                            cx.update(|cx| cx.open_with_system(&path));
                        }
                    })
                    .detach();
                },
            ));
        let note = p.note.clone().or_else(|| opened.dirty.then(|| ("Showing the saved version".to_string(), None)));
        let note = note.map(|(text, url)| {
            let tab = opened.path.clone();
            div()
                .h_flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .px(px(16.))
                .pb(px(8.))
                .child(small(text).flex_1().min_w_0())
                .children(url.map(|url| {
                    let tab = tab.clone();
                    button("page-outside", "Open", None, Variant::Secondary, &d)
                        .text_size(px(12.))
                        .on_click(cx.listener(move |this, _, window, cx| this.visit(&tab, url.clone(), window, cx)))
                }))
                .when(p.note.is_some(), |s| {
                    s.child(ds::icon_button_quiet("page-note", "close", &d).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(p) = this.files.get(&tab).and_then(|o| o.web.as_deref_mut()) {
                            p.note = None;
                        }
                        cx.notify();
                    })))
                })
        });
        // o botão de entrar da própria página pode parar numa verificação que aqui não passa
        let stuck = note.is_none() && p.live.is_some() && matches!(p.kind, Kind::Web(_)) && entrance(&p.at);
        let note = note.map(IntoElement::into_any_element).or_else(|| {
            let tab = opened.path.clone();
            stuck.then(|| {
                div()
                    .h_flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .px(px(16.))
                    .pb(px(8.))
                    .child(small("Stuck here? Sign in using a Chrome window.".into()).flex_1().min_w_0())
                    .child(
                        button("page-stuck", "Open window", None, Variant::Secondary, &d)
                            .text_size(px(12.))
                            .on_click(cx.listener(move |this, _, window, cx| this.sign_in(&tab, window, cx))),
                    )
                    .into_any_element()
            })
        });
        let body = if let Some(why) = &p.wrong {
            let (tab, at) = (opened.path.clone(), p.at.clone());
            div()
                .flex_1()
                .v_flex()
                .items_start()
                .gap(px(8.))
                .px(px(16.))
                .py(px(8.))
                .child(small(why.clone()))
                .child(
                    button("page-again", "Try again", None, Variant::Secondary, &d)
                        .on_click(cx.listener(move |this, _, window, cx| this.visit(&tab, at.clone(), window, cx))),
                )
                .into_any_element()
        } else if p.live.is_none() {
            let text = "Type a web address, or a page running on this computer, like localhost:3000.";
            crate::empty::empty(crate::empty::Art::Web, "Where to?", text, false, &d).into_any_element()
        } else {
            self.render_live(p, cx)
        };
        div().v_flex().flex_1().min_h_0().child(bar).children(note).child(body).into_any_element()
    }

    /// A imagem da página, com o mouse repassado a ela.
    fn render_live(&self, p: &Page, cx: &mut Context<Self>) -> AnyElement {
        let turn = p.turn;
        let spot = {
            let place = p.place.clone();
            move |at: Point<Pixels>| {
                let o = place.get().origin;
                (f32::from(at.x - o.x), f32::from(at.y - o.y))
            }
        };
        let send = move |this: &mut Self, what: Do| {
            if let Some(live) = this.files.page_turn(turn).and_then(|p| p.live.as_ref()) {
                live.send(what);
            }
        };
        let press = {
            let spot = spot.clone();
            move |this: &mut Self, button, at, down, clicks, m: &Modifiers| {
                let (x, y) = spot(at);
                send(this, Do::Press { x, y, button, down, clicks, with: live::modifiers(m) });
            }
        };
        let (up, out) = (press.clone(), press.clone());
        let other = press.clone();
        let (hover, wheel, pinch) = (spot.clone(), spot.clone(), spot);
        let (place, me) = (p.place.clone(), cx.entity_id());
        div()
            .id(("page", turn))
            .track_focus(&p.focus)
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .bg(white())
            .child(
                canvas(
                    move |bounds, window, _| {
                        if place.replace(bounds).size != bounds.size {
                            // o tamanho novo vai para a página no próximo desenho
                            window.on_next_frame(move |_, cx| cx.notify(me));
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(div().absolute().inset_0().child(p.screen.clone()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    if let Some(p) = this.files.page_turn(turn) {
                        p.touched = Some(Instant::now());
                        p.focus.clone().focus(window, cx);
                    }
                    press(this, Button::Left, ev.position, true, ev.click_count, &ev.modifiers);
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseUpEvent, _, _| up(this, Button::Left, ev.position, false, ev.click_count, &ev.modifiers)),
            )
            // soltou fora da página: sem isto ela acharia que o botão continua apertado
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseUpEvent, window, _| {
                    if this.files.page_turn(turn).is_some_and(|p| p.focus.is_focused(window)) {
                        out(this, Button::Left, ev.position, false, ev.click_count, &ev.modifiers);
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, _| {
                let (x, y) = hover(ev.position);
                let held = match ev.pressed_button {
                    Some(MouseButton::Left) => Some(Button::Left),
                    Some(MouseButton::Middle) => Some(Button::Middle),
                    Some(MouseButton::Right) => Some(Button::Right),
                    _ => None,
                };
                send(this, Do::Move { x, y, held, with: live::modifiers(&ev.modifiers) });
            }))
            // o do meio arrasta as telas de desenho, e o direito abre o menu da própria página
            .map(|s| {
                [(MouseButton::Middle, Button::Middle), (MouseButton::Right, Button::Right)].into_iter().fold(s, |s, (mouse, button)| {
                    let (down, up, out) = (other.clone(), other.clone(), other.clone());
                    s.on_mouse_down(
                        mouse,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            if let Some(p) = this.files.page_turn(turn) {
                                p.touched = Some(Instant::now());
                                p.focus.clone().focus(window, cx);
                            }
                            down(this, button, ev.position, true, ev.click_count, &ev.modifiers);
                        }),
                    )
                    .on_mouse_up(
                        mouse,
                        cx.listener(move |this, ev: &MouseUpEvent, _, _| up(this, button, ev.position, false, ev.click_count, &ev.modifiers)),
                    )
                    .on_mouse_up_out(
                        mouse,
                        cx.listener(move |this, ev: &MouseUpEvent, window, _| {
                            if this.files.page_turn(turn).is_some_and(|p| p.focus.is_focused(window)) {
                                out(this, button, ev.position, false, ev.click_count, &ev.modifiers);
                            }
                        }),
                    )
                })
            })
            .on_key_up(cx.listener(move |this, ev: &KeyUpEvent, _, _| {
                if ev.keystroke.key == "space" && this.files.page_turn(turn).is_some_and(|p| std::mem::take(&mut p.space)) {
                    send(this, Do::Space(false));
                }
            }))
            // a pinça do touchpad chega às páginas como Ctrl e rodinha, igual em qualquer navegador
            .on_pinch(cx.listener(move |this, ev: &PinchEvent, _, cx| {
                let (x, y) = pinch(ev.position);
                let dy = -100. * (1. + ev.delta).max(0.1).ln();
                send(this, Do::Wheel { x, y, dx: 0., dy, with: 2 });
                cx.stop_propagation();
            }))
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                let ((x, y), by) = (wheel(ev.position), ev.delta.pixel_delta(px(33.)));
                let (dx, dy, with) = (-f32::from(by.x), -f32::from(by.y), live::modifiers(&ev.modifiers));
                // o touchpad já vem contínuo: só os cliques da rodinha deslizam
                let clicks = matches!(ev.delta, ScrollDelta::Lines(_)) && dx == 0. && dy != 0. && !ev.modifiers.shift;
                send(this, if clicks { Do::Roll { x, y, dy, with } } else { Do::Wheel { x, y, dx, dy, with } });
                cx.stop_propagation();
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{entrance, label, local};

    #[test]
    fn a_link_to_a_file_finds_it() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::create_dir(dir.join("src")).unwrap();
        for name in ["LEIA.md", "src/a b.rs", "c#.md"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let is = |url: &str, name: &str| assert_eq!(local(url, dir), Some(dir.join(name)), "{url}");
        is("LEIA.md", "LEIA.md");
        is("./LEIA.md#titulo", "LEIA.md");
        is("src/a%20b.rs:12", "src/a b.rs");
        is("src/a b.rs:12:4", "src/a b.rs");
        is("c#.md", "c#.md");
        is(&format!("file://{}/src/a%20b.rs", dir.display()), "src/a b.rs");
        assert_eq!(local("src/../LEIA.md", dir), dir.join("LEIA.md").canonicalize().ok());
        for none in ["src", "nada.md", "", "#titulo", "https://site.com/LEIA.md", "javascript:alert(1)"] {
            assert_eq!(local(none, dir), None, "{none}");
        }
    }

    #[test]
    fn login_pages_are_not_where_to_return() {
        for url in ["https://claude.ai/login?returnTo=/artifact/x", "https://claude.ai/api/challenge_redirect?to=x", "https://accounts.google.com/v3"] {
            assert!(entrance(url), "{url}");
        }
        for url in ["https://claude.ai/artifact/9yy", "https://exemplo.com/?next=login", "https://exemplo.com"] {
            assert!(!entrance(url), "{url}");
        }
    }

    use std::path::Path;

    #[test]
    fn addresses_are_short() {
        let root = Path::new("/a b");
        assert_eq!(label("file:///a%20b/p%C3%A1.html?x=1", root), "pá.html");
        assert_eq!(label("file:///c/p.html", root), "/c/p.html");
        assert_eq!(label("http://localhost:3000/", root), "localhost:3000");
        assert_eq!(label("https://localhost:3000/a/", root), "https://localhost:3000/a");
        assert_eq!(label("file:///a%20b/100%", root), "100%");
    }
}
