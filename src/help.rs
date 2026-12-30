//! A ajuda: o "?" da barra do topo (ou F1) abre um diálogo com os tópicos de um lado e, do outro, a página
//! do escolhido, com fotos das telas.
//!
//! Um assunto novo é mais um `Topic` em `TOPICS`. As fotos são do app de verdade, com dados inventados, e
//! são fotos do app, refeitas quando uma tela muda.
use crate::ds::{self, Ds, Variant, button, ds, icon, icon_button};
use crate::settings::veil;
use crate::wheel::Wheel;
use crate::{MelvenApp, Popup, kbd};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::sync::{Arc, LazyLock};

/// Largura de uma foto na página.
const WIDE: f32 = 640.;
/// Largura da lista de tópicos, e a margem de cada lado da página.
const SIDE: f32 = 220.;
const EDGE: f32 = 28.;

struct Topic {
    /// o grupo que começa neste tópico
    group: &'static str,
    icon: &'static str,
    name: &'static str,
    title: &'static str,
    lead: &'static str,
    parts: &'static [Part],
    /// o botão que leva até lá: o texto e a seção do Settings
    go: Option<(&'static str, usize)>,
}

/// Um pedaço da página. Nos textos, `*assim*` é o nome de um botão ou de um lugar do app.
#[derive(Default)]
struct Part {
    title: &'static str,
    text: &'static str,
    /// feitos em ordem
    steps: &'static [&'static str],
    /// (o que faz, as teclas ou o comando)
    keys: &'static [(&'static str, &'static str)],
    photo: Option<Photo>,
}

const NONE: Part = Part { title: "", text: "", steps: &[], keys: &[], photo: None };

#[rustfmt::skip]
const TOPICS: &[Topic] = &[
    Topic {
        group: "Getting started", icon: "logo", name: "What is Melven", go: None,
        title: "One place for all your agents",
        lead: "Melven brings Claude, Antigravity, Codex and Ollama into the same window. You write or talk, they work on the files of your project, and you see everything they do.",
        parts: &[
            Part { photo: Some(Photo::Room), ..NONE },
            Part { title: "How it works", text: "Melven does not replace the agents: it runs the ones already installed on this computer, with your own account. What each one can do, and how much you can use it, depends on your plan with them.", ..NONE },
            Part { title: "Your first five minutes", steps: &[
                "Check that your agents are signed in, in *Settings › Agents*.",
                "Create a workspace, and in it a project that points to a folder.",
                "Start a chat, choose who you want to work with and say what you need.",
                "When you have two or more chats, put them together in a room.",
            ], ..NONE },
        ],
    },
    Topic {
        group: "", icon: "agents", name: "Connect your agents", go: Some(("Open Agents", 1)),
        title: "Connect your agents",
        lead: "Each agent is a program of its own. Once it is installed and signed in, Melven finds it by itself.",
        parts: &[
            Part { photo: Some(Photo::Agents), ..NONE },
            Part { title: "Sign in", steps: &[
                "Install the agent, following the instructions on its own site: Claude Code, Codex, Antigravity CLI or Ollama.",
                "Open *Settings › Agents*. The ones that still need you are under *Not signed in*.",
                "Click *Sign in*. A terminal opens and takes you through it.",
            ], ..NONE },
            Part { title: "See how much you have used", text: "Click an agent in the list to see your account, your plan, the usage limits and the models you can choose. Ollama runs on this computer, so it has no account and no limits.", ..NONE },
        ],
    },
    Topic {
        group: "", icon: "dash", name: "Overview", go: None,
        title: "Make your Overview",
        lead: "The Overview is a page you build by asking. Say what you want to see, and an agent makes the card.",
        parts: &[
            Part { title: "Make a card", steps: &[
                "Open *Overview*, above *Recent*, and say what you want: a goal, your spending, how much of each agent you have used.",
                "Look at the preview and ask for changes until you like it.",
                "Click *Add card*.",
            ], ..NONE },
            Part { title: "Your numbers", text: "Type them in *Values*. They stay on this computer: the agent gets the names of the rows, not the numbers. What you write in the conversation does go to the agent.", ..NONE },
            Part { title: "Prices", text: "Ask for the dollar, Bitcoin or a stock and the card gets the price from AwesomeAPI or brapi. Most stocks need a free brapi key, typed in *Values*. Anything else, the agent chosen in the card's window looks up on the web when you click refresh. Only the name of the asset leaves this computer.", ..NONE },
            Part { title: "Over time", text: "Ask for a chart over time and pick two weeks, three months or a year. The past of a total uses the amounts you have today, so it doesn't count what you bought or sold.", ..NONE },
            Part { title: "What it uses", text: "Making or changing a card uses a little of the agent's plan, and so does a price an agent looks up. Looking at the page doesn't.", ..NONE },
        ],
    },
    Topic {
        group: "", icon: "grid", name: "Workspaces and projects", go: None,
        title: "Workspaces and projects",
        lead: "A workspace groups projects that belong together, like a client or a product. A project is a folder on your computer, and it keeps its own chats and rooms.",
        parts: &[
            Part { photo: Some(Photo::Home), ..NONE },
            Part { title: "Create a project", steps: &[
                "Click the *+* next to *Workspaces* and give the workspace a name.",
                "Click *New project* and choose the folder where the work is.",
                "Pick a color or an image, so you can tell it apart at a glance.",
            ], ..NONE },
            Part { title: "Good to know", text: "Right-click a project, a room or a chat to see what you can do with it, like rename or delete. Deleting a project from Melven never deletes the folder. With *Add project*, at the bottom of the sidebar, you can work on two projects side by side.", ..NONE },
        ],
    },
    Topic {
        group: "Working with agents", icon: "chat", name: "Chats", go: None,
        title: "Start a chat",
        lead: "Each chat is with one agent and remembers what you talked about. You can have as many as you want, all working at the same time.",
        parts: &[
            Part { photo: Some(Photo::Picker), ..NONE },
            Part { title: "Choose who you want to work with", text: "Click the balloon with a *+*, next to *Chats*, and choose the agent. The model is the name under the message box: click it to change. The small ring beside it shows how full the chat is and how much of your plan you have used.", ..NONE },
            Part { title: "Send pictures and files", text: "Use the *+* in the message box, drop files on the chat, or paste a screenshot with Ctrl+V.", photo: Some(Photo::Attach), ..NONE },
            Part { title: "Commands", text: "Type */* to see what you can ask for: the commands of Melven come first, then the ones of the agent.", photo: Some(Photo::Slash), ..NONE },
            Part { title: "While it works", text: "You can keep writing: the agent reads your message as soon as it can. When it needs permission or an answer, the question appears right above the message box.", keys: &[("Stop the answer", "Esc"), ("Bring back a message you sent", "↑")], ..NONE },
        ],
    },
    Topic {
        group: "", icon: "pets", name: "Rooms", go: None,
        title: "Bring agents together in a room",
        lead: "A room puts up to five chats side by side, even from different projects of the same workspace. You see who is working, who has finished and who needs you.",
        parts: &[
            Part { photo: Some(Photo::NewRoom), ..NONE },
            Part { title: "Create a room", steps: &[
                "Click the face with a *+*, next to *Chats*.",
                "Give it a name and choose the chats that will be in it.",
                "Click *Create room*. To bring in one more later, use *Add chat*.",
            ], ..NONE },
            Part { title: "Talk to each one", text: "Click a companion, or press its number, and the message box is now with that agent. The others keep working.", photo: Some(Photo::Room), keys: &[("Choose the first to the fifth", "Ctrl 1 … 5")], ..NONE },
            Part { title: "Good to know", text: "Agents in a room do not read each other: each one follows its own chat. A chat is in one room at a time, and taking it out does not delete it. *Customize* changes the name and the color of a companion.", ..NONE },
        ],
    },
    Topic {
        group: "", icon: "mic", name: "Voice", go: None,
        title: "Talk instead of typing",
        lead: "Claude, Antigravity and Codex can have a spoken conversation with you, using their own voice. What is said is also written in the chat.",
        parts: &[
            Part { photo: Some(Photo::Voice), ..NONE },
            Part { title: "In a room: hold to talk", steps: &[
                "Hold Ctrl and the number of the agent, or hold the click on it.",
                "Wait for *Listening*. The first time takes a few seconds, while the call connects.",
                "Speak, and let go when you finish. The agent answers out loud.",
            ], keys: &[("Hold to talk to the first to the fifth", "Ctrl 1 … 5")], ..NONE },
            Part { title: "In a room: choose who hears you", text: "In the list, each agent on the call has its own microphone. Click it so that agent stops hearing you, or hears you again; the others stay as they are. With more than one listening, all of them may answer, one at a time. While you hold Ctrl and a number, only that agent hears you, and the microphones go back when you let go.", ..NONE },
            Part { title: "In a chat: start a call", text: "Click the sound waves next to the send button, or type the command of the agent. While the call is on, the microphone button mutes you and the red phone leaves the call.", photo: Some(Photo::Call), keys: &[("Claude", "/voice call"), ("Antigravity", "/voice live"), ("Codex", "/voice")], ..NONE },
            Part { title: "Leaving the chat", text: "The call goes on when you open another screen. The list shows who is in it, with a green ring around who is speaking, and the panel at the bottom of the sidebar has *Mute* and *Leave*. Click a face or the name to go back. A room is a single call, so leaving it hangs up for everyone.", ..NONE },
            Part { title: "One call at a time", text: "If you call someone else during a call, Melven asks first: bring both into the same room, or leave and start the new call.", ..NONE },
            Part { title: "Good to know", text: "With more than one agent on a call, they take turns to speak. Ollama has no voice of its own: write to it.", ..NONE },
        ],
    },
    Topic {
        group: "Tools", icon: "folder", name: "Files and terminal", go: None,
        title: "Files and terminal",
        lead: "The panel on the right has what you need to follow the work without leaving Melven. Open it with the button in the top right corner.",
        parts: &[
            Part { photo: Some(Photo::Files), ..NONE },
            Part { title: "Files", text: "Click a file to read or edit it. A dot marks what changed since the last commit. You can also drag a file from the list to the chat. To see files like *.env*, right-click the list and turn on *Show hidden files*.", keys: &[("Save the file", "Ctrl S"), ("Format the file", "Shift Alt F")], ..NONE },
            Part { title: "Terminal", text: "A terminal in the folder of the project, for your own commands. Open more than one with the *+*. The agents do not see what happens in it.", photo: Some(Photo::Terminal), keys: &[("Copy", "Ctrl Shift C"), ("Paste", "Ctrl Shift V")], ..NONE },
        ],
    },
    Topic {
        group: "", icon: "branch", name: "Source Control", go: None,
        title: "Review and save the work",
        lead: "Source Control shows what you and your agents changed, line by line, before you keep it.",
        parts: &[
            Part { photo: Some(Photo::Changes), ..NONE },
            Part { title: "Commit your changes", steps: &[
                "Open *Source Control* in the panel and click a file to see what changed.",
                "Check the files you want to keep.",
                "Write a short message and click *Commit*.",
                "Click *Push*, at the bottom, to send it to your server. When there is something new there, the button becomes *Pull*.",
            ], ..NONE },
            Part { title: "Branches", text: "The name at the bottom of the panel is the current branch. Click it to switch to another one or to create a new one.", ..NONE },
            Part { title: "No Git yet?", text: "If the folder does not use Git, click *Start Git*. It creates a repository there and does not touch your files.", ..NONE },
        ],
    },
    Topic {
        group: "", icon: "globe", name: "Browser", go: Some(("Open Browser settings", 2)),
        title: "See your page while it is made",
        lead: "Open a site, or the page that is running on your computer, right beside the chat.",
        parts: &[
            Part { photo: Some(Photo::Browser), ..NONE },
            Part { title: "Open a page", text: "Choose *Browser* in the panel and type an address, like example.com or localhost:3000. Links in a chat open here too.", keys: &[("Open a link in your own browser", "Ctrl click")], ..NONE },
            Part { title: "Your logins", text: "Sites you sign in to here are kept only inside Melven, apart from your normal browser. You can erase them in *Settings › Browser*.", ..NONE },
        ],
    },
    Topic {
        group: "More", icon: "appearance", name: "Make it yours", go: Some(("Open Appearance", 0)),
        title: "Make it yours",
        lead: "Choose light or dark, and who stands for each chat in a room.",
        parts: &[
            Part { photo: Some(Photo::Appearance), ..NONE },
            Part { title: "Companions", text: "In *Settings › Appearance*, choose *Orbs* or *Pets*. In a room, *Customize* changes one of them: its name, its color and, for pets, the shape and what it wears.", ..NONE },
        ],
    },
    Topic {
        group: "", icon: "keyboard", name: "Keyboard shortcuts", go: None,
        title: "Keyboard shortcuts",
        lead: "The ones worth knowing by heart.",
        parts: &[
            Part { title: "Anywhere", keys: &[("Open this help", "F1"), ("Close what is open", "Esc"), ("Go back to the projects", "Ctrl G")], ..NONE },
            Part { title: "Workspaces and projects", keys: &[("Search", "Ctrl K"), ("Move between cards", "↑ ↓ ← →"), ("Open the chosen one", "Enter"), ("New project, or new workspace", "N")], ..NONE },
            Part { title: "Chat", keys: &[("Send", "Enter"), ("New line", "Shift Enter"), ("Stop the answer", "Esc"), ("Bring back a message you sent", "↑"), ("Paste a screenshot", "Ctrl V"), ("Commands", "/")], ..NONE },
            Part { title: "Room", keys: &[("Choose an agent", "Ctrl 1 … 5"), ("Talk to an agent", "Hold Ctrl 1 … 5")], ..NONE },
            Part { title: "Panel", keys: &[("Save the file", "Ctrl S"), ("Format the file", "Shift Alt F"), ("Copy in the terminal", "Ctrl Shift C"), ("Paste in the terminal", "Ctrl Shift V")], ..NONE },
        ],
    },
];

macro_rules! photos {
    ($($name:ident $file:literal $w:literal $h:literal),* $(,)?) => {
        #[derive(Clone, Copy)]
        enum Photo { $($name),* }
        /// O tamanho de cada uma, para o lugar dela já estar guardado enquanto abre.
        const SIZES: &[(f32, f32)] = &[$(($w, $h)),*];
        /// Clara e escura.
        static MADE: LazyLock<Vec<[Arc<Image>; 2]>> = LazyLock::new(|| vec![$([
            Arc::new(Image::from_bytes(ImageFormat::Webp, include_bytes!(concat!("../assets/help/", $file, "-light.webp")).to_vec())),
            Arc::new(Image::from_bytes(ImageFormat::Webp, include_bytes!(concat!("../assets/help/", $file, "-dark.webp")).to_vec())),
        ]),*]);
    };
}
photos!(
    Home "home" 1280. 560., Agents "agents" 760. 420., Appearance "appearance" 760. 480., Slash "slash" 700. 430.,
    Attach "attach" 700. 160., Files "files" 616. 400., Changes "changes" 616. 300., Browser "browser" 616. 420.,
    Terminal "terminal" 616. 250., Room "room" 1016. 690., NewRoom "newroom" 760. 460., Picker "picker" 1000. 470.,
    Voice "voice" 1016. 620., Call "call" 656. 106.,
);

#[derive(Default)]
pub struct Help {
    /// o tópico aberto; fica guardado para a próxima vez
    at: usize,
    before: usize,
    /// quantas vezes a página trocou (reinicia a animação dela)
    turn: usize,
    /// de que lado a página entra: 1 de baixo, -1 de cima, 0 só aparece
    motion: f32,
    scroll: ScrollHandle,
    /// a rodinha da página e a da lista
    wheel: Wheel,
    side: Wheel,
    /// as fotos foram desenhadas e ainda ocupam a placa de vídeo
    held: std::cell::Cell<bool>,
}

/// O texto sem os `*`, e onde ficam os trechos entre eles.
fn marks(text: &str) -> (String, Vec<std::ops::Range<usize>>) {
    let (mut out, mut found) = (String::new(), vec![]);
    for (i, piece) in text.split('*').enumerate() {
        let from = out.len();
        out.push_str(piece);
        if i % 2 == 1 {
            found.push(from..out.len());
        }
    }
    (out, found)
}

fn rich(text: &str, d: &Ds) -> StyledText {
    let (text, found) = marks(text);
    let strong = HighlightStyle { color: Some(d.text_strong), font_weight: Some(FontWeight::MEDIUM), ..Default::default() };
    StyledText::new(text).with_highlights(found.into_iter().map(|r| (r, strong)))
}

fn prose(text: &str, d: &Ds) -> Div {
    div().text_size(px(14.)).line_height(px(22.)).text_color(d.text_on_muted).child(rich(text, d))
}

/// Uma tecla em cada caixinha; um comando ou uma palavra inteira fica junto.
fn keys_of(keys: &str, d: &Ds) -> Div {
    let one = keys.starts_with('/');
    let row = div().h_flex().flex_none().items_center().gap(px(4.));
    let pieces: Vec<&str> = if one { vec![keys] } else { keys.split(' ').collect() };
    row.children(pieces.into_iter().map(|k| match k {
        "…" | "Hold" | "click" => div().text_size(px(12.)).text_color(d.text_secondary).child(k.to_string()),
        k => kbd(k, d).min_w(px(20.)).justify_center(),
    }))
}

impl MelvenApp {
    pub fn open_help(&mut self, cx: &mut Context<Self>) {
        self.popup = Popup::Help;
        self.selects.close();
        self.help.before = self.help.at;
        self.help.motion = 0.;
        self.help.turn += 1;
        self.help.scroll = ScrollHandle::new();
        self.help.wheel = Wheel::default();
        cx.notify();
    }

    fn close_help(&mut self, cx: &mut Context<Self>) {
        self.popup = Popup::None;
        cx.notify();
    }

    fn show_topic(&mut self, i: usize, cx: &mut Context<Self>) {
        let i = i.min(TOPICS.len() - 1);
        if i != self.help.at {
            self.help.before = self.help.at;
            self.help.motion = if i > self.help.at { 1. } else { -1. };
            self.help.at = i;
            self.help.turn += 1;
            self.help.scroll = ScrollHandle::new();
            // o que faltava rolar era da página anterior
            self.help.wheel = Wheel::default();
            cx.notify();
        }
    }

    /// F1 abre e fecha. Com a ajuda aberta, as setas trocam de tópico e nenhuma tecla chega ao que está atrás.
    pub fn help_key(&mut self, stroke: &Keystroke, cx: &mut Context<Self>) -> Option<bool> {
        let open = self.popup == Popup::Help;
        match stroke.key.as_str() {
            "f1" if open => self.close_help(cx),
            // um diálogo aberto continua sendo dele
            "f1" if self.popup == Popup::None && !self.home.asking() && !stroke.modifiers.modified() => self.open_help(cx),
            _ if !open => return None,
            "escape" => self.close_help(cx),
            "down" | "right" => self.show_topic(self.help.at + 1, cx),
            "up" | "left" => self.show_topic(self.help.at.saturating_sub(1), cx),
            _ => {}
        }
        Some(true)
    }

    pub fn render_help(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.popup == Popup::Help;
        let Some(fade) = self.fx.show("help", open, 130) else {
            if self.help.held.take() {
                for photo in MADE.iter().flatten() {
                    photo.clone().remove_asset(cx);
                }
            }
            return None;
        };
        let lift = self.fx.show("help-card", open, 200).unwrap_or(0.);
        let d = ds(cx);
        let _shade = ds::faded(fade);
        self.help.held.set(true);
        let at = self.help.at;
        let topic = &TOPICS[at];
        let motion = self.help.motion;
        // numa janela estreita as fotos encolhem junto
        let wide = (ds::inside(window).0 - 32. - SIDE - 2. * EDGE).clamp(200., WIDE);
        let page = div()
            .id(("help-page", self.help.turn))
            .track_scroll(&self.help.scroll)
            .size_full()
            .overflow_y_scroll()
            .child(self.render_topic(topic, wide, &d, cx))
            .with_animation(("help-in", self.help.turn), if motion == 0. { ds::fade() } else { ds::slide() }, move |el, t| {
                el.opacity(t).top(px(16. * motion * (1. - t)))
            });
        let step = |id: &'static str, to: Option<usize>, cx: &mut Context<Self>| {
            let Some(to) = to.filter(|i| *i < TOPICS.len()) else { return div().into_any_element() };
            let next = to > at;
            let (strong, name) = (d.text_primary, div().child(TOPICS[to].name));
            let arrow = |glyph| icon(glyph, 14., d.icon_default);
            div()
                .id(id)
                .h_flex()
                .items_center()
                .gap(px(8.))
                .h(px(32.))
                .text_size(px(13.))
                .text_color(d.text_secondary)
                .hover(move |s| s.text_color(strong))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.show_topic(to, cx)))
                .map(|s| if next { s.child(name).child(arrow("caret")) } else { s.child(arrow("back")).child(name) })
                .into_any_element()
        };
        let foot = div()
            .h_flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(px(52.))
            .px(px(EDGE))
            .border_t_1()
            .border_color(d.divider)
            .child(step("help-back", at.checked_sub(1), cx))
            .child(step("help-next", Some(at + 1), cx));
        let card = div()
            .id("help-card")
            .flex()
            .w_full()
            .max_w(px(SIDE + WIDE + 2. * EDGE))
            .h(px(680.))
            .max_h_full()
            .rounded(px(16.))
            .bg(d.surface)
            .shadow(d.shadow_menu())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(self.render_help_side(&d, cx))
            .child(
                div()
                    .relative()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(div().relative().flex_1().min_h_0().overflow_hidden().child(self.help.wheel.layer()).child(page))
                    .child(foot)
                    .child(
                        div()
                            .absolute()
                            .top(px(16.))
                            .right(px(16.))
                            .rounded(px(8.))
                            .bg(d.surface)
                            .child(icon_button("help-close", "close", false, &d).on_click(cx.listener(|this, _, _, cx| this.close_help(cx)))),
                    ),
            );
        Some(veil(card, &d, (fade, lift), cx.listener(|this, _, _, cx| this.close_help(cx))))
    }

    fn render_help_side(&self, d: &Ds, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let at = self.help.at;
        let mut list = div().relative().v_flex();
        // onde cada linha começa: os títulos dos grupos ocupam lugar entre elas
        let (mut y, mut tops) = (0., vec![]);
        for (i, topic) in TOPICS.iter().enumerate() {
            if !topic.group.is_empty() {
                y += 34.;
                list = list.child(
                    div().h(px(34.)).pt(px(12.)).px(px(8.)).text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(topic.group),
                );
            }
            tops.push(y);
            y += 32.;
            let on = i == at;
            let primary = d.text_primary;
            list = list.child(
                div()
                    .id(("help-topic", i))
                    .relative()
                    .h_flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(32.))
                    .px(px(8.))
                    .rounded(px(8.))
                    .text_size(px(13.))
                    .text_color(if on { d.text_primary } else { d.text_on_muted })
                    .hover(move |s| s.text_color(primary))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.show_topic(i, cx)))
                    .child(icon(topic.icon, 16., if on { d.icon_active } else { d.icon_default }))
                    .child(topic.name),
            );
        }
        // o destaque desliza de um tópico ao outro, como no Settings
        let (from, to) = (tops[self.help.before.min(tops.len() - 1)], tops[at]);
        let thumb = div()
            .absolute()
            .left_0()
            .right_0()
            .h(px(32.))
            .rounded(px(8.))
            .bg(if d.dark { rgb(0x2e2e2e).into() } else { d.surface })
            .shadow(d.shadow_selected())
            .with_animation(("help-thumb", self.help.turn), ds::slide(), move |el, t| el.top(px(from + (to - from) * t)));
        let list = div()
            .id("help-side")
            .size_full()
            .overflow_y_scroll()
            .pt(px(24.))
            .px(px(8.))
            .pb(px(12.))
            .child(
                div().ml(px(8.)).text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::MEDIUM).text_color(d.text_strong).child("Help"),
            )
            // o destaque vem antes das linhas, para ficar por baixo delas
            .child(div().relative().mt(px(4.)).child(thumb).child(list));
        div()
            .relative()
            .flex_none()
            .w(px(SIDE))
            .h_full()
            .rounded_l(px(16.))
            .bg(d.surface_side)
            .border_r_1()
            .border_color(d.divider)
            .child(self.help.side.layer())
            .child(list)
    }

    fn render_topic(&self, topic: &'static Topic, wide: f32, d: &Ds, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let go = topic.go.map(|(label, section)| {
            div().h_flex().mt(px(16.)).child(
                button("help-go", label, None, Variant::Secondary, d).on_click(cx.listener(move |this, _, _, cx| this.open_settings(section, cx))),
            )
        });
        let head = div()
            .v_flex()
            .pr(px(40.))
            .child(div().text_size(px(22.)).line_height(px(30.)).font_weight(FontWeight::MEDIUM).text_color(d.text_strong).child(topic.title))
            .child(prose(topic.lead, d).mt(px(6.)))
            .children(go);
        div()
            .v_flex()
            .px(px(EDGE))
            .pt(px(24.))
            .pb(px(32.))
            .child(head)
            .children(topic.parts.iter().map(|part| render_part(part, wide, d)))
    }
}

fn render_part(part: &Part, wide: f32, d: &Ds) -> Div {
    let steps = part.steps.iter().enumerate().map(|(i, step)| {
        let number = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(22.))
            .rounded_full()
            .bg(d.surface_muted)
            .text_size(px(12.))
            .text_color(d.text_primary)
            .child((i + 1).to_string());
        div().flex().items_start().gap(px(12.)).child(number).child(prose(step, d).flex_1().min_w_0())
    });
    let keys = part.keys.iter().enumerate().map(|(i, (what, keys))| {
        div()
            .h_flex()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .h(px(36.))
            .when(i > 0, |s| s.border_t_1().border_color(d.divider))
            .text_size(px(14.))
            .text_color(d.text_on_muted)
            .child(*what)
            .child(keys_of(keys, d))
    });
    let photo = part.photo.map(|photo| {
        let (w, h) = SIZES[photo as usize];
        div()
            .flex_none()
            .w(px(wide))
            .rounded(px(15.))
            .border_1()
            .border_color(d.divider)
            .bg(d.surface_side)
            .child(img(MADE[photo as usize][d.dark as usize].clone()).w(px(wide - 2.)).h(px((wide - 2.) * h / w)).rounded(px(14.)).object_fit(ObjectFit::Fill))
    });
    div()
        .v_flex()
        .mt(px(28.))
        .gap(px(12.))
        .when(!part.title.is_empty(), |s| {
            s.child(div().text_size(px(15.)).line_height(px(22.)).font_weight(FontWeight::MEDIUM).text_color(d.text_strong).child(part.title))
        })
        .when(!part.text.is_empty(), |s| s.child(prose(part.text, d).when(!part.title.is_empty(), |s| s.mt(px(-8.)))))
        .when(!part.steps.is_empty(), |s| s.child(div().v_flex().gap(px(10.)).children(steps)))
        .when(!part.keys.is_empty(), |s| s.child(div().v_flex().children(keys)))
        .children(photo)
}

#[cfg(test)]
mod tests {
    use super::{MADE, SIZES, TOPICS, marks};

    #[test]
    fn names_between_stars_are_marked() {
        let (text, found) = marks("Click *New project* and *Create*.");
        assert_eq!(text, "Click New project and Create.");
        assert_eq!(found.iter().map(|r| &text[r.clone()]).collect::<Vec<_>>(), ["New project", "Create"]);
    }

    #[test]
    fn the_pages_are_whole() {
        assert!(!TOPICS[0].group.is_empty());
        for topic in TOPICS {
            let texts = topic.parts.iter().flat_map(|p| p.steps.iter().copied().chain([p.text]));
            for text in texts.chain([topic.lead]) {
                assert_eq!(text.matches('*').count() % 2, 0, "{text}");
            }
        }
    }

    #[test]
    fn photos_have_the_size_kept_for_them() {
        for (pair, (w, h)) in MADE.iter().zip(SIZES) {
            for photo in pair {
                let made = image::load_from_memory(photo.bytes()).unwrap();
                assert_eq!((made.width() as f32, made.height() as f32), (*w, *h));
            }
        }
    }
}
