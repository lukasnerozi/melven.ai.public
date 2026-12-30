mod ask;
mod attach;
mod backend;
mod cache;
mod calling;
mod changes;
mod chart;
mod codex_limits;
mod empty;
mod files;
mod floor;
mod flow;
mod frames;
mod relay;
mod help;
mod history;
mod filetype;
mod live;
mod ollama;
mod opencode;
mod overview;
mod media;
mod pets;
mod pets_gen;
mod picture;
mod preview;
mod pty;
mod quota;
mod reveal;
mod room;
mod run;
mod services;
mod ds;
mod select;
mod settings;
mod shell;
mod sidebar;
mod single;
mod slash;
mod stage;
mod status;
mod steps;
mod store;
mod talk;
mod term;
mod thread;
mod toast;
mod wave;
mod update;
mod whatsnew;
mod wheel;
mod workspaces;

use backend::{Ev, Run};
use ds::{Ds, WindowCorners, agent_logo, agent_name, ds, icon, icon_button, send_button};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use store::{Item, Store, Workspace};
use workspaces::Home;

/// Agentes na ordem do protótipo.
pub const AGENTS: [&str; 5] = ["claude", "gemini", "codex", "ollama", "opencode"];

struct ChatRun {
    started: std::time::Instant,
    status: String,
    seg_open: bool,
    stop: Arc<AtomicBool>,
}

impl ChatRun {
    fn new() -> Self {
        ChatRun { started: std::time::Instant::now(), status: "Working".into(), seg_open: false, stop: Default::default() }
    }
}

/// Menus e painéis abertos por cima da tela.
#[derive(Clone, Copy, PartialEq, Default)]
pub enum Popup {
    #[default]
    None,
    Models,
    /// o "+" do campo de mensagem
    Attach,
    Switcher,
    Settings,
    Help,
    Usage,
    /// configurar um bichinho
    Pet,
    /// o menu do botão direito dele
    PetMenu,
    /// a pergunta antes de tirar um que está ocupado
    PetRemove,
    /// as conversas que podem entrar na sala, a sala nova e a pergunta de quem já está em outra
    RoomAdd,
    RoomNew,
    RoomBring,
    /// o painel da ligação, com a sidebar recolhida
    Calls,
    /// a pergunta de quem liga com outra ligação em andamento
    CallAsk,
    /// o que mudou, depois de atualizar
    WhatsNew,
    /// há uma versão nova para baixar
    Update,
    /// trazer outro projeto para a sidebar
    SideAdd,
    /// o menu de um projeto, sala ou conversa
    SideMenu,
    Rename,
    /// a ordem dos projetos
    Sort,
}

pub struct MelvenApp {
    /// o primeiro nome de quem usa, para a saudação
    name: String,
    store: Store,
    home: Home,
    focus: FocusHandle,
    toasts: toast::Toasts,
    current: Option<String>,
    drafts: HashMap<String, SharedString>,
    /// imagens e arquivos esperando o envio, por chat
    thumbs: attach::Thumbs,
    attached: HashMap<String, Vec<std::path::PathBuf>>,
    input: Entity<TextareaState>,
    running: HashMap<String, ChatRun>,
    clock_pending: bool,
    minimized: bool,
    scroll: ScrollHandle,
    /// rolagem suave do chat; o destino infinito quer dizer "acompanha o fim"
    glide: ds::Glide,
    /// até quando ir direto ao fim, sem deslizar (chat recém-aberto)
    snap: std::cell::Cell<Option<std::time::Instant>>,
    /// até quando continuar redesenhando para alcançar texto que acabou de crescer
    settle: std::cell::Cell<Option<std::time::Instant>>,
    /// desde quando há texto novo que a janela ainda não desenhou
    undrawn: std::cell::Cell<Option<std::time::Instant>>,
    /// quando a conversa aberta foi desenhada pela primeira vez
    opened: std::cell::Cell<Option<std::time::Instant>>,
    side_shut: bool,
    /// o workspace aberto: a página de projetos dele, ou um projeto
    workspace: Option<String>,
    side: sidebar::Side,
    /// chats apagados agora, ainda encolhendo na sidebar
    leaving: Vec<sidebar::Leaving>,
    files: files::Files,
    room: room::Room,
    stage: stage::Stage,
    help: help::Help,
    whatsnew: whatsnew::WhatsNew,
    update: update::Update,
    popup: Popup,
    /// (agente, [(id, rótulo)]) do menu de modelos
    models: Option<(String, Vec<(String, String)>)>,
    /// a lista de modelos ainda está chegando
    models_loading: bool,
    /// modelo local sendo baixado
    pull: Option<ollama::Pull>,
    /// o download do OpenCode
    settings: settings::Settings,
    overview: overview::Overview,
    selects: select::Selects,
    /// mensagem copiada há pouco (mostra o check)
    copied: Option<usize>,
    fx: ds::Fx,
    /// elemento sob o mouse que mostra tooltip
    tip_over: Option<String>,
    /// item destacado na lista de comandos "/"
    slash_sel: usize,
    /// chat sob o mouse na sidebar (mostra o X)
    chat_over: Option<String>,
    /// chat apagado há pouco e onde ele estava, para o "Undo"
    /// o terminal do agente de cada chat aberto
    terms: HashMap<String, term::Term>,
    /// o que cada terminal está pedindo para escolher
    menus: HashMap<String, term::Menu>,
    /// o último menu mostrado, para a transição de fechar
    last_menu: Option<term::Menu>,
    /// o chat em que o menu do agente foi pedido pelo seletor de modelos: um clique fora o fecha
    picker: Option<(String, std::time::Instant)>,
    /// chats com a voz do agente ligada
    voices: std::collections::HashSet<String>,
    /// o que acontece em cada ligação
    calls: HashMap<String, term::Call>,
    /// quando cada ligação começou, e as ondas da que está à vista
    call_since: HashMap<String, std::time::Instant>,
    wave: Entity<wave::Wave>,
    calling: calling::Calling,
    /// quem está com a palavra, e se a vez está sendo contada
    floor: floor::Floor,
    floor_on: bool,
    /// o que os agentes deixaram rodando
    services: services::Services,
    /// a conversa aberta, desenhada à parte
    thread: Option<Entity<thread::Thread>>,
    /// mensagem antiga trazida com a seta: (chat, quantas para trás)
    recalled: Option<(String, usize)>,
    /// a tecla atual já foi usada por `early_key` (o Esc ainda chega em `on_key`)
    key_used: bool,
    /// lista "/" de cada agente, por "agente pasta"
    commands: HashMap<String, Vec<(String, String)>>,
    commands_read: std::collections::HashSet<String>,
    /// listas de passos abertas: (chat, mensagem)
    steps_open: std::collections::HashSet<(String, usize)>,
    /// altura medida de cada lista de passos, para abrir e fechar deslizando
    steps_tall: std::rc::Rc<std::cell::RefCell<HashMap<(String, usize), f32>>>,
    /// respostas novas do chat aberto, aparecendo aos poucos: (mensagem, parte)
    reveals: std::cell::RefCell<HashMap<(usize, usize), reveal::Reveal>>,
    /// chegou texto no fim do chat aberto enquanto a pessoa lia mais acima
    news: std::cell::Cell<bool>,
    /// ligação pedida pelo botão, ainda sem resposta do agente: (chat, quando)
    dialling: Option<(String, std::time::Instant)>,
    /// quais mensagens do chat aberto são desenhadas, e o texto já preparado delas: (mensagem, parte)
    flow: std::rc::Rc<std::cell::RefCell<flow::Flow>>,
    /// desenhando escondido, só para medir
    measuring: std::cell::Cell<bool>,
    texts: std::cell::RefCell<std::collections::BTreeMap<(usize, usize), Entity<TextViewState>>>,
    /// uso da conta no Antigravity
    quota: quota::Quota,
    _subs: Vec<Subscription>,
}

impl MelvenApp {
    fn new(store: Store, start: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Message")
                .auto_grow(1, 10)
                .submit_on_enter(true)
        });
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::PressEnter { shift: false, .. } => this.send(window, cx),
            InputEvent::Change => {
                this.slash_sel = 0;
                cx.notify()
            }
            _ => {}
        });
        let me = cx.weak_entity();
        cx.set_global(media::Links(me.clone()));
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            let used = me.update(cx, |me, cx| me.early_key(&event.keystroke, window, cx)).unwrap_or(false);
            let _ = me.update(cx, |me, _| me.key_used = used);
            if used {
                cx.stop_propagation();
            }
        });
        let errors = store.errors();
        cx.spawn(async move |this, cx| {
            while let Ok(message) = errors.recv().await {
                if this.update(cx, |app, cx| {
                    app.toasts.error(message);
                    cx.notify();
                }).is_err() { break; }
            }
        }).detach();
        let side = sidebar::Side::load();
        let workspace = workspaces::opening(&store, side.last());
        let (overview, bad_cards) = overview::Overview::load(&store);
        let mut app = MelvenApp {
            home: Home::new(),
            store,
            focus: cx.focus_handle(),
            toasts: Default::default(),
            current: None,
            drafts: HashMap::new(),
            thumbs: Default::default(),
            attached: HashMap::new(),
            input,
            running: HashMap::new(),
            clock_pending: false,
            minimized: false,
            scroll: ScrollHandle::new(),
            glide: Default::default(),
            snap: Default::default(),
            settle: Default::default(),
            undrawn: Default::default(),
            opened: Default::default(),
            side_shut: false,
            workspace,
            side,
            leaving: vec![],
            files: Default::default(),
            name: ds::first_name(),
            room: room::Room::load(),
            stage: Default::default(),
            help: Default::default(),
            whatsnew: Default::default(),
            update: Default::default(),
            popup: Popup::None,
            models: None,
            models_loading: false,
            pull: None,
            settings: Default::default(),
            overview,
            selects: Default::default(),
            copied: None,
            fx: Default::default(),
            tip_over: None,
            slash_sel: 0,
            chat_over: None,
            terms: HashMap::new(),
            menus: HashMap::new(),
            last_menu: None,
            picker: None,
            voices: Default::default(),
            calls: HashMap::new(),
            call_since: HashMap::new(),
            calling: calling::Calling::new(cx),
            wave: cx.new(|_| wave::Wave::new()),
            floor: Default::default(),
            floor_on: false,
            services: Default::default(),
            thread: None,
            recalled: None,
            key_used: false,
            commands: slash::saved(),
            commands_read: Default::default(),
            steps_open: Default::default(),
            steps_tall: Default::default(),
            reveals: Default::default(),
            news: Default::default(),
            dialling: None,
            flow: Default::default(),
            texts: Default::default(),
            measuring: Default::default(),
            quota: Default::default(),
            _subs: vec![
                sub,
                keys,
                // foi para outra janela com a tecla apertada: fecha o microfone
                cx.observe_window_activation(window, |this, window, cx| {
                    if window.is_window_active() {
                        this.minimized = false;
                        this.stage.look_again();
                        cx.notify();
                    } else {
                        this.talk_stop(true, cx);
                        this.talk_stop(false, cx);
                        cx.notify();
                    }
                }),
            ],
        };
        if let Some(e) = bad_cards {
            app.toasts.error(e);
        }
        let chats = app.store.chats.iter().map(|c| std::ffi::OsString::from(&c.id)).collect();
        let used = app.overview.pictures();
        cx.background_spawn(async move { attach::sweep(chats, used) }).detach();
        app.room.prune(&app.store);
        app.focus.focus(window, cx);
        if let Some(path) = start {
            app.open_path(&path, window, cx);
        }
        app.offer_news(cx);
        app.watch_updates(cx);
        app
    }

    fn minimize(&mut self, window: &Window) {
        self.minimized = true;
        window.minimize_window();
    }

    fn scene_visible(&self, window: &Window) -> bool {
        window.is_visible() && (!self.minimized || window.is_window_active())
    }

    fn switch_chat(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if id.as_deref().is_some_and(|key| self.store.head(key).is_some() && self.store.get(key).is_none()) {
            return;
        }
        self.reveals.borrow_mut().clear();
        if self.current != id {
            self.texts.borrow_mut().clear();
        }
        if let Some(previous) = self.current.take() {
            if !self.room.owns(&previous) && !self.running.contains_key(&previous) {
                self.store.unload(&previous);
            }
            let text = self.input.read(cx).value();
            if !text.is_empty() {
                self.drafts.insert(previous, text);
            }
        }
        let draft = id
            .as_ref()
            .and_then(|id| self.drafts.remove(id))
            .unwrap_or_default();
        if let Some(id) = &id {
            self.toasts.opened(id);
        }
        // a conversa nova que ia para uma sala foi trocada por outra
        if self.room.joining.as_ref().is_some_and(|(chat, _)| Some(chat) != id.as_ref()) {
            self.room.joining = None;
        }
        if let Some(chat) = &id {
            self.side.unread.remove(chat);
            // quem não é da sala à vista abre fora dela
            if !self.room.open().is_some_and(|r| self.room.owner(chat).is_some_and(|o| o.id == r.id)) {
                self.close_room(cx);
                if let Some(path) = self.store.get(chat).map(|c| c.cwd.clone()) {
                    self.place(&path);
                }
            }
        }
        let chat = id.as_deref().and_then(|id| self.store.get(id));
        self.input.update(cx, |s, cx| s.set_value(draft, window, cx));
        if chat.is_some_and(|c| c.picked || !c.empty()) {
            self.input.update(cx, |s, cx| s.focus(window, cx));
            // o terminal abre junto com o chat
            if let Some(id) = &id {
                self.open_term(id, cx);
            }
        } else {
            self.focus.focus(window, cx);
        }
        self.current = id;
        self.popup = Popup::None;
        self.scroll.scroll_to_bottom();
        self.glide.to.set(f32::INFINITY);
        self.snap.set(soon(400));
        self.settle.set(soon(400));
        self.opened.set(None);
        cx.notify();
    }

    fn new_chat(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let empty = self
            .store
            .chats
            .iter()
            .find(|c| c.cwd == path && c.empty() && !self.room.owns(&c.id));
        let id = empty
            .map(|c| c.id.clone())
            .unwrap_or_else(|| self.store.new_chat("claude", path));
        if let Some(c) = self.store.get_mut(&id) {
            c.picked = false;
        }
        self.switch_chat(Some(id), window, cx);
        // a escolha do agente entra do começo: título, um orbe depois do outro, e o botão
        self.stage.look_again();
        for i in 0..AGENTS.len() + 2 {
            self.fx.forget(&format!("pick-{i}"));
            self.fx.show(&format!("pick-{i}"), false, 1);
        }
    }

    /// Apaga o chat na hora; o aviso com "Undo" fica na tela por 6 segundos.
    fn delete_chat(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.store.chats.iter().position(|c| c.id == id) else { return };
        if let Some(run) = self.running.remove(id) {
            run.stop.store(true, Ordering::Relaxed);
        }
        self.close_term(id, cx);
        let path = self.store.chats[at].cwd.clone();
        self.leave(id);
        self.side.unread.remove(id);
        let open = self.room.open().map(|r| r.id.clone());
        self.unseat(id);
        if self.current.as_deref() == Some(id) && let Some(open) = open {
            // numa sala: segue com quem ficou nela
            self.current = None;
            self.enter_room(&open, window, cx);
        } else if self.current.as_deref() == Some(id) {
            let next = self.store.in_project(&path).into_iter().find(|c| c.id != id && !c.empty());
            match next.map(|c| c.id.clone()) {
                Some(next) => self.switch_chat(Some(next), window, cx),
                None => self.new_chat(&path, window, cx),
            }
        }
        // abrir outro chat pode ter mudado a lista
        let Some(at) = self.store.chats.iter().position(|c| c.id == id) else { return };
        let chat = self.store.chats.remove(at);
        self.drafts.remove(id);
        if self.attached.remove(id).is_some() {
            self.prune_thumbs();
        }
        self.chat_over = None;
        self.tip_over = None;
        // um chat vazio não tem o que recuperar
        if !chat.empty() {
            self.toast(toast::Kind::Info, "Chat deleted", Some(toast::Act::Undo(at, Box::new(chat))), cx);
        } else {
            let _ = std::fs::remove_dir_all(attach::dir(id));
        }
        self.save_chats(cx);
    }

    fn undo_delete(&mut self, at: usize, chat: store::Chat, window: &mut Window, cx: &mut Context<Self>) {
        let id = chat.id.clone();
        // a linha que estava saindo da lista dá lugar à dele
        self.stay(&id);
        self.store.restore(at, chat);
        self.reseat(&id);
        self.save_chats(cx);
        self.switch_chat(Some(id), window, cx);
    }

    fn save_chats(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = self.store.save() {
            self.toasts.error(format!("Couldn't save the chats. {e}"));
        }
        cx.notify();
    }

    /// Um agente terminou numa conversa que não está na tela: avisa, com um botão até ela.
    fn tell_finished(&mut self, id: &str, failed: bool, cx: &mut Context<Self>) {
        // numa ligação, a voz já conta: seria um aviso por fala
        if self.calls.get(id).is_some_and(|c| c.connecting || c.mic || c.thinking || c.speaking || c.waiting) {
            return;
        }
        let Some(chat) = self.store.get(id) else { return };
        // na sala, todos os dela estão à vista
        let room = self.room.open().is_some_and(|r| self.room.owner(id).is_some_and(|o| o.id == r.id));
        if self.current.as_deref() == Some(id) || room {
            return;
        }
        let name = agent_name(&chat.agent);
        let title = chat.title.trim();
        let place = if title.is_empty() { "another chat".to_string() } else { format!("“{title}”") };
        let (kind, text) = if failed {
            (toast::Kind::Warning, format!("{name} hit an error in {place}"))
        } else {
            (toast::Kind::Info, format!("{name} finished in {place}"))
        };
        self.side.unread.insert(id.into());
        self.toast(kind, text, Some(toast::Act::Open(id.into())), cx);
    }

    /// Escolheu o provider: abre o terminal dele, como digitar `claude` ou `codex`.
    fn pick_agent(&mut self, agent: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.current.clone() {
            if self.store.get(&id).is_some_and(|c| c.agent != agent) {
                self.close_term(&id, cx);
            }
            if let Some(c) = self.store.get_mut(&id) {
                if c.agent != agent {
                    c.session = None;
                    c.real_model = None;
                }
                c.agent = agent.into();
                c.model = None;
                c.picked = true;
            }
            if let Some(cwd) = self.store.get(&id).map(|c| c.cwd.clone()) {
                self.side.show(&cwd);
            }
            self.open_term(&id, cx);
            if agent == "ollama" {
                self.wake_ollama(cx);
            }
            // foi criada pelo "Add chat" de uma sala
            if let Some((chat, room)) = self.room.joining.take_if(|(chat, _)| *chat == id) {
                self.ask_join(&chat, &room, window, cx);
            }
        }
        self.input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// Abre o terminal do agente deste chat, se ainda não estiver aberto.
    fn open_term(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(chat) = self.store.get(id) else { return };
        if chat.agent == "ollama" || self.terms.contains_key(id) {
            return;
        }
        let (term, rx) = term::Term::open(id, &chat.agent, &chat.cwd, chat.session.clone());
        self.terms.insert(id.into(), term);
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            while let Ok(ev) = rx.recv().await {
                if this.update(cx, |me, cx| me.apply(&id, ev, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn close_term(&mut self, id: &str, cx: &mut Context<Self>) {
        self.terms.remove(id);
        self.menus.remove(id);
        self.voices.remove(id);
        self.calls.remove(id);
        self.call_ended(id, cx);
        self.services.closed(id);
    }

    /// Digita no terminal do chat atual.
    fn type_in(&mut self, cmd: term::Cmd, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else { return };
        self.open_term(&id, cx);
        if let Some(t) = self.terms.get(&id) {
            t.send(cmd);
        }
    }

    /// O menu à vista foi aberto pelo seletor de modelos?
    fn picking(&self) -> bool {
        self.menu().is_some() && self.picker.as_ref().is_some_and(|(id, _)| self.current.as_ref() == Some(id))
    }

    /// O terminal do chat atual está pedindo uma escolha?
    fn menu(&self) -> Option<&term::Menu> {
        self.menus.get(self.current.as_deref()?)
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_string();
        if self.menu().is_some() {
            self.type_in(term::Cmd::Key("Enter".into()), cx);
            return;
        }
        let Some(id) = self.current.clone() else { return };
        let plain = self.attached.get(&id).is_none_or(Vec::is_empty);
        if text.is_empty() && plain {
            return;
        }
        // "/algo" sem espaço: escolhe da lista (os do app rodam aqui mesmo).
        if plain && self.slash_query(cx).is_some() {
            let name = text.trim_start_matches('/').to_lowercase();
            if self.run_slash(&name, window, cx) {
                return;
            }
            // completa só quando o que foi digitado é o começo de um comando; o resto vai como está
            let list = self.slash_matches(cx);
            if list.iter().any(|c| c.name.starts_with(&name)) && !list.iter().any(|c| c.name == name) {
                self.pick_slash(window, cx);
                return;
            }
        }
        // o Ollama responde uma de cada vez; os outros recebem a mensagem no meio do trabalho
        if self.running.contains_key(&id) && self.store.get(&id).is_some_and(|c| c.agent == "ollama") {
            return;
        }
        // ligar pelo comando do agente segue a mesma regra do botão
        let calls = plain && self.store.get(&id).and_then(|c| term::dial(&c.agent)) == Some(text.as_str());
        if calls && !self.voices.contains(&id) && self.busy_line(&id, cx) {
            self.input.update(cx, |s, cx| s.set_value("", window, cx));
            return;
        }
        self.input.update(cx, |s, cx| s.set_value("", window, cx));
        let files = self.attached.remove(&id).unwrap_or_default();
        if !files.is_empty() {
            self.prune_thumbs();
        }
        self.send_text(text, files, cx);
    }

    /// Seta para cima ou para baixo no campo: anda pelas mensagens já enviadas, como no terminal.
    /// Só com o campo vazio ou ainda com a mensagem trazida; um texto da pessoa nunca é trocado.
    fn recall(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.current.clone() else { return false };
        if self.popup != Popup::None || !self.input.read(cx).focus_handle(cx).is_focused(window) {
            return false;
        }
        let Some(chat) = self.store.get(&id) else { return false };
        let sent = written(&chat.items);
        let text = self.input.read(cx).value().to_string();
        let at = self.recalled.as_ref().filter(|(c, n)| *c == id && sent.get(*n) == Some(&text.as_str())).map(|(_, n)| *n);
        if at.is_none() && !text.is_empty() {
            return false;
        }
        let to = match (at, up) {
            (None, true) => Some(0),
            (None, false) => return false,
            // na mais antiga, fica nela
            (Some(n), true) => Some((n + 1).min(sent.len() - 1)),
            (Some(n), false) => n.checked_sub(1),
        };
        let new = match to {
            None => String::new(),
            Some(n) => match sent.get(n) {
                Some(t) => t.to_string(),
                None => return false,
            },
        };
        self.recalled = to.map(|n| (id, n));
        self.input.update(cx, |s, cx| {
            let end = new.len();
            s.set_value(new, window, cx);
            s.set_selected_range(end..end, cx);
        });
        cx.notify();
        true
    }

    /// Manda uma mensagem no chat atual.
    fn send_text(&mut self, text: String, files: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else { return };
        self.popup = Popup::None;
        let Some(chat) = self.store.get_mut(&id) else { return };
        if chat.title.is_empty() && !text.starts_with('/') {
            chat.title = text
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(40)
                .collect();
            if chat.title.is_empty() && let Some(file) = files.first() {
                chat.title = match attach::is_picture(file) {
                    true => "Image".into(),
                    false => file.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                };
            }
        }
        let names: Vec<String> = files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
        let label = match &chat.model {
            Some(m) => format!("{} · {m}", chat.agent),
            None => chat.agent.clone(),
        };
        let at = store::now();
        // no meio de uma resposta: ela fica onde parou e segue embaixo da mensagem nova
        match chat.items.last_mut() {
            Some(Item::Turn { parts, .. }) if parts.is_empty() => {
                chat.items.pop();
            }
            Some(Item::Turn { at: end, .. }) if *end == 0. => *end = at,
            _ => {}
        }
        chat.items.push(Item::User { t: text.clone(), at, voice: false, files: names.clone() });
        chat.items.push(Item::Turn { label, parts: vec![], at: 0., took: 0. });
        chat.updated = store::now();
        let ollama = (chat.agent == "ollama").then(|| (chat.history.clone(), chat.model.clone(), chat.think));
        let mut run = self.running.remove(&id).filter(|r| !r.stop.load(Ordering::Relaxed)).unwrap_or_else(ChatRun::new);
        run.seg_open = false;
        let stop = run.stop.clone();
        self.running.insert(id.clone(), run);
        self.glide.to.set(f32::INFINITY);
        self.settle.set(soon(400));
        self.save_chats(cx);
        cx.notify();
        let Some((history, model, think)) = ollama else {
            let pictures = files.into_iter().filter(|f| attach::is_picture(f)).collect();
            self.type_in(term::Cmd::SendWith(attach::wire(&text, &names), pictures), cx);
            return;
        };
        let rx = backend::spawn(Run { history, prompt: text, files: names, model, think, stop });
        cx.spawn(async move |this, cx| {
            while let Ok(ev) = rx.recv().await {
                let done = matches!(ev, Ev::Done);
                let ok = this.update(cx, |me, cx| me.apply(&id, ev, cx)).is_ok();
                if done || !ok {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Para a resposta em andamento do chat atual (Esc ou o botão de parar).
    fn stop(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.current.as_deref().and_then(|id| self.running.get(id)) else {
            return;
        };
        run.stop.store(true, Ordering::Relaxed);
        if self.store.get(self.current.as_deref().unwrap_or("")).is_some_and(|c| c.agent != "ollama") {
            self.type_in(term::Cmd::Key("Escape".into()), cx);
        }
        cx.notify();
    }

    /// Desliga a voz do agente no chat atual; o que ele estiver fazendo continua.
    /// Começa a ligação do agente, como o comando digitado, sem mexer no que está escrito no campo.
    pub fn dial(&mut self, id: &str, cx: &mut Context<Self>) {
        /// Quanto esperar o agente atender antes de deixar tentar de novo.
        const WAIT: std::time::Duration = std::time::Duration::from_secs(15);
        let Some(line) = self.store.get(id).and_then(|c| term::dial(&c.agent)) else { return };
        let id = id.to_string();
        if self.voices.contains(&id) || self.dialling.as_ref().is_some_and(|(c, _)| *c == id) {
            return;
        }
        let at = std::time::Instant::now();
        self.call_dialled(&id);
        self.open_term(&id, cx);
        if let Some(t) = self.terms.get(&id) {
            t.send(term::Cmd::Send(line.into()));
        }
        self.dialling = Some((id, at));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WAIT).await;
            let _ = this.update(cx, |this, cx| {
                if this.dialling.as_ref().is_some_and(|(_, t)| *t == at) {
                    this.dialling = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn start_voice(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.current.clone()
            && !self.busy_line(&id, cx)
        {
            self.dial(&id, cx);
        }
    }

    fn stop_voice(&mut self, cx: &mut Context<Self>) {
        self.type_in(term::Cmd::HangUp, cx);
    }

    /// Aplica um evento do agente na última resposta do chat.
    fn apply(&mut self, id: &str, ev: Ev, cx: &mut Context<Self>) {
        let Some(chat) = self.store.get_mut(id) else {
            return;
        };
        // o que vale mesmo sem resposta em andamento
        match ev {
            Ev::Menu(menu) => {
                if let Some(run) = self.running.get_mut(id) {
                    run.status = if menu.is_some() { "Waiting for you" } else { "Working" }.into();
                }
                // só o menu que o seletor pediu fecha com um clique fora, nunca um pedido de permissão
                if let Some((chat, asked)) = &self.picker
                    && chat == id
                    && (menu.is_none() || (!self.menus.contains_key(id) && asked.elapsed().as_secs() >= 5))
                {
                    self.picker = None;
                }
                match menu {
                    Some(m) => self.menus.insert(id.into(), m),
                    None => {
                        self.last_menu = self.menus.remove(id);
                        None
                    }
                };
                cx.notify();
                return;
            }
            Ev::Ready => {
                let (agent, cwd) = (chat.agent.clone(), chat.cwd.clone());
                self.load_commands(&agent, &cwd, cx);
                return;
            }
            Ev::Session(s) => {
                chat.session = Some(s);
                return;
            }
            Ev::Model(m) => {
                chat.real_model = Some(m).filter(|m| !m.is_empty()).or(chat.real_model.take());
                cx.notify();
                return;
            }
            Ev::Title(t) => {
                if name_call(chat, &t) {
                    self.save_chats(cx);
                    cx.notify();
                }
                return;
            }
            Ev::Context(n) => {
                chat.context = n;
                cx.notify();
                return;
            }
            Ev::Voice(on) => {
                if self.dialling.as_ref().is_some_and(|(c, _)| c == id) {
                    self.dialling = None;
                }
                if on {
                    self.voices.insert(id.into());
                    self.call_since.insert(id.into(), std::time::Instant::now());
                    self.call_joined(id);
                    self.keep_one_call(id, cx);
                    self.mind_floor(cx);
                    self.mind_wave(cx);
                } else {
                    self.voices.remove(id);
                    self.call_ended(id, cx);
                }
                cx.notify();
                return;
            }
            Ev::Call(call) => {
                self.calls.insert(id.into(), call);
                cx.notify();
                return;
            }
            Ev::Task(task) => {
                self.on_task(id, task, cx);
                return;
            }
            Ev::Talk(user, t) => {
                if user && chat.title.is_empty() {
                    chat.title = t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(40).collect();
                }
                let run = self.running.get_mut(id);
                add_talk(chat, user, t, run.is_some());
                if let Some(run) = run {
                    // a resposta em andamento continua num trecho novo
                    run.seg_open = false;
                }
                // na hora, mesmo no meio do trabalho: o agente pode fechar antes de gravar
                if let Err(e) = self.store.save() {
                    self.toasts.error(format!("Couldn't save the chats. {e}"));
                }
                if self.current.as_deref() == Some(id) {
                    self.follow_end();
                }
                cx.notify();
                return;
            }
            Ev::TalkNow(user, t) => {
                fix_talk(chat, user, t);
                if self.current.as_deref() == Some(id) {
                    self.follow_end();
                }
                cx.notify();
                return;
            }
            Ev::TalkWhole(user, old, t) => {
                whole_talk(chat, user, &old, t);
                if let Err(e) = self.store.save() {
                    self.toasts.error(format!("Couldn't save the chats. {e}"));
                }
                if self.current.as_deref() == Some(id) {
                    self.follow_end();
                }
                cx.notify();
                return;
            }
            Ev::TalkMore(t) => {
                more_talk(chat, &t);
                if !self.running.contains_key(id)
                    && let Err(e) = self.store.save()
                {
                    self.toasts.error(format!("Couldn't save the chats. {e}"));
                }
                cx.notify();
                return;
            }
            Ev::Spoken(t) => {
                if t.is_empty() {
                    return;
                }
                if chat.title.is_empty() {
                    chat.title = t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(40).collect();
                }
                if matches!(chat.items.last(), Some(Item::Turn { parts, .. }) if parts.is_empty()) {
                    chat.items.pop();
                }
                chat.items.push(Item::User { t, at: store::now(), voice: false, files: vec![] });
                self.running.insert(id.into(), ChatRun::new());
                self.settle.set(soon(400));
                cx.notify();
                return;
            }
            Ev::User(t) => {
                // o que foi dito na ligação já está no chat: só falta a resposta começar
                if spoken(&chat.items, &t) {
                    self.running.entry(id.into()).or_insert_with(ChatRun::new);
                    cx.notify();
                    return;
                }
                // o que saiu do input já está no chat; o resto veio do próprio terminal (voz, por exemplo)
                if !typed(&chat.items, &t) {
                    if let Some(Item::Turn { parts, .. }) = chat.items.last()
                        && parts.is_empty()
                    {
                        chat.items.pop();
                    }
                    chat.items.push(Item::User { t, at: store::now(), voice: false, files: vec![] });
                    self.running.insert(id.into(), ChatRun::new());
                }
                cx.notify();
                return;
            }
            Ev::Closed(why) => {
                self.close_term(id, cx);
                if !why.is_empty() {
                    let name = agent_name(self.store.get(id).map_or("", |c| &c.agent));
                    self.toasts.error(term::why_closed(name, &why));
                }
                self.apply(id, Ev::Done, cx);
                return;
            }
            Ev::Done if !self.running.contains_key(id) => {
                cx.notify();
                return;
            }
            Ev::Block if !self.running.contains_key(id) => return,
            // antes da primeira mensagem, avisos do terminal não viram conversa
            Ev::Info(_) | Ev::Busy if chat.empty() => return,
            _ => {}
        }
        // um aviso solto ("Call ended.") não é uma resposta: sem ninguém trabalhando, nada a encerraria
        let loose = !self.running.contains_key(id) && !ev.is_work();
        let run = self.running.entry(id.into()).or_insert_with(ChatRun::new);
        if !matches!(chat.items.last(), Some(Item::Turn { .. })) {
            chat.items.push(Item::Turn { label: chat.agent.clone(), parts: vec![], at: 0., took: 0. });
        }
        let turn = chat.items.len() - 1;
        let Some(Item::Turn { parts, .. }) = chat.items.last_mut() else {
            return;
        };
        let stopped = run.stop.load(Ordering::Relaxed);
        let writing = matches!(ev, Ev::Text(_));
        match ev {
            Ev::Text(t) => {
                run.status = "Writing".into();
                let open = self.current.as_deref() == Some(id);
                let mut reveals = self.reveals.borrow_mut();
                if run.seg_open {
                    let part = parts.len().saturating_sub(1);
                    if let Some(last) = parts.last_mut() {
                        if open {
                            reveals
                                .entry((turn, part))
                                .or_insert_with(|| reveal::Reveal::new(last.1.len()))
                                .extend(&last.1, std::time::Instant::now());
                        }
                        last.1.push_str(&t);
                    }
                } else {
                    if open {
                        reveals.insert((turn, parts.len()), reveal::Reveal::new(0));
                    }
                    parts.push(("md".into(), t));
                    run.seg_open = true;
                }
            }
            Ev::Block => run.seg_open = false,
            Ev::Status(s) => run.status = s,
            Ev::Tool(s) => {
                run.status = steps::doing(&s);
                run.seg_open = false;
                parts.push(("tool".into(), s));
            }
            Ev::Chart(c) => {
                if let Ok(json) = serde_json::to_string(&c) {
                    parts.push(("chart".into(), json));
                }
            }
            Ev::ChartDone(id, note) => {
                for (_, text) in parts.iter_mut().filter(|(kind, _)| kind == "chart") {
                    if let Ok(mut c) = serde_json::from_str::<chart::Chart>(text)
                        && c.id == id
                    {
                        c.note = Some(note.clone());
                        *text = serde_json::to_string(&c).unwrap_or_default();
                    }
                }
            }
            Ev::ToolErr(s) => {
                run.seg_open = false;
                parts.push(("tool_err".into(), s));
            }
            Ev::Info(s) => {
                run.seg_open = false;
                parts.push(("info".into(), s));
            }
            // Depois de parar, o erro do processo encerrado não interessa.
            Ev::Error(_) if stopped => {}
            Ev::Error(s) => {
                run.seg_open = false;
                parts.push(("error".into(), s));
            }
            Ev::History(h) => std::sync::Arc::make_mut(&mut chat.history).push(h),
            Ev::Done => {
                if let Some(Item::Turn { at, took, .. }) = chat.items.last_mut() {
                    *at = store::now();
                    *took = run.started.elapsed().as_secs_f64();
                }
                let Some(Item::Turn { parts, .. }) = chat.items.last_mut() else {
                    return;
                };
                if stopped {
                    parts.push(("info".into(), "Stopped".into()));
                }
                // comandos que só mexem no terminal não deixam resposta
                let failed = parts.last().is_some_and(|(k, _)| k == "error");
                let tell = !stopped && !parts.is_empty();
                if parts.is_empty() {
                    chat.items.pop();
                }
                chat.updated = store::now();
                self.running.remove(id);
                if let Err(e) = self.store.save() {
                    self.toasts.error(format!("Couldn't save the chats. {e}"));
                }
                if tell {
                    self.tell_finished(id, failed, cx);
                }
            }
            _ => {}
        }
        if loose {
            self.running.remove(id);
            if let Some(Item::Turn { at, .. }) = self.store.get_mut(id).and_then(|c| c.items.last_mut())
                && *at == 0.
            {
                *at = store::now();
            }
            if let Err(e) = self.store.save() {
                self.toasts.error(format!("Couldn't save the chats. {e}"));
            }
        }
        if self.current.as_deref() == Some(id) {
            // só acompanha o fim se a pessoa não subiu para reler
            // (o texto novo leva até 1 s para aparecer inteiro)
            self.follow_end();
            if writing {
                self.news.set(self.glide.to.get().is_finite());
                self.settle.set(soon(1400));
            }
        }
        cx.notify();
    }

    /// A resposta cresceu sozinha: acompanha o fim, se a pessoa não subiu para reler.
    pub(crate) fn follow_end(&self) {
        self.settle.set(soon(400).max(self.settle.get()));
        self.undrawn.set(self.undrawn.get().or_else(|| soon(0)));
    }

    /// Com a janela escondida nada é desenhado, e as animações do que chegou começariam todas juntas na
    /// volta: o texto já aparece inteiro, e no fim.
    fn catch_up(&self) {
        if self.undrawn.take().is_some_and(|t| t.elapsed().as_millis() > 500) {
            self.reveals.borrow_mut().clear();
            self.snap.set(soon(400));
            self.settle.set(soon(400));
        }
    }

    /// Acabou de abrir a conversa, ou de voltar para a janela: sem deslizar.
    pub(crate) fn snapping(&self) -> bool {
        self.snap.get().is_some_and(|t| std::time::Instant::now() < t)
    }

    /// Um quadro da rolagem do chat.
    fn glide_chat(&self) {
        let now = std::time::Instant::now();
        let active = |t: &std::cell::Cell<Option<std::time::Instant>>| t.get().is_some_and(|t| now < t);
        let max = f32::from(self.scroll.max_offset().y).abs();
        if active(&self.settle) {
            self.fx.keep_going();
        }
        if self.snapping() && self.glide.to.get().is_infinite() {
            // o texto ainda está sendo medido: quem acha o fim é o próprio desenho deste quadro, porque o
            // `max` daqui é o do quadro anterior
            self.scroll.scroll_to_bottom();
            self.glide.jump(max);
            self.glide.to.set(f32::INFINITY);
            return;
        }
        self.glide.follow(&self.scroll, &self.fx);
    }

    fn wheel_chat(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let max = f32::from(self.scroll.max_offset().y).abs();
        let delta = f32::from(event.delta.pixel_delta(px(ds::WHEEL_LINE)).y);
        if delta == 0. {
            return;
        }
        let to = (self.glide.to.get().min(max) - delta).clamp(0., max);
        self.snap.set(None);
        if event.delta.precise() {
            // touchpad: já vem contínuo, acompanha o dedo
            self.glide.jump(to);
            self.scroll.set_offset(point(px(0.), px(-to)));
        }
        // de volta ao fim: passa a acompanhar a resposta de novo
        self.glide.to.set(if to >= max - 1. { f32::INFINITY } else { to });
        cx.stop_propagation();
        cx.notify();
    }

    fn open_models(&mut self, agent: String, cx: &mut Context<Self>) {
        if agent != "ollama" {
            // abre o menu de modelos do próprio agente
            if self.menu().is_some() {
                self.type_in(term::Cmd::Key("Escape".into()), cx);
            } else if self.current.as_ref().is_some_and(|id| !self.running.contains_key(id)) {
                self.type_in(term::Cmd::Send("/model".into()), cx);
                self.picker = self.current.clone().map(|id| (id, std::time::Instant::now()));
            }
            return;
        }
        if self.popup == Popup::Models {
            self.popup = Popup::None;
            cx.notify();
            return;
        }
        self.popup = Popup::Models;
        self.load_models(agent, cx);
    }

    /// Os modelos locais mudaram: a lista é lida de novo.
    pub(crate) fn reload_local_models(&mut self, cx: &mut Context<Self>) {
        self.load_models("ollama".into(), cx);
    }

    /// A última lista fica à vista enquanto a nova não chega.
    fn load_models(&mut self, agent: String, cx: &mut Context<Self>) {
        if self.models.as_ref().is_none_or(|(a, _)| *a != agent) {
            self.models = Some((agent.clone(), vec![]));
        }
        self.models_loading = true;
        let task = cx.background_spawn({
            let agent = agent.clone();
            async move { backend::model_options(&agent) }
        });
        cx.spawn(async move |this, cx| {
            let list = task.await;
            let _ = this.update(cx, |me, cx| {
                me.models_loading = false;
                me.models = Some((agent, list));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn set_model(&mut self, model: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.current.clone()
            && let Some(c) = self.store.get_mut(&id)
        {
            c.model = model;
            c.real_model = None;
            let _ = self.store.save();
        }
        self.popup = Popup::None;
        self.input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn render_titlebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let d = ds(cx);
        // O botão toma o clique: a barra não deve arrastar a janela.
        let grab = |b: Stateful<Div>| {
            b.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        };
        TitleBar::new()
            .window_controls(false)
            .h(px(32.))
            .pl(px(10.))
            .pr(px(4.))
            .bg(d.surface)
            .window_top()
            .border_b_0()
            // a queda da sombra é desenhada por baixo do corpo, no render
            .shadow(d.shadow_line())
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        // marca: símbolo e "melven" em Outfit 400, já em traçado
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .mr(px(4.))
                            .child(icon("logo", 19., d.icon_active))
                            .child(icon("nome", 12., d.text_primary).w(px(49.)).h(px(12.)).mb(px(1.))),
                    )
                    .child(grab(
                        icon_button("settings", "gear", true, &d)
                            .map(|el| self.tip(el, "settings", "Settings", ds::Side::Bottom, cx))
                            .on_click(cx.listener(|this, _, _, cx| this.open_settings(0, cx))),
                    ))
                    .child(grab(
                        icon_button("help", "question", true, &d)
                            .map(|el| self.tip(el, "help", "Help (F1)", ds::Side::Bottom, cx))
                            .on_click(cx.listener(|this, _, _, cx| this.open_help(cx))),
                    ))
                    .children(self.render_update(cx)),
            )
            .child(
                div()
                    .h_flex()
                    .child(grab(
                        icon_button("min", "minimize", true, &d)
                            .on_click(cx.listener(|this, _, window, _| this.minimize(window))),
                    ))
                    .child(grab(
                        icon_button("max", "restore", true, &d).on_click(|_, window, _| window.zoom_window()),
                    ))
                    .child(grab(icon_button("close", "close", true, &d).on_click(cx.listener(|this, _, _, cx| {
                        if this.may_quit(cx) {
                            cx.quit();
                        }
                    })))),
            )
    }

    /// Sidebar recolhida: o botão de abrir fica no canto, espelho do que abre os arquivos.
    fn render_side_button(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let t = self.fx.show_after("side-show-button", self.side_shut, 240, 400).unwrap_or(0.);
        (self.side_shut && t > 0.).then(|| {
            let el = ds::icon_button_quiet("showside", "sidebar", &ds(cx))
                .mr_0()
                .map(|el| self.tip(el, "showside", "Show sidebar", ds::Side::Right, cx))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.side_shut = false;
                    cx.notify();
                }));
            div().absolute().top(px(12.)).left(px(12.)).opacity(t).child(el)
        })
    }

    /// As mensagens acima dos bichinhos; as mais antigas ficam só no chat aberto.
    fn render_items(&self, chat: &store::Chat, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let from = chat.items.len().saturating_sub(history::MOST);
        (from..chat.items.len()).filter_map(|i| self.render_item(chat, i, true, cx)).collect()
    }

    /// Um texto do chat aberto. O que já foi preparado fica guardado enquanto a conversa está aberta.
    fn kept_text(&self, at: (usize, usize), text: String, cx: &mut Context<Self>) -> TextView {
        let state = self.texts.borrow().get(&at).cloned();
        let state = match state {
            Some(state) => {
                state.update(cx, |s, cx| s.set_text(&text, cx));
                state
            }
            None => {
                let state = cx.new(|cx| TextViewState::markdown(&text, cx));
                self.texts.borrow_mut().insert(at, state.clone());
                state
            }
        };
        media::kept(&state, cx)
    }

    /// Uma mensagem da conversa, igual no chat aberto e acima dos bichinhos (`room`).
    fn render_item(&self, chat: &store::Chat, i: usize, room: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = ds(cx);
        let last = chat.items.len().saturating_sub(1);
        let run = self.running.get(&chat.id);
        {
            match chat.items.get(i)? {
                Item::User { t, at, voice, files } => {
                    let bubble = div()
                        .max_w(relative(0.8))
                        .py(px(8.))
                        .px(px(14.))
                        .rounded(px(16.))
                        .bg(d.surface_muted)
                        .text_size(px(14.))
                        .line_height(px(22.))
                        .text_color(d.text_primary)
                        .map(|el| if *voice && !room { el.child(voice_line(t.clone(), &d)) } else { el.child(t.clone()) });
                    let content = if files.is_empty() {
                        bubble.into_any_element()
                    } else {
                        let sent = self.render_sent(i, files, if room { 140. } else { 240. }, cx).max_w(relative(0.8));
                        div().v_flex().items_end().w_full().gap(px(6.)).child(sent).when(!t.is_empty(), |s| s.child(bubble)).into_any_element()
                    };
                    Some(self.message(i, true, *at, t.clone(), content, cx))
                }
                Item::Turn { parts, at, took, .. } => {
                    let busy = i == last && run.is_some();
                    let (steps, shown) = steps::split(parts, busy);
                    let mut body = div()
                        .v_flex()
                        .gap(px(8.))
                        .flex_1()
                        .min_w_0()
                        .children(self.render_steps(i, parts, &steps, *took, run.filter(|_| busy), cx));
                    if room && !busy && steps.is_empty() && shown.is_empty() {
                        return None;
                    }
                    for &j in &shown {
                        let (kind, text) = &parts[j];
                        body = body.child(match kind.as_str() {
                            "md" | "voice" if kind == "md" || room => div()
                                .text_size(px(14.))
                                .line_height(px(22.))
                                .text_color(d.text_primary)
                                .child({
                                    let mut reveals = self.reveals.borrow_mut();
                                    let new = reveals.get_mut(&(i, j)).filter(|_| self.current.as_deref() == Some(chat.id.as_str()));
                                    let fade = new.is_some();
                                    let shown = match new {
                                        // a quebra na frente dá ao fade um texto para continuar
                                        Some(r) => {
                                            let (s, done) = r.visible(text, std::time::Instant::now());
                                            if !done {
                                                self.fx.keep_going();
                                            }
                                            format!("\n{s}")
                                        }
                                        None if kind == "voice" => talk::mend_links(text),
                                        None => text.clone(),
                                    };
                                    // a imagem aparece embaixo: o lugar dela no texto não precisa de aviso
                                    let shown = if busy { shown } else { media::without_pictures(shown, &chat.cwd) };
                                    if room {
                                        media::markdown(("md", i * 1000 + j), shown, cx)
                                    } else {
                                        self.kept_text((i, j), shown, cx)
                                    }
                                    .stream_fade(fade)
                                })
                                // só no fim, quando os caminhos já chegaram inteiros
                                .when(!busy, |s| s.children(self.render_media(i * 1000 + j, text, &chat.cwd, if room { 220. } else { 420. }, cx))),
                            "chart" => match chart::render(i * 1000 + j, text, cx) {
                                Some(el) => div().min_w_0().child(el),
                                None => div().hidden(),
                            },
                            "voice" => div()
                                .text_size(px(14.))
                                .line_height(px(22.))
                                .text_color(d.text_primary)
                                .child(voice_line(self.kept_text((i, j), talk::mend_links(text), cx), &d)),
                            "error" => div()
                                .text_size(px(14.))
                                .line_height(px(22.))
                                .text_color(d.danger_text)
                                .child(text.clone()),
                            "tool_err" => div()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(d.danger_text)
                                .child(text.clone()),
                            _ => div()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(d.text_secondary)
                                .child(text.clone()),
                        });
                    }
                    let row = div()
                        .h_flex()
                        .w_full()
                        .min_w_0()
                        .items_start()
                        .gap(px(14.))
                        .child(div().mt(px(3.)).child(agent_logo(&chat.agent, true, &d)))
                        .child(body)
                        .into_any_element();
                    if busy {
                        Some(row)
                    } else {
                        let text: Vec<&str> =
                            shown.iter().filter(|&&j| ["md", "voice"].contains(&parts[j].0.as_str())).map(|&j| parts[j].1.as_str()).collect();
                        Some(self.message(i, false, *at, text.join("\n\n"), row, cx))
                    }
                }
            }
        }
    }

    /// As mensagens perto da vista; as outras são um espaço da altura delas (`flow.rs`).
    fn render_flow(&self, chat: &store::Chat, selection: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let last = chat.items.len().saturating_sub(1);
        let busy = self.running.contains_key(&chat.id);
        let opened: std::collections::HashSet<usize> =
            self.steps_open.iter().filter(|(c, _)| *c == chat.id).map(|(_, i)| *i).collect();
        let items: Vec<(u64, f32)> = chat
            .items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                use std::hash::{Hash, Hasher};
                let mut key = std::hash::DefaultHasher::new();
                (opened.contains(&i), busy && i == last).hash(&mut key);
                let size = match it {
                    Item::User { t, files, .. } => {
                        (t.len(), files.len()).hash(&mut key);
                        t.len()
                    }
                    Item::Turn { parts, took, .. } => {
                        (parts.len(), *took > 0.).hash(&mut key);
                        parts.iter().for_each(|(_, t)| t.len().hash(&mut key));
                        // o que os agentes fizeram fica fechado: conta só o último texto
                        parts.iter().rev().find(|(k, _)| k == "md").map_or(0, |(_, t)| t.len())
                    }
                };
                (key.finish(), 38. + size as f32 / 85. * 22.)
            })
            .collect();
        let seen = f32::from(self.scroll.bounds().size.height);
        let bottom = self.snapping() && self.glide.to.get().is_infinite();
        let plan = self.flow.borrow_mut().plan(
            &chat.id,
            &items,
            flow::View {
                top: self.glide.at.get(),
                height: if seen > 0. { seen } else { 1200. },
                bottom,
                selection,
                pictures: media::READY.load(Ordering::Relaxed),
            },
        );
        if plan.shift != 0. && !bottom {
            self.glide.shift(plan.shift);
            self.scroll.set_offset(point(px(0.), px(-self.glide.at.get())));
        }
        if plan.more {
            self.fx.keep_going();
        }
        // mede sem mudar nada no desenho
        let ruler = |i: usize, hidden: bool| {
            let (flow, key) = (self.flow.clone(), plan.keys[i]);
            let texts: Vec<_> = self.texts.borrow().range((i, 0)..(i + 1, 0)).map(|(_, s)| s.clone()).collect();
            canvas(
                move |bounds, window, cx| {
                    let scale = window.scale_factor();
                    let size = flow::Size {
                        key,
                        width: bounds.size.width.into(),
                        // em pixels inteiros da tela: com a fração, o texto balançava 1 px a cada medida
                        height: (f32::from(bounds.size.height) * scale).round() / scale,
                        ready: !texts.iter().any(|s| s.read(cx).is_parsing()),
                    };
                    if hidden {
                        flow.borrow_mut().hidden(i, size);
                    } else if flow.borrow_mut().drawn(i, size) {
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0()
        };
        let draw = |i: usize, hidden: bool, cx: &mut Context<Self>| {
            self.measuring.set(hidden);
            let item = self.render_item(chat, i, false, cx);
            self.measuring.set(false);
            let pictures = match &chat.items[i] {
                Item::User { files, .. } => !files.is_empty(),
                Item::Turn { parts, .. } => parts.iter().any(|(k, t)| k == "md" && media::cites(t, &chat.cwd)),
            };
            if pictures {
                self.flow.borrow_mut().has_pictures(i);
            }
            div().relative().v_flex().flex_none().w_full().children(item).child(ruler(i, hidden))
        };
        let mut out: Vec<AnyElement> = plan
            .slots
            .iter()
            .enumerate()
            .map(|(i, slot)| match slot {
                flow::Slot::Draw => draw(i, false, cx).into_any_element(),
                flow::Slot::Space(h) => div().flex_none().h(px(*h)).into_any_element(),
            })
            .collect();
        for &i in &plan.measure {
            // a mesma largura da coluna, sem ocupar lugar nem aparecer
            out.push(div().absolute().top_0().left(px(24.)).right(px(24.)).invisible().child(draw(i, true, cx)).into_any_element());
        }
        out
    }

    /// As mensagens da conversa aberta; quem a desenha é a view `thread::Thread`.
    fn render_thread(&self, selection: bool, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        let Some(chat) = self.current.as_deref().and_then(|id| self.store.get(id)) else {
            return div().into_any_element();
        };
        self.glide_chat();
        // o `TextView` prepara textos longos (mais de 4 KB) fora da tela, e a conversa apareceria sem eles:
        // ela entra já montada, em um décimo de segundo
        let long = |i: &Item| matches!(i, Item::Turn { parts, .. } if parts.iter().any(|(_, t)| t.len() > 4096));
        let opened = self.opened.get().or_else(|| soon(0));
        self.opened.set(opened);
        let since = opened.map_or(1000., |t| t.elapsed().as_millis() as f32);
        let seen = if since < 130. && chat.items.iter().any(long) { ((since - 30.) / 100.).clamp(0., 1.) } else { 1. };
        if seen < 1. {
            self.fx.keep_going();
        }
        let agent = chat.agent.clone();
        let mut thread = div()
            .v_flex()
            .gap(px(flow::GAP))
            .w_full()
            .max_w(px(688.))
            .flex_1()
            .flex_shrink_0()
            .mx_auto()
            .pt(px(flow::TOP))
            .px(px(24.))
            .pb(px(64.));
        if chat.empty() {
            thread = thread.child(
                div()
                    .v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(14.))
                    .child(agent_logo(&agent, false, &d))
                    .child(
                        div()
                            .text_size(px(20.))
                            .line_height(px(28.))
                            .text_color(d.text_strong)
                            .child(format!("What should {} work on?", agent_name(&agent))),
                    ),
            );
        }
        thread = thread.relative().children(self.render_flow(chat, selection, cx));
        // subiu mais de meia tela: um botão leva de volta ao fim
        let away = self.glide.to.get().is_finite();
        if !away {
            self.news.set(false);
        }
        let left = f32::from(self.scroll.max_offset().y).abs() + f32::from(self.scroll.offset().y);
        let far = away && left > f32::from(self.scroll.bounds().size.height) / 2.;
        let to_end = self.fx.show("to-end", far, 130).map(|t| {
            let _shade = ds::faded(t);
            div().absolute().bottom(px(12.)).left_0().right_0().flex().justify_center().child(
                ds::to_end_button("to-end", self.news.get(), &d)
                    .opacity(t)
                    // não começa uma seleção de texto
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.glide.to.set(f32::INFINITY);
                        cx.notify();
                    })),
            )
        });
        let list = div()
            .id("thread")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            // a rodinha é tratada no conteúdo, antes da rolagem seca do GPUI
            .child(
                div()
                    // com o chat no nome: senão um texto longo mostra o da conversa anterior até ficar pronto
                    .id(SharedString::from(format!("thread-{}", chat.id)))
                    .when(seen < 1., |s| s.opacity(seen))
                    .v_flex()
                    .w_full()
                    .min_h_full()
                    .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                        this.wheel_chat(event, cx)
                    }))
                    .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                        this.flow.borrow_mut().press(true);
                        cx.notify();
                    }))
                    .capture_any_mouse_up(cx.listener(|this, _, _, cx| {
                        this.flow.borrow_mut().press(false);
                        cx.notify();
                    }))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, _| this.flow.borrow_mut().press(false)))
                    .child(thread),
            );
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(list)
            // o texto some na cor do fundo antes de chegar no composer
            .child(
                div().absolute().left(px(12.)).right(px(12.)).bottom_0().h(px(56.)).flex().justify_center().child(
                    // só na coluna do chat: de ponta a ponta apagava o contorno da sidebar
                    div().w_full().max_w(px(688.)).h_full().bg(linear_gradient(
                        0.,
                        linear_color_stop(d.surface, 0.),
                        linear_color_stop(d.surface.opacity(0.), 1.),
                    )),
                ),
            )
            .children(to_end)
            .into_any_element()
    }

    fn render_chat(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(chat) = self.current.as_deref().and_then(|id| self.store.get(id)) else {
            return div().flex_1().into_any_element();
        };
        if chat.empty() && !chat.picked {
            return self.render_picker(cx).into_any_element();
        }
        let area = div()
            .v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div().absolute().inset_0().children(self.thread.clone().map(|t| {
                            AnyView::from(t).cached(StyleRefinement::default().size_full())
                        })),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .max_w(px(688.))
                    .mx_auto()
                    .px(px(24.))
                    .pb(px(24.))
                    .children(self.current.as_deref().and_then(|id| self.render_services(id, cx)))
                    .child(self.render_composer(cx)),
            );
        self.takes_files(area, cx).into_any_element()
    }

    /// Liga o tooltip do design system a um elemento: aparece 120ms depois do hover.
    fn tip(
        &self,
        el: Stateful<Div>,
        key: &str,
        text: impl Into<SharedString>,
        side: ds::Side,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let over = self.tip_over.as_deref() == Some(key);
        let shown = self.fx.show_after(&format!("tip-{key}"), over, 130, 120);
        let bubble = shown.map(|t| ds::tooltip(text.into(), side, t, &ds(cx)));
        let key = key.to_string();
        // o de copiar continua aberto no clique, para mostrar "Copied"
        let stays = key.starts_with("copy-");
        el.relative()
            .children(bubble)
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over {
                    this.tip_over = Some(key.clone());
                } else if this.tip_over.as_ref() == Some(&key) {
                    this.tip_over = None;
                }
                cx.notify();
            }))
            .when(!stays, |el| {
                el.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.tip_over = None;
                        cx.notify();
                    }),
                )
            })
    }

    /// `.ds-msg`: no hover mostra a hora acima e o botão de copiar abaixo.
    fn message(&self, i: usize, user: bool, at: f64, text: String, content: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        let group: SharedString = format!("msg-{i}").into();
        let copied = self.copied == Some(i);
        let hint = |el: Div| {
            el.absolute()
                .opacity(0.)
                .group_hover(group.clone(), |s| s.opacity(1.))
                .when(user, |s| s.right_0())
        };
        let mut wrap = div()
            .group(group.clone())
            .relative()
            // a área do hover inclui a hora e o botão, como no protótipo
            .pt(px(18.))
            .mt(px(-18.))
            .pb(px(26.))
            .mb(px(-26.))
            .w_full()
            .flex()
            .when(user, |s| s.justify_end())
            // sem isso a linha do agente cresce com o texto e vaza da coluna
            .child(if user { content } else { div().flex_1().min_w_0().child(content).into_any_element() });
        if at > 0. {
            wrap = wrap.child(
                hint(div())
                    .top_0()
                    .when(!user, |s| s.left(px(30.)))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(d.text_secondary)
                    .child(ds::when(at)),
            );
        }
        let copy = ds::icon_button(("copy", i), if copied { "check" } else { "copy" }, true, &d)
            .map(|el| self.tip(el, &format!("copy-{i}"), if copied { "Copied" } else { "Copy" }, ds::Side::Bottom, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                this.copied = Some(i);
                cx.notify();
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(std::time::Duration::from_millis(1600)).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.copied == Some(i) {
                            this.copied = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }));
        wrap.child(hint(div()).bottom(px(0.)).when(!user, |s| s.left(px(26.))).child(copy))
            .into_any_element()
    }

    /// `UsageMeter`: anel do contexto ao lado do modelo; abre sessão e semana.
    fn render_usage(&self, chat: &store::Chat, cx: &mut Context<Self>) -> impl IntoElement {
        let d = ds(cx);
        let window_size: Option<u64> = match chat.agent.as_str() {
            "claude" => Some(status::window(chat.session.as_deref())),
            "codex" => Some(272_000),
            "gemini" => Some(1_000_000),
            "ollama" => Some(backend::OLLAMA_WINDOW),
            "opencode" => Some(opencode::window()),
            _ => None,
        };
        let pct = window_size
            .map(|w| (chat.context as f32 / w as f32 * 100.).min(100.))
            .unwrap_or(0.);
        let high = pct >= 80.;
        let open = self.popup == Popup::Usage;
        let (track, fill) = (d.meter_track, if high { d.warning } else { d.text_on_muted });
        let ring = canvas(
            |_, _, _| {},
            move |b, _, window, _| {
                let c = point(b.origin.x + px(9.), b.origin.y + px(9.));
                let r = 7.;
                let mut t = PathBuilder::stroke(px(2.5));
                t.move_to(point(c.x, c.y - px(r)));
                t.arc_to(point(px(r), px(r)), px(0.), false, true, point(c.x, c.y + px(r)));
                t.arc_to(point(px(r), px(r)), px(0.), false, true, point(c.x, c.y - px(r)));
                if let Ok(p) = t.build() {
                    window.paint_path(p, track);
                }
                if pct > 0.5 {
                    let a = (pct.min(99.9) / 100.) * std::f32::consts::TAU;
                    let end = point(c.x + px(r * a.sin()), c.y - px(r * a.cos()));
                    let mut f = PathBuilder::stroke(px(2.5));
                    f.move_to(point(c.x, c.y - px(r)));
                    f.arc_to(point(px(r), px(r)), px(0.), a > std::f32::consts::PI, true, end);
                    if let Ok(p) = f.build() {
                        window.paint_path(p, fill);
                    }
                }
            },
        )
        .size(px(18.));
        let hover = d.hover;
        let tip = format!("Context {pct:.0}%");
        let btn = div()
            .id("usagebtn")
            .flex()
            .items_center()
            .justify_center()
            .size(px(32.))
            .rounded(px(10.))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .when(open, |s| s.bg(hover))
            .child(ring)
            .when(!open, |s| self.tip(s, "usage", tip, ds::Side::Top, cx))
            .on_click(cx.listener(|this, _, _, cx| {
                this.popup = if this.popup == Popup::Usage { Popup::None } else { Popup::Usage };
                let agent = this.current.as_deref().and_then(|id| this.store.get(id)).map(|c| c.agent.clone());
                if let Some(agent) = agent.filter(|_| this.popup == Popup::Usage) {
                    this.refresh_quota(&agent, cx);
                }
                cx.notify();
            }));
        let mut wrap = div().relative().flex_none().child(btn);
        if let Some(t) = self.fx.show("usage", open, 130) {
            let _shade = ds::faded(t);
            let mut pop = div()
                .id("usagepop")
                .absolute()
                .left_0()
                .w(px(248.))
                .pt(px(14.))
                .px(px(14.))
                .pb(px(16.))
                .rounded(px(14.))
                .bg(d.surface_raised)
                .shadow(d.shadow_menu())
                .occlude()
                .v_flex()
                .gap(px(14.));
            if let Some(w) = window_size {
                let k = |n: u64| format!("{}k", (n as f64 / 1000.).round());
                let note = format!(
                    "{} of {} tokens{}",
                    k(chat.context),
                    k(w),
                    if high { ", almost full" } else { "" }
                );
                pop = pop.child(settings::meter("Context", pct, &note, &d));
            }
            let mut plan = settings::usage(&chat.agent);
            let mut wait = None;
            if chat.agent == "gemini" {
                let model = chat.model.as_deref().or(chat.real_model.as_deref()).unwrap_or_default();
                plan = self.quota.of(model).map(|g| g.rows()).unwrap_or_default();
                wait = self.quota.note();
            }
            for (j, (name, p, note)) in plan.into_iter().enumerate() {
                let row = div().child(settings::meter(&name, p, &note, &d));
                pop = pop.child(if j == 0 && window_size.is_some() {
                    row.pt(px(14.)).border_t_1().border_color(d.meter_track)
                } else {
                    row
                });
            }
            if chat.agent == "ollama" {
                wait = Some("Runs on this computer, no limits.");
            }
            if let Some(note) = wait {
                pop = pop.child(div().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(note));
            }
            let pop = pop.opacity(t).bottom(px(36. - 4. * (1. - t)));
            wrap = wrap.child(deferred(pop).with_priority(1));
        }
        wrap
    }

    fn render_composer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let d = ds(cx);
        let Some(chat) = self.current.as_deref().and_then(|id| self.store.get(id)) else {
            return div();
        };
        let agent = chat.agent.clone();
        let fixed = !chat.empty();
        let working = self.running.contains_key(&chat.id);
        let empty = self.input.read(cx).value().trim().is_empty() && self.attached.get(&chat.id).is_none_or(Vec::is_empty);
        let model = chat
            .model
            .clone()
            .or(chat.real_model.clone())
            .unwrap_or_else(|| "Default".into());
        let hover = d.hover;
        let agent_btn = div()
            .id("agentbtn")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(32.))
            .rounded(px(10.))
            .child(agent_logo(&agent, true, &d))
            .map(|el| self.tip(el, "agent", agent_name(&agent).to_string(), ds::Side::Top, cx))
            .when(!fixed, |s| {
                s.cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(|this, _, window, cx| {
                        // na sala, o agente é o do bichinho: troca na janela dele
                        if let Some(pet) = this.in_room() {
                            return this.edit_pet(pet, window, cx);
                        }
                        // Ainda sem mensagens: volta a escolher o agente.
                        if let Some(id) = this.current.clone()
                            && let Some(c) = this.store.get_mut(&id)
                        {
                            c.picked = false;
                        }
                        this.focus.focus(window, cx);
                        cx.notify();
                    }))
            });
        let model_btn = div()
            .id("modelbtn")
            .h_flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(32.))
            .px(px(8.))
            .rounded(px(10.))
            .text_size(px(14.))
            .text_color(d.text_primary)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .when(self.popup == Popup::Models, |s| s.bg(hover))
            .child(model)
            .child(icon("chevron", 12., d.icon_default))
            .on_click(cx.listener({
                let agent = agent.clone();
                move |this, _, window, cx| {
                    // o teclado continua no input, que repassa as teclas ao menu
                    this.input.update(cx, |s, cx| s.focus(window, cx));
                    this.open_models(agent.clone(), cx)
                }
            }));
        let mut model_wrap = div().relative().child(model_btn);
        if let Some(t) = self.fx.show("models", self.popup == Popup::Models, 130) {
            let _shade = ds::faded(t);
            model_wrap = model_wrap.child(deferred(self.render_model_menu(&chat.model, t, cx)).with_priority(1));
        }
        let think_btn = (agent == "ollama").then(|| {
            let on = chat.think;
            div()
                .id("thinkbtn")
                .h_flex()
                .flex_none()
                .items_center()
                .h(px(32.))
                .px(px(8.))
                .rounded(px(10.))
                .text_size(px(14.))
                .text_color(if on { d.text_primary } else { d.text_secondary })
                .cursor_pointer()
                .when(on, |s| s.bg(hover))
                .when(!on, |s| s.hover(move |s| s.bg(hover)))
                .child("Think")
                .map(|el| self.tip(el, "think", if on { "Thinks before answering" } else { "Answers right away" }, ds::Side::Top, cx))
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Some(c) = this.current.clone().and_then(|id| this.store.get_mut(&id)) {
                        c.think = !c.think;
                    }
                    this.save_chats(cx);
                    this.input.update(cx, |s, cx| s.focus(window, cx));
                }))
        });
        let voice = self.voices.contains(&chat.id);
        // a ligação: o que está acontecendo, as ondas, o tempo, o mudo e o encerrar
        let call_bar = voice.then(|| {
            let call = self.calls.get(&chat.id).copied().unwrap_or_default();
            let mute = icon_button("mute", if call.mic || call.connecting { "mic" } else { "micoff" }, false, &d)
                .when(!call.mic && !call.connecting, |s| s.bg(hover))
                .map(|el| self.tip(el, "mute", if call.mic || call.connecting { "Mute" } else { "Unmute" }, ds::Side::Top, cx))
                .on_click(cx.listener(|this, _, _, cx| this.mute(cx)));
            let end = ds::icon_button_tone("stop-voice", "phone", false, true, &d)
                .map(|el| self.tip(el, "stop-voice", "Leave call", ds::Side::Top, cx))
                .on_click(cx.listener(|this, _, _, cx| this.stop_voice(cx)));
            div()
                .h_flex()
                .min_w_0()
                .items_center()
                .gap(px(2.))
                .mr(px(6.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        // é o primeiro a encolher
                        .map(|mut s| {
                            s.style().flex_shrink = Some(100.);
                            s
                        })
                        .mr(px(8.))
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(d.text_secondary)
                        .child(wave::doing(call, agent_name(&agent))),
                )
                .child(self.wave.clone())
                .child(mute)
                .child(end)
        });
        let calling = self.dialling.as_ref().is_some_and(|(c, _)| *c == chat.id);
        let call_btn = (!voice && term::dial(&agent).is_some()).then(|| {
            // as ondas são conversar; o microfone, que lembra ditado, só silencia
            icon_button("start-voice", "voice", false, &d)
                .when(calling, |s| s.bg(hover))
                .map(|el| self.tip(el, "start-voice", if calling { "Calling…" } else { "Start a voice conversation" }, ds::Side::Top, cx))
                .on_click(cx.listener(|this, _, _, cx| this.start_voice(cx)))
        });
        // com algo escrito dá para mandar mesmo com ele trabalhando
        let action = if working && (empty || agent == "ollama") {
            send_button("stop", "stop", true, &d)
                .map(|el| self.tip(el, "stop", "Stop (Esc)", ds::Side::Top, cx))
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
        } else {
            send_button("send", "send", !empty, &d)
                .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
        };
        let asking = self.menu().is_some();
        let menu = self.fx.show(&format!("term-{}", chat.id), asking, 130).and_then(|t| {
            let _shade = ds::faded(t);
            let menu = self.render_menu(self.menu().or(self.last_menu.as_ref())?, t, cx);
            // por cima da área que fecha com o clique fora
            Some(if self.picking() { deferred(menu).with_priority(1).into_any_element() } else { menu })
        });
        let slash_open = !asking && (!self.slash_matches(cx).is_empty() || self.slash_loading(cx));
        let slash = self.fx.show("slash", slash_open, 130).and_then(|t| {
            let _shade = ds::faded(t);
            self.render_slash(t, cx)
        });
        div()
            .relative()
            .children(slash)
            .p(px(14.))
            .pb(px(8.))
            .px(px(8.))
            .rounded(px(16.))
            .bg(d.surface_raised)
            .shadow(d.shadow_hover())
            .children(menu)
            .children(self.render_attached(&chat.id, cx))
            // texto de 14/20 a 8px da borda, sem o respiro próprio do Textarea
            .child(
                // XSmall já traz 4px de cada lado
                Textarea::new(&self.input)
                    .appearance(false)
                    .with_size(gpui_kit::component::Size::XSmall)
                    .px(px(4.))
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .on_paste({
                        let me = cx.weak_entity();
                        move |item, _, cx| me.update(cx, |me, cx| me.paste_attachment(item, cx)).unwrap_or(false)
                    }),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(2.))
                    .mt(px(14.))
                    .child(self.render_attach_button(cx))
                    .child(agent_btn)
                    .child(model_wrap)
                    .children(think_btn)
                    .child(self.render_usage(chat, cx))
                    .child(div().flex_1())
                    .children(call_bar)
                    .children(call_btn)
                    .child(action),
            )
    }

    /// O que o terminal pede para escolher (modelo, permissão, pasta…), com as opções clicáveis.
    fn render_menu(&self, menu: &term::Menu, t: f32, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        let hover = d.hover;
        let mono = cx.theme().mono_font_family.clone();
        if let Some(sheet) = ask::read(menu) {
            let sheet = self.render_sheet(sheet, menu.selected, cx);
            return self.menu_card(sheet, t, &d);
        }
        // uma tela que o app não entende aparece como veio
        let mut list = div().id("term-menu").v_flex().max_h(px(420.)).overflow_y_scroll();
        let link = menu.link();
        for (i, line) in menu.lines.iter().enumerate() {
            let url = link.as_ref().filter(|(at, _)| at.contains(&i)).map(|(_, url)| url.clone());
            let option = menu.options.iter().position(|o| *o == i);
            let row = div()
                .id(("term-line", i))
                .flex_none()
                .min_h(px(20.))
                .px(px(8.))
                .font_family(mono.clone())
                .text_size(px(12.))
                .line_height(px(20.))
                .whitespace_nowrap()
                .overflow_hidden()
                .text_color(if option.is_some() { d.text_primary } else { d.text_secondary })
                .child(line.clone());
            list = list.child(match option {
                Some(n) => row
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(n == menu.selected, |s| s.bg(hover))
                    .when(n != menu.selected, |s| s.hover(move |s| s.bg(hover)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.input.update(cx, |s, cx| s.focus(window, cx));
                        this.type_in(term::Cmd::Pick(n), cx)
                    })),
                None => row.when_some(url, |s, url| {
                    s.cursor_pointer()
                        .underline()
                        .text_color(d.text_primary)
                        .on_click(move |_, _, cx| cx.open_url(&url))
                }),
            });
        }
        self.menu_card(list.into_any_element(), t, &d)
    }

    fn menu_card(&self, list: AnyElement, t: f32, d: &Ds) -> AnyElement {
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(relative(1.))
            .pb(px(8. - 4. * (1. - t)))
            .opacity(t)
            .child(
                div()
                    .p(px(6.))
                    .rounded(px(14.))
                    .bg(d.surface_raised)
                    .shadow(d.shadow_menu())
                    .occlude()
                    .child(list),
            )
            .into_any_element()
    }

    fn render_model_menu(&self, current: &Option<String>, t: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let d = ds(cx);
        let mut list = div()
            .id("modelmenu")
            .absolute()
            .left_0()
            .bottom(px(40.))
            .w(px(340.))
            .max_h(px(420.))
            .overflow_y_scroll()
            .p(px(6.))
            .rounded(px(14.))
            .bg(d.surface_raised)
            .shadow(d.shadow_menu())
            .occlude()
            .child(
                menu_item("model-default", &d)
                    .child(div().flex_1().child("Default"))
                    .when(current.is_none(), |s| s.child(icon("check", 16., d.icon_default)))
                    .on_click(cx.listener(|this, _, window, cx| this.set_model(None, window, cx))),
            );
        match &self.models {
            Some((_, l)) if l.is_empty() && !self.models_loading => list = list.child(self.local_menu_note(cx)),
            Some((_, l)) if l.is_empty() => {
                list = list.child(
                    div()
                        .px(px(8.))
                        .py(px(6.))
                        .text_size(px(12.))
                        .text_color(d.text_secondary)
                        .child("Loading models…"),
                )
            }
            Some((_, l)) => {
                for (i, (id, label)) in l.iter().enumerate() {
                    let pick = id.clone();
                    list = list.child(
                        menu_item(("model", i), &d)
                            .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                            .when(current.as_deref() == Some(id), |s| {
                                s.child(icon("check", 16., d.icon_default))
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.set_model(Some(pick.clone()), window, cx)
                            })),
                    );
                }
            }
            None => {}
        }
        if !self.models_loading {
            let have = self.models.as_ref().map(|(_, l)| l.as_slice()).unwrap_or_default();
            list = list.child(self.render_downloads(have, &d, cx));
        }
        // abre para cima: entra subindo 4px
        list.opacity(t).bottom(px(40. - 4. * (1. - t)))
    }
}

/// Daqui a `ms` milissegundos.
fn soon(ms: u64) -> Option<std::time::Instant> {
    Some(std::time::Instant::now() + std::time::Duration::from_millis(ms))
}

/// Item de menu (`.ds-menu-item`).
pub fn menu_item(id: impl Into<ElementId>, d: &Ds) -> Stateful<Div> {
    menu_item_tone(id, false, d)
}

/// Item de menu vermelho (`.ds-menu-item.is-danger`).
pub fn menu_item_tone(id: impl Into<ElementId>, danger: bool, d: &Ds) -> Stateful<Div> {
    let hover = if danger { d.danger_surface } else { d.hover };
    div()
        .id(id)
        .h_flex()
        .items_center()
        .gap(px(8.))
        .w_full()
        .h(px(32.))
        .px(px(8.))
        .rounded(px(8.))
        .text_size(px(14.))
        .text_color(if danger { d.danger_text } else { d.icon_active })
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
}

pub fn kbd(keys: &str, d: &Ds) -> Div {
    div()
        .px(px(6.))
        .h(px(20.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .bg(d.surface_muted)
        .text_size(px(12.))
        .text_color(d.text_secondary)
        .child(keys.to_string())
}

pub fn label(text: &str, d: &Ds) -> Div {
    div()
        .text_size(px(14.))
        .line_height(px(20.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(d.text_strong)
        .child(text.to_string())
}

/// Diálogo centralizado sobre um véu escuro (`.ds-dialog`).
pub fn dialog(
    title: &str,
    body: impl IntoElement,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    motion: (f32, f32),
    d: &Ds,
) -> AnyElement {
    dialog_wide(title, 480., body, close, motion, d)
}

/// O mesmo, com outra largura.
pub fn dialog_wide(
    title: &str,
    width: f32,
    body: impl IntoElement,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    motion: (f32, f32),
    d: &Ds,
) -> AnyElement {
    let close = std::rc::Rc::new(close);
    let c2 = close.clone();
    let content = div()
        .v_flex()
        .flex_none()
        .p(px(24.))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .h(px(24.))
                .mb(px(24.))
                .child(div().text_size(px(16.)).font_weight(FontWeight::MEDIUM).text_color(d.text_strong).child(title.to_string()))
                .child(div().mr(px(-8.)).child(icon_button("dialog-close", "close", false, d).on_click(move |e, w, cx| close(e, w, cx)))),
        )
        .child(body);
    dialog_bare(width, content, move |e, w, cx| c2(e, w, cx), motion, d)
}

/// Só a janela e o fundo escurecido: o conteúdo desenha o próprio alto e as margens.
pub fn dialog_bare(
    width: f32,
    content: impl IntoElement,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    (fade, lift): (f32, f32),
    d: &Ds,
) -> AnyElement {
    deferred(
        div()
            .id("veil")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p(px(16.))
            .bg(d.overlay)
            .window_all()
            .occlude()
            .on_click(close)
            .opacity(fade)
            .child(
                div()
                    .id("dialog")
                    .v_flex()
                    .w_full()
                    .max_w(px(width))
                    .max_h_full()
                    .overflow_y_scroll()
                    .rounded(px(16.))
                    .bg(d.surface)
                    .shadow(d.shadow_menu())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(content)
                    .relative()
                    .top(px(8. * (1. - lift))),
            ),
    )
    .with_priority(2)
    .into_any_element()
}

impl Render for MelvenApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.catch_up();
        // O contador muda uma vez por segundo. Texto, transições e animações
        // já têm seus próprios avisos.
        if self.scene_visible(window) && !self.clock_pending && let Some(run) = self.current.as_ref().and_then(|id| self.running.get(id)) {
            self.clock_pending = true;
            let wait = 1000 - run.started.elapsed().subsec_millis();
            cx.spawn(async move |this, cx| {
                smol::Timer::after(std::time::Duration::from_millis(wait.into())).await;
                let _ = this.update(cx, |app, cx| {
                    app.clock_pending = false;
                    if app.current.as_ref().is_some_and(|id| app.running.contains_key(id)) {
                        cx.notify();
                    }
                });
            }).detach();
        }
        let folder = self.folder();
        self.sync_files(folder.as_deref(), window, cx);
        self.keep_stage_alive(window, cx);
        let d = ds(cx);
        let room = match self.in_room() {
            Some(pet) => Some(self.render_room(pet, window, cx)),
            None => self.room.on().then(|| self.render_room_empty(cx)),
        };
        // os três a cada quadro: um pode estar sumindo enquanto o outro aparece
        let room_dialogs = [self.render_pet_editor(window, cx), self.render_room_new(window, cx), self.render_room_bring(window, cx)];
        if room_dialogs.iter().all(Option::is_none) {
            self.clear_portraits(window, cx);
        }
        ds::read_corners(window, cx);
        let side = self.fx.show("side", !self.side_shut, 260);
        // na sala dos bichinhos não há pílula: os cartões já são os chats, e o lugar dela fica livre
        let rail = self.fx.show("rail", self.side_shut && room.is_none(), 260);
        let free = self.fx.show("rail-free", room.is_some(), 260).unwrap_or(0.);
        let body = if self.side.project.is_some() {
            div()
                .relative()
                .h_flex()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .on_mouse_move(cx.listener(|this, event, window, cx| this.drag_files(event, window, cx)))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.drop_files(cx)))
                // .ds-side-slot: a sidebar sai pela esquerda (margin-left -272px, 260ms)
                // e a pílula com os chats entra deslizando 16px com fade.
                .children(side.map(|v| {
                    div()
                        .flex_none()
                        .h_full()
                        .w(px(264.))
                        .ml(px(-272. * (1. - v)))
                        .child(self.render_sidebar(cx))
                }))
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .pl(px(64. * (1. - side.unwrap_or(0.)) * (1. - free)))
                        .child(room.unwrap_or_else(|| self.render_chat(cx)))
                        .children(self.render_files_button(cx)),
                )
                .children(self.render_files(window, cx))
                .children(rail.map(|t| {
                    let _shade = ds::faded(t);
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(-16. * (1. - t)))
                        .opacity(t)
                        .child(self.render_rail(cx))
                }))
                .children(self.render_side_button(cx))
                .children(self.render_calling_dot(cx))
                .into_any_element()
        } else {
            self.render_home(window, cx)
        };
        // o diálogo de workspace e de projeto abre por cima de qualquer tela
        let ws_form = self.render_workspace_form(window, cx);
        // Clique fora fecha os menus.
        let menu_open = matches!(self.popup, Popup::Models | Popup::Attach | Popup::Switcher | Popup::Usage | Popup::Calls | Popup::SideAdd | Popup::SideMenu | Popup::Sort | Popup::Update) || self.picking();
        let root = div()
            .id("root")
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::on_key))
            .capture_key_up(cx.listener(|this, e: &KeyUpEvent, _, cx| this.talk_key_up(&e.keystroke.key, cx)))
            .on_modifiers_changed(cx.listener(|this, e: &ModifiersChangedEvent, _, cx| {
                if !e.modifiers.control {
                    this.talk_stop(true, cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.talk_stop(false, cx)))
            .v_flex()
            .relative()
            .size_full()
            .bg(d.surface)
            .window_all()
            .text_color(d.text_primary)
            .font_family(ds::FONT)
            .text_size(px(14.))
            // Barra e sidebar ficam no mesmo plano: a queda da sombra da barra vai por
            // baixo do corpo (a sidebar a cobre) e a barra, com o contorno, por cima.
            // Assim a linha entre elas é uma só, de ponta a ponta.
            .when(!native_titlebar(), |s| {
                s.pt(px(32.)).child(
                    div().absolute().top_0().left_0().right_0().h(px(32.)).bg(d.surface).window_top().shadow(d.shadow_drop()),
                )
            })
            .child(body)
            .when(!native_titlebar(), |s| {
                s.child(div().absolute().top_0().left_0().right_0().child(self.render_titlebar(cx)))
                    // a pasta do workspace aberto, no meio da barra; o clique passa para ela
                    .when_some(folder.as_deref(), |s, path| {
                        s.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .h(px(32.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .max_w(relative(0.5))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis_start()
                                        .text_size(px(12.))
                                        .line_height(px(16.))
                                        .text_color(d.text_secondary)
                                        .child(workspaces::short_path(path)),
                                ),
                        )
                    })
            })
            .when(menu_open, |s| {
                s.child(
                    deferred(
                        div()
                            .id("scrim")
                            .absolute()
                            .inset_0()
                            .occlude()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    if this.picking() {
                                        // o teclado segue no campo, de onde o menu recebe as teclas
                                        window.prevent_default();
                                        this.input.update(cx, |s, cx| s.focus(window, cx));
                                        this.type_in(term::Cmd::Key("Escape".into()), cx);
                                    }
                                    this.popup = Popup::None;
                                    cx.notify();
                                }),
                            ),
                    )
                    .with_priority(0),
                )
            })
            .children(ws_form)
            .children(room_dialogs.into_iter().flatten())
            .children(self.render_make(window, cx))
            .children(self.render_confirm(cx))
            .children(self.render_pet_menu(cx))
            .children(self.render_pet_ask(cx))
            .children(self.render_call_ask(cx))
            .children(self.render_room_add(cx))
            .children(self.render_side_menu(cx))
            .children(self.render_rename(window, cx))
            .children(self.render_file_menu(cx))
            .children(self.render_files_ask(cx))
            .children(self.render_folder_menu(cx))
            .children(self.render_folder_ask(cx))
            .when_some(self.fx.show("settings", self.popup == Popup::Settings, 130), |s, t| {
                let lift = self.fx.show("settings-card", self.popup == Popup::Settings, 200).unwrap_or(0.);
                let _shade = ds::faded(t);
                s.child(self.render_settings((t, lift), window, cx))
            })
            .children(self.render_help(window, cx))
            .children(self.render_whatsnew(cx))
            .children(self.render_toasts(cx));
        // Os quadros só são redesenhados quando algo pede. Se alguma transição de
        // abrir/fechar está no meio, pede o próximo quadro (senão ela trava até o
        // mouse mexer, e o menu "pisca").
        if self.fx.take_busy() {
            window.request_animation_frame();
        }
        root
    }
}

/// `MELVEN_BARRA=nativa` usa a barra do sistema; o padrão é a barra própria do app.
fn native_titlebar() -> bool {
    std::env::var("MELVEN_BARRA")
        .map(|v| v == "nativa")
        .unwrap_or(false)
        || std::env::args().any(|a| a == "--barra-nativa")
}

/// Põe no chat uma fala da ligação. Com uma resposta em andamento, ela segue depois da fala.
fn add_talk(chat: &mut store::Chat, user: bool, t: String, working: bool) {
    let turn = |at: f64| Item::Turn { label: chat.agent.clone(), parts: vec![], at, took: 0. };
    if user {
        match chat.items.last_mut() {
            Some(Item::Turn { parts, .. }) if parts.is_empty() => {
                chat.items.pop();
            }
            Some(Item::Turn { at, .. }) if *at == 0. => *at = store::now(),
            _ => {}
        }
        chat.items.push(Item::User { t, at: store::now(), voice: true, files: vec![] });
        if working {
            chat.items.push(turn(0.));
        }
    } else {
        if !matches!(chat.items.last(), Some(Item::Turn { .. })) {
            chat.items.push(turn(if working { 0. } else { store::now() }));
        }
        if let Some(Item::Turn { parts, .. }) = chat.items.last_mut() {
            parts.push(("voice".into(), t));
        }
    }
    chat.updated = store::now();
}

/// Troca a última fala deste lado pela versão mais nova.
fn fix_talk(chat: &mut store::Chat, user: bool, new: String) {
    let last = chat.items.iter_mut().rev().find_map(|i| match i {
        Item::User { t, voice: true, .. } if user => Some(t),
        Item::Turn { parts, .. } if !user => parts.iter_mut().rev().find(|(kind, _)| kind == "voice").map(|(_, t)| t),
        _ => None,
    });
    if let Some(t) = last {
        *t = new;
    }
}

/// Numa conversa que começou por voz, a primeira fala costuma ser só um "oi": fica o título do agente,
/// a não ser que a pessoa já tenha dado um nome.
fn name_call(chat: &mut store::Chat, title: &str) -> bool {
    let spoken = chat.items.iter().find_map(|i| if let Item::User { voice, .. } = i { Some(*voice) } else { None });
    let title: String = title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
    if chat.titled || spoken != Some(true) || title.is_empty() || title == chat.title {
        return false;
    }
    chat.title = title;
    true
}

/// Troca a fala cortada pela inteira, mesmo que já haja outras depois dela.
fn whole_talk(chat: &mut store::Chat, user: bool, old: &str, new: String) {
    let cut = chat.items.iter_mut().rev().find_map(|i| match i {
        Item::User { t, voice: true, .. } if user && t == old => Some(t),
        Item::Turn { parts, .. } if !user => parts.iter_mut().rev().find(|(kind, t)| kind == "voice" && t == old).map(|(_, t)| t),
        _ => None,
    });
    if let Some(t) = cut {
        *t = new;
    }
}

/// Completa a última fala do agente.
fn more_talk(chat: &mut store::Chat, t: &str) {
    let last = chat.items.iter_mut().rev().find_map(|i| match i {
        Item::Turn { parts, .. } => parts.iter_mut().rev().find(|(kind, _)| kind == "voice"),
        _ => None,
    });
    if let Some((_, said)) = last {
        said.push(' ');
        said.push_str(t);
    }
}

/// As mensagens escritas pela pessoa, da mais nova para a mais antiga, sem repetir seguidas.
fn written(items: &[Item]) -> Vec<&str> {
    let mut all: Vec<&str> = items
        .iter()
        .rev()
        .filter_map(|i| match i {
            Item::User { t, voice: false, .. } if !t.is_empty() => Some(t.as_str()),
            _ => None,
        })
        .collect();
    all.dedup();
    all
}

/// O pedido `t` é o que a pessoa acabou de falar? Ele pode juntar várias falas seguidas.
fn spoken(items: &[Item], t: &str) -> bool {
    let users = items.iter().rev().filter_map(|i| match i {
        Item::User { t, voice, .. } => Some((t, *voice)),
        _ => None,
    });
    let mut said = String::new();
    for (line, _) in users.take_while(|(_, voice)| *voice).take(12) {
        said = format!("{line} {said}");
        if term::same(&said, t) {
            return true;
        }
    }
    false
}

/// Esta mensagem saiu do campo do app? Mandadas no meio do trabalho, elas voltam mais tarde, fora de
/// ordem ou várias numa só.
fn typed(items: &[Item], t: &str) -> bool {
    let sent: Vec<String> = items
        .iter()
        .rev()
        .filter_map(|i| match i {
            Item::User { t, voice: false, files, .. } => Some(attach::wire(t, files)),
            _ => None,
        })
        .take(12)
        .collect();
    (0..sent.len()).any(|i| {
        let mut all = String::new();
        sent[i..].iter().any(|s| {
            all = format!("{s} {all}");
            term::same(&all, t)
        })
    })
}

/// Texto dito numa ligação, com o ícone de voz na frente.
fn voice_line(t: impl IntoElement, d: &ds::Ds) -> Div {
    div()
        .flex()
        .items_start()
        .gap(px(8.))
        .min_w_0()
        .child(div().flex().flex_none().items_center().h(px(22.)).child(icon("voice", 14., d.text_secondary)))
        .child(div().min_w_0().child(t))
}

/// Liga a janela ao atalho `melven.desktop`, de onde o sistema tira o ícone.
const APP_ID: &str = "melven";

fn main() -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    cache::give_memory_back();
    let mut args: Vec<String> = std::env::args().collect();
    update::take_args(&mut args);
    store::adopt_old();
    if let Err(e) = store::keep_private() {
        eprintln!("could not protect the data folder: {e}");
    }
    term::sweep();
    if args.get(1).map(String::as_str) == Some("--comandos") {
        let cwd = std::env::current_dir()?.to_string_lossy().to_string();
        for (n, d) in term::commands(args.get(2).map_or("claude", |a| a), &cwd).unwrap_or_default() {
            println!("/{n}  {d}");
        }
        term::close_all();
        return Ok(());
    }
    // modo de teste: melven --teste <agente> "<mensagem>"…  (manda uma por vez no mesmo terminal)
    if args.get(1).map(String::as_str) == Some("--teste") {
        let cwd = std::env::current_dir()?.to_string_lossy().to_string();
        let (term, rx) = term::Term::open("teste", args.get(2).map_or("claude", |a| a), &cwd, std::env::var("SESSAO").ok());
        let mut texts = args.iter().skip(3);
        if let Some(t) = texts.next() {
            term.send(term::Cmd::Send(t.clone()));
        }
        while let Ok(ev) = rx.recv_blocking() {
            println!("{ev:?}");
            match ev {
                Ev::Done => match texts.next() {
                    Some(t) => term.send(term::Cmd::Send(t.clone())),
                    None => break,
                },
                // no teste, aceita a opção escolhida em ACEITA (a marcada, se não disser)
                Ev::Menu(Some(m)) => {
                    let n = std::env::var("ACEITA").ok().and_then(|n| n.parse().ok()).unwrap_or(m.selected);
                    term.send(term::Cmd::Pick(n));
                }
                Ev::Closed(_) => break,
                _ => {}
            }
        }
        term::close_all();
        return Ok(());
    }
    let workspace = args.into_iter().skip(1).find(|a| !a.starts_with("--"));
    // o outro Melven pode ter sido aberto de outra pasta
    let folder = workspace.as_ref().and_then(|w| std::path::absolute(w).ok()).map(|p| p.display().to_string());
    // `_lock` fica até o fim do `main`: depois da janela, o app ainda pode gravar
    let (_lock, asked) = match single::enter(&store::data_dir(), folder.as_deref()) {
        Ok(Some(first)) => (first.lock, first.asked),
        Ok(None) => return Ok(()),
        Err(e) => {
            eprintln!("Melven is already open, or its data folder can't be used: {e}");
            return Err(e);
        }
    };
    let store = Store::load(store::data_dir())?;
    gpui_kit::application()
        .with_assets(ds::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            // fechar o app fecha os agentes
            cx.on_app_quit(|_| async {
                term::close_all();
                ollama::stop();
            })
            .detach();
            ds::add_fonts(cx);
            ds::set_theme(ds::system_dark(), None, cx);
            let bounds = Some(WindowBounds::centered(None, size(px(1280.), px(820.)), cx));
            let opts = if native_titlebar() {
                WindowOptions {
                    window_bounds: bounds,
                    titlebar: Some(TitlebarOptions {
                        title: Some("Melven".into()),
                        ..Default::default()
                    }),
                    window_decorations: Some(WindowDecorations::Server),
                    app_id: Some(APP_ID.into()),
                    ..Default::default()
                }
            } else {
                WindowOptions {
                    window_bounds: bounds,
                    window_decorations: Some(WindowDecorations::Client),
                    app_id: Some(APP_ID.into()),
                    ..TitleBar::window_options()
                }
            };
            gpui_kit::open_window(opts, cx, move |window, cx| {
                window.set_window_title("Melven");
                let app = cx.new(|cx| MelvenApp::new(store, workspace, window, cx));
                let thread = cx.new(|cx| thread::Thread::new(&app, cx));
                app.update(cx, |app, _| {
                    app.thread = Some(thread);
                });
                let me = app.downgrade();
                window
                    .spawn(cx, async move |cx| {
                        while let Ok(folder) = asked.recv().await {
                            let shown = me.update_in(cx, |app, window, cx| {
                                window.activate_window();
                                if !folder.is_empty() {
                                    app.open_path(&folder, window, cx);
                                }
                            });
                            if shown.is_err() {
                                break;
                            }
                        }
                    })
                    .detach();
                let me = app.downgrade();
                cx.on_app_quit(move |cx| {
                    let _ = me.update(cx, |app, _| {
                        if let Err(e) = app.store.finish() { eprintln!("Could not finish chat archive: {e}"); }
                        // depois de tudo gravado
                        app.finish_update();
                    });
                    async {}
                }).detach();
                let me = app.downgrade();
                window.on_window_should_close(cx, move |_, cx| me.update(cx, |app, cx| app.may_quit(cx)).unwrap_or(true));
                app
            })
            .detach_and_log_err(cx);
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Item, add_talk, name_call, whole_talk, spoken, store::Chat, typed, written};

    #[test]
    fn messages_sent_meanwhile_come_back_once() {
        let user = |t: &str, voice| Item::User { t: t.into(), at: 0., voice, files: vec![] };
        let items = [user("a", false), user("também b", false), user("falado", true), user("e c", false)];
        // fora de ordem, ou as duas juntas
        assert!(typed(&items, "a") && typed(&items, "também b") && typed(&items, "também b\ne c"));
        assert!(!typed(&items, "outra") && !typed(&items, "falado") && !typed(&items, "a e c"));
    }

    #[test]
    fn the_arrow_brings_only_written_messages() {
        let user = |t: &str, voice| Item::User { t: t.into(), at: 0., voice, files: vec![] };
        let items = [user("a", false), user("b", false), user("falado", true), user("b", false), user("c", false)];
        assert_eq!(written(&items), ["c", "b", "a"]);
        assert!(written(&[]).is_empty());
    }

    #[test]
    fn a_call_goes_into_the_chat_once() {
        let mut c = Chat::default();
        add_talk(&mut c, true, "Beleza?".into(), false);
        add_talk(&mut c, false, "Beleza.".into(), false);
        add_talk(&mut c, true, "Pode remover".into(), false);
        add_talk(&mut c, true, "ele então.".into(), false);
        assert_eq!(c.items.len(), 4);
        // o pedido que o Claude Code grava depois não se repete no chat
        assert!(spoken(&c.items, "ele então."));
        assert!(spoken(&c.items, "Pode remover ele então."));
        assert!(!spoken(&c.items, "Pode remover"));
        c.items.push(Item::User { t: "ele então.".into(), at: 1., voice: false, files: vec![] });
        assert!(!spoken(&c.items, "ele então."));
    }

    #[test]
    fn the_rest_of_a_line_joins_it() {
        let mut c = Chat::default();
        add_talk(&mut c, false, "Vou verificar o".into(), true);
        if let Some(Item::Turn { parts, .. }) = c.items.last_mut() {
            parts.push(("tool".into(), "$ ls".into()));
        }
        super::more_talk(&mut c, "que houve.");
        assert!(matches!(&c.items[0], Item::Turn { parts, .. } if parts[0].1 == "Vou verificar o que houve."));
    }

    #[test]
    fn a_call_takes_the_title_the_agent_gave() {
        let start = |voice| Chat {
            title: "Oi, tudo bem?".into(),
            items: vec![Item::User { t: "Oi, tudo bem?".into(), at: 0., voice, files: vec![] }].into(),
            ..Chat::default()
        };
        let mut c = start(true);
        assert!(name_call(&mut c, "Receita de bolo") && c.title == "Receita de bolo");
        // repetido, não grava de novo
        assert!(!name_call(&mut c, "Receita de bolo") && !name_call(&mut c, " "));
        // o nome dado pela pessoa e o das conversas escritas ficam
        c.titled = true;
        assert!(!name_call(&mut c, "Outro"));
        assert!(!name_call(&mut start(false), "Receita de bolo"));
    }

    #[test]
    fn a_cut_line_is_replaced_even_with_others_after() {
        let mut c = Chat::default();
        add_talk(&mut c, false, "Vou olhar a".into(), false);
        add_talk(&mut c, true, "Tá".into(), false);
        add_talk(&mut c, false, "Pronto".into(), false);
        whole_talk(&mut c, false, "Vou olhar a", "Vou olhar a pasta".into());
        assert!(matches!(&c.items[0], Item::Turn { parts, .. } if parts[0].1 == "Vou olhar a pasta"));
        assert!(matches!(c.items.last(), Some(Item::Turn { parts, .. }) if parts[0].1 == "Pronto"));
    }

    #[test]
    fn talking_during_an_answer_keeps_it_going() {
        let mut c = Chat::default();
        c.items.push(Item::Turn { label: String::new(), parts: vec![("md".into(), "a".into())], at: 0., took: 0. });
        add_talk(&mut c, true, "Espera".into(), true);
        assert!(matches!(&c.items[2], Item::Turn { parts, at, .. } if parts.is_empty() && *at == 0.));
        add_talk(&mut c, true, "aí".into(), true);
        assert_eq!(c.items.len(), 4);
    }
}
