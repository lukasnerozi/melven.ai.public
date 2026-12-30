//! Diálogo de Settings: Appearance, Agents, Browser e About.
//!
//! Uma configuração nova é mais uma linha: `block` é o grupo (título e linha fina, sem caixa) e
//! `option` é a linha (nome, uma frase e o controle à direita).
use crate::ds::{self, WindowCorners, Ds, Variant, agent_logo, agent_name, button, ds, icon, icon_button};
use crate::{AGENTS, Popup, MelvenApp, backend, filetype, pets::{self, Kind, orbs}};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashMap;
use std::path::PathBuf;

const SOURCE: &str = "https://github.com/lukasnerozi/melven.ai.public";
/// Quantas bibliotecas vão no app, contando as que vêm dentro das outras. `publico/licencas.py` confere.
const LIBRARIES: usize = 611;
/// As principais: o nome, o que cada uma faz no app e a licença. A lista toda é o `THIRD_PARTY.md`.
const BUILT_WITH: [(&str, &str, &str); 10] = [
    ("GPUI Kit", "Draws the whole interface", "Apache-2.0"),
    ("Alacritty Terminal", "Runs each agent behind its chat", "Apache-2.0"),
    ("ureq", "Prices, updates and local models", "MIT or Apache-2.0"),
    ("Smol", "Work in the background", "MIT or Apache-2.0"),
    ("Serde and toml", "Read and save your chats and settings", "MIT or Apache-2.0"),
    ("image and zune-jpeg", "Photos and the browser picture", "MIT or Apache-2.0"),
    ("flate2 and roxmltree", "Spreadsheets you attach", "MIT or Apache-2.0"),
    ("sha2, base64 and tempfile", "Files kept whole and safe", "MIT or Apache-2.0"),
    ("Phosphor, Material and Symbols", "Icons", "MIT"),
    ("Adwaita Sans", "The letters you are reading", "OFL-1.1"),
];

/// Os logins do navegador do painel, na tela que os apaga.
#[derive(Default, Clone, Copy, PartialEq)]
pub enum Logins {
    #[default]
    Kept,
    /// pediu para apagar: falta confirmar
    Sure,
    Erasing,
    Erased,
    Failed,
}

#[derive(Default)]
pub struct Settings {
    /// 0 = Appearance, 1 = Agents, 2 = Browser, 3 = About
    pub section: usize,
    /// a seção de antes, de onde o destaque desliza
    pub before: usize,
    pub logins: Logins,
    /// página de um agente aberta dentro de Agents
    pub agent: Option<&'static str>,
    /// quantas vezes o diálogo abriu ou trocou de seção (reinicia as animações)
    pub turn: usize,
    /// quantas vezes o diálogo abriu (anima a entrada)
    pub opened: usize,
    /// cada página começa do alto
    scroll: ScrollHandle,
    wheel: crate::wheel::Wheel,
    /// como a página entra: 1 da direita (abrir agente), -1 da esquerda (voltar), 0 só fade
    pub motion: i8,
    /// modelos por agente, com os níveis de cada um; `None` enquanto a lista não chega
    models: HashMap<&'static str, Option<Vec<(String, String)>>>,
    /// (e-mail, plano) por agente, lidos ao abrir: os arquivos são grandes para ler a cada quadro
    accounts: HashMap<&'static str, (String, String)>,
}

fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}

/// O CLI do agente está instalado e com login feito?
pub fn signed_in(agent: &str) -> bool {
    let h = home();
    match agent {
        "claude" => h.join(".claude/.credentials.json").exists(),
        "codex" => h.join(".codex/auth.json").exists(),
        "gemini" => h.join(".gemini/antigravity-cli/settings.json").exists(),
        "opencode" => installed(agent),
        _ => which("ollama"),
    }
}

pub fn which(bin: &str) -> bool {
    std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .any(|d| std::path::Path::new(d).join(bin).exists())
}

/// (e-mail, plano) da conta do agente, quando o CLI guarda isso.
fn account(agent: &str) -> (String, String) {
    let read = |p: PathBuf| {
        std::fs::read_to_string(p)
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
    };
    let h = home();
    match agent {
        "claude" => {
            let email = read(h.join(".claude.json"))
                .and_then(|v| v["oauthAccount"]["emailAddress"].as_str().map(String::from));
            let plan = read(h.join(".claude/.credentials.json"))
                .and_then(|v| v["claudeAiOauth"]["subscriptionType"].as_str().map(String::from));
            (
                email.unwrap_or_else(|| "Signed in".into()),
                plan.map(|p| format!("Claude {}", capital(&p))).unwrap_or_default(),
            )
        }
        "codex" => {
            // O id_token é um JWT; o e-mail está no payload.
            let token = read(h.join(".codex/auth.json"))
                .and_then(|v| v["tokens"]["id_token"].as_str().map(String::from));
            let claims = token.and_then(|t| {
                let part = t.split('.').nth(1)?;
                let bytes = base64url(part)?;
                serde_json::from_slice::<serde_json::Value>(&bytes).ok()
            });
            let email = claims
                .as_ref()
                .and_then(|c| c["email"].as_str().map(String::from));
            let plan = claims.as_ref().and_then(|c| {
                c["https://api.openai.com/auth"]["chatgpt_plan_type"]
                    .as_str()
                    .map(|p| format!("ChatGPT {}", capital(p)))
            });
            (email.unwrap_or_else(|| "Signed in".into()), plan.unwrap_or_default())
        }
        "gemini" => ("Signed in".into(), String::new()),
        "opencode" => ("Uses your Ollama models".into(), "Optional".into()),
        _ => ("This computer".into(), "Runs locally, no limits".into()),
    }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

fn base64url(s: &str) -> Option<Vec<u8>> {
    let table = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::new();
    let (mut buf, mut bits) = (0u32, 0);
    for &c in s.as_bytes() {
        if c == b'=' {
            break;
        }
        buf = (buf << 6) | table(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// Uso da conta (sessão de 5h e semana), do próprio Claude (`status`) ou das conversas que o Codex grava (`codex_limits`).
pub fn usage(agent: &str) -> Vec<(String, f32, String)> {
    let key = match agent {
        "claude" | "codex" => agent,
        _ => return vec![],
    };
    let saved = || {
        let text = std::fs::read_to_string(crate::store::data_dir().join("limits.json")).ok()?;
        Some(serde_json::from_str::<serde_json::Value>(&text).ok()?[key].clone())
    };
    // vem do próprio agente; o arquivo antigo só serve até a primeira conversa
    let Some(v) = (if key == "claude" { crate::status::limits() } else { crate::codex_limits::limits() }).or_else(saved) else {
        return vec![];
    };
    [("Session", "5h"), ("Week", "7d")]
        .into_iter()
        .filter_map(|(name, k)| {
            let pair = v[k].as_array()?;
            let n = |i: usize| pair.get(i).and_then(|x| x.as_f64()).unwrap_or(0.);
            Some(limit_row(name, n(0) as f32, Some(n(1))))
        })
        .collect()
}

/// Uma linha do medidor: nome, quanto foi usado e quando zera (`None`: o prazo ainda não começou).
pub fn limit_row(name: &str, pct: f32, resets: Option<f64>) -> (String, f32, String) {
    let Some(at) = resets else {
        return (name.into(), pct.min(100.), if pct > 0. { String::new() } else { "Not used yet".into() });
    };
    let now = crate::store::now();
    // o prazo passou: o número era do período anterior
    if at <= now {
        return (name.into(), 0., "Reset".into());
    }
    let left = (at - now) as u64;
    let note = if left < 86400 {
        format!("Resets in {}h {:02}m", left / 3600, left % 3600 / 60)
    } else {
        format!("Resets {}", day(at as u64))
    };
    (name.into(), pct.min(100.), note)
}

/// "Sat, 7 PM" no fuso da pessoa. Guardado: a tela se redesenha muitas vezes com o mesmo prazo.
fn day(at: u64) -> String {
    static KNOWN: std::sync::Mutex<Vec<(u64, String)>> = std::sync::Mutex::new(vec![]);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, s)) = known.iter().find(|(t, _)| *t == at) {
        return s.clone();
    }
    let text = std::process::Command::new("date")
        .args(["-d", &format!("@{at}"), "+%a, %-I %p"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    known.truncate(15);
    known.insert(0, (at, text.clone()));
    text
}

/// Onde a pessoa instala o CLI do agente.
fn install_page(agent: &str) -> &'static str {
    match agent {
        "claude" => "https://code.claude.com/docs/en/setup",
        "codex" => "https://developers.openai.com/codex/cli",
        "gemini" => "https://antigravity.google",
        "opencode" => "https://opencode.ai/docs",
        _ => "https://ollama.com/download",
    }
}

pub fn installed(agent: &str) -> bool {
    if agent == "opencode" {
        return crate::opencode::program().is_some();
    }
    which(if agent == "gemini" { "agy" } else { agent })
}

fn login_command(agent: &str) -> Option<&'static str> {
    match agent {
        "claude" => Some("claude auth login"),
        "codex" => Some("codex login"),
        "gemini" => Some("agy login"),
        _ => None,
    }
}

/// Os terminais conhecidos, e como cada um recebe o comando a rodar. O primeiro que houver é usado.
const TERMINALS: [(&str, &[&str]); 12] = [
    ("xdg-terminal-exec", &[]),
    ("ptyxis", &["--new-window", "--"]),
    ("gnome-terminal", &["--"]),
    ("kgx", &["--"]),
    ("konsole", &["-e"]),
    ("xfce4-terminal", &["-x"]),
    ("kitty", &[]),
    ("alacritty", &["-e"]),
    ("foot", &[]),
    ("wezterm", &["start", "--"]),
    ("x-terminal-emulator", &["-e"]),
    ("xterm", &["-e"]),
];

/// Abre um comando interativo num terminal da máquina; `false` se nenhum abriu.
fn in_terminal(command: &str) -> bool {
    TERMINALS.iter().filter(|(bin, _)| which(bin)).any(|(bin, args)| {
        let mut c = std::process::Command::new(bin);
        let Ok(mut child) = c.args(*args).args(command.split(' ')).spawn() else { return false };
        std::thread::spawn(move || child.wait());
        true
    })
}

/// Junta os níveis do mesmo modelo: "Gemini Neon (Low)" e "Gemini Neon (High)" são uma linha só.
fn levels(names: Vec<String>) -> Vec<(String, String)> {
    let rank = |level: &str| ["Minimal", "Low", "Medium", "High", "XHigh", "Max"].iter().position(|l| *l == level).unwrap_or(9);
    let mut all: Vec<(String, Vec<String>)> = vec![];
    for full in names {
        let split = full.strip_suffix(')').and_then(|s| s.rsplit_once(" ("));
        let (name, level) = split.map_or((full.clone(), None), |(name, level)| (name.to_string(), Some(level.to_string())));
        match all.iter_mut().find(|(n, _)| *n == name) {
            Some((_, list)) => list.extend(level),
            None => all.push((name, level.into_iter().collect())),
        }
    }
    all.into_iter()
        .map(|(name, mut list)| {
            list.sort_by_key(|l| rank(l));
            (name, list.join(", "))
        })
        .collect()
}

impl MelvenApp {
    pub(crate) fn read_accounts(&mut self) {
        self.settings.accounts = AGENTS.into_iter().filter(|a| signed_in(a)).map(|a| (a, account(a))).collect();
    }

    pub fn open_settings(&mut self, section: usize, cx: &mut Context<Self>) {
        self.popup = Popup::Settings;
        self.selects.close();
        self.settings.section = section;
        self.settings.before = section;
        self.settings.logins = Logins::Kept;
        self.settings.agent = None;
        self.settings.turn += 1;
        self.settings.opened += 1;
        self.settings.motion = 0;
        self.settings.scroll = ScrollHandle::new();
        self.settings.wheel = Default::default();
        self.read_accounts();
        cx.notify();
    }

    fn open_agent_page(&mut self, agent: &'static str, cx: &mut Context<Self>) {
        self.settings.agent = Some(agent);
        self.settings.motion = 1;
        self.settings.turn += 1;
        self.settings.scroll = ScrollHandle::new();
        self.settings.wheel = Default::default();
        self.read_accounts();
        self.refresh_quota(agent, cx);
        // uma lista que veio vazia é pedida de novo
        if self.settings.models.get(agent).is_none_or(|m| m.as_ref().is_some_and(|m| m.is_empty())) {
            self.settings.models.insert(agent, None);
            let task = cx.background_spawn(async move { backend::model_options(agent) });
            cx.spawn(async move |this, cx| {
                let list = task.await;
                let _ = this.update(cx, |me, cx| {
                    me.settings.models.insert(agent, Some(levels(list.into_iter().map(|(_, label)| label).collect())));
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn close_agent_page(&mut self) {
        self.settings.agent = None;
        self.settings.motion = -1;
        self.settings.turn += 1;
        self.settings.scroll = ScrollHandle::new();
        self.settings.wheel = Default::default();
    }

    /// Esc dentro do Settings: volta da página do agente ou fecha.
    pub fn settings_escape(&mut self, cx: &mut Context<Self>) {
        if self.selects.close() {
            cx.notify();
            return;
        }
        if self.settings.agent.is_some() {
            self.close_agent_page();
        } else {
            self.popup = Popup::None;
        }
        cx.notify();
    }

    pub fn render_settings(&self, enter: (f32, f32), window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        let s = &self.settings;
        let side = self.render_settings_side(cx).into_any_element();
        let pane = match (s.section, s.agent) {
            (0, _) => self.render_appearance(cx).into_any_element(),
            (2, _) => self.render_browser(cx).into_any_element(),
            (3, _) => self.render_about(cx).into_any_element(),
            (_, None) => self.render_agents(cx).into_any_element(),
            (_, Some(a)) => self.render_agent_page(a, cx).into_any_element(),
        };
        // Entrada da página (.ds-panel): fade de 130ms; abrir um agente desliza 20px
        // da direita e voltar desliza da esquerda, em 260ms.
        let motion = s.motion as f32;
        let anim = if s.motion == 0 { ds::fade() } else { ds::slide() };
        let pane = div()
            .relative()
            .v_flex()
            .size_full()
            .child(self.render_settings_title(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    // o fundo das linhas passa um pouco da margem
                    .mx(px(-8.))
                    .child(s.wheel.layer())
                    .child(
                        div()
                            .id(("settings-page", s.turn))
                            .track_scroll(&s.scroll)
                            .size_full()
                            .px(px(8.))
                            .pb(px(20.))
                            .overflow_y_scroll()
                            .child(pane),
                    ),
            )
            .with_animation(("settings-pane", s.turn), anim, move |el, t| {
                el.opacity(t).left(px(20. * motion * (1. - t)))
            });
        let card = div()
            .id("settings-card")
            .flex()
            .w_full()
            .max_w(px(760.))
            .h(px(600.))
            .max_h_full()
            .rounded(px(16.))
            .bg(d.surface)
            .shadow(d.shadow_menu())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(side)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pt(px(24.))
                    .px(px(28.))
                    .child(pane)
                    .child(
                        div().absolute().top(px(20.)).right(px(20.)).child(
                            icon_button("settings-close", "close", false, &d).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.popup = Popup::None;
                                    cx.notify();
                                },
                            )),
                        ),
                    ),
            );
        let _ = window;
        veil(card, &d, enter, cx.listener(|this, _, _, cx| {
            this.popup = Popup::None;
            cx.notify();
        }))
    }

    fn render_settings_side(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let d = ds(cx);
        let section = self.settings.section;
        let item = |i: usize, label: &'static str, glyph: &'static str, cx: &mut Context<Self>| {
            let on = section == i;
            let primary = d.text_primary;
            div()
                .id(("settings-side", i))
                .relative()
                .h_flex()
                .items_center()
                .gap(px(8.))
                .h(px(32.))
                .mb(px(2.))
                .px(px(8.))
                .rounded(px(8.))
                .text_size(px(14.))
                .text_color(if on { d.text_primary } else { d.text_on_muted })
                .hover(move |s| s.text_color(primary))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.settings.section != i || this.settings.agent.is_some() {
                        this.settings.before = this.settings.section;
                        this.settings.section = i;
                        this.settings.logins = Logins::Kept;
                        this.settings.agent = None;
                        this.settings.motion = 0;
                        this.settings.turn += 1;
                        this.settings.scroll = ScrollHandle::new();
                        this.settings.wheel = Default::default();
                        this.read_accounts();
                        cx.notify();
                    }
                }))
                .child(icon(
                    &if on && !["globe", "info"].contains(&glyph) { format!("{glyph}fill") } else { glyph.to_string() },
                    16.,
                    if on { d.icon_active } else { d.icon_default },
                ))
                .child(label)
        };
        // .ds-side-thumb: desliza 34px entre as opções
        let to = 34. * section as f32;
        let from = 34. * self.settings.before as f32;
        let thumb = div()
            .absolute()
            .left(px(8.))
            .right(px(8.))
            .h(px(32.))
            .rounded(px(8.))
            .bg(if d.dark { rgb(0x2e2e2e).into() } else { d.surface })
            .shadow(d.shadow_selected())
            .with_animation(("settings-thumb", section), ds::slide(), move |el, t| {
                el.top(px(62. + from + (to - from) * t))
            });
        div()
            .relative()
            .flex_none()
            .w(px(184.))
            .pt(px(24.))
            .px(px(8.))
            .pb(px(8.))
            .rounded_l(px(16.))
            .bg(d.surface_side)
            .child(div().absolute().right_0().top_0().bottom_0().w(px(1.)).bg(d.divider))
            .child(
                div()
                    .ml(px(8.))
                    .mb(px(14.))
                    .text_size(px(16.))
                    .line_height(px(24.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(d.text_strong)
                    .child("Settings"),
            )
            .child(thumb)
            .child(item(0, "Appearance", "appearance", cx))
            .child(item(1, "Agents", "agents", cx))
            .child(item(2, "Browser", "globe", cx))
            .child(item(3, "About", "info", cx))
    }

    fn render_appearance(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let d = ds(cx);
        let dark = d.dark;
        let theme = self.select(
            "theme",
            &["Light", "Dark"],
            dark as usize,
            |i| Some(icon(if i == 1 { "moon" } else { "sun" }, 16., d.icon_default).into_any_element()),
            |_, i, window, cx| ds::set_theme(i == 1, Some(window), cx),
            cx,
        );
        // cada pacote mostra um ícone dele
        let icons = self.select(
            "editor-icons",
            &filetype::PACKS.map(|p| p.name()),
            filetype::PACKS.iter().position(|p| *p == filetype::pack()).unwrap_or(0),
            |i| Some(filetype::icon_of(filetype::PACKS[i], "index.html", false, false, dark).into_any_element()),
            |this, i, _, _| {
                filetype::choose(filetype::PACKS[i]);
                this.save_panel();
            },
            cx,
        );
        let kind = pets::kind();
        let companions = self.select(
            "companions",
            &pets::OFFERED.map(Kind::name),
            pets::OFFERED.iter().position(|k| *k == kind).unwrap_or(0),
            |i| Some(icon(pets::OFFERED[i].icon(false), 16., d.icon_default).into_any_element()),
            |this, i, _, _| {
                pets::choose(pets::OFFERED[i]);
                this.save_panel();
            },
            cx,
        );
        let style = (kind == Kind::Orbs).then(|| {
            self.select(
                "orb-style",
                &orbs::names(),
                orbs::chosen(),
                |i| Some(img(ImageSource::Render(orbs::thumb(i, dark))).size(px(18.)).into_any_element()),
                |this, i, _, _| {
                    orbs::choose(i);
                    this.save_panel();
                },
                cx,
            )
        });
        // só inglês por enquanto, como no protótipo
        let language = self.select("language", &["English"], 0, |_| None, |_, _, _, _| {}, cx);
        let mut rooms = vec![option("Companions", "Who stands for each chat in a room.", companions, &d)];
        rooms.extend(style.map(|style| option("Orb style", "How the orbs are drawn.", style, &d)));
        div()
            .v_flex()
            .child(block(
                "Interface",
                true,
                vec![
                    option("Theme", "Light or dark colors for the whole app.", theme, &d),
                    option("Language", "The language of menus and buttons.", language, &d),
                ],
                &d,
            ))
            .child(block("Rooms", false, rooms, &d))
            .child(block("Files", false, vec![option("Editor icons", "The icons next to file names.", icons, &d)], &d))
    }

    /// O navegador do painel: apagar os logins, em dois cliques.
    fn render_browser(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let d = ds(cx);
        let logins = self.settings.logins;
        let (note, label) = match logins {
            Logins::Kept => ("Kept only inside Melven. Your normal browser is never touched.", "Erase logins"),
            Logins::Sure => ("This signs you out of every site opened in the panel.", "Erase now"),
            Logins::Erasing => ("Erasing…", "Erase logins"),
            Logins::Erased => ("Logins erased.", "Erase logins"),
            Logins::Failed => ("Could not erase the logins. Try again.", "Erase logins"),
        };
        let erase = button("browser-erase", label, None, Variant::Secondary, &d).on_click(cx.listener(|this, _, _, cx| {
            match this.settings.logins {
                Logins::Erasing => {}
                Logins::Sure => this.forget_logins(cx),
                _ => this.settings.logins = Logins::Sure,
            }
            cx.notify();
        }));
        block("Logins", true, vec![option("Signed-in sites", note, erase, &d)], &d)
    }

    /// O que é o Melven, a versão e as bibliotecas que ele usa.
    fn render_about(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let d = ds(cx);
        let text = |t: &'static str| div().max_w(px(500.)).mb(px(8.)).text_size(px(14.)).line_height(px(20.)).text_color(d.text_secondary).child(t);
        let news = button("about-news", "What's new", None, Variant::Secondary, &d).on_click(cx.listener(|this, _, _, cx| this.show_news(cx)));
        let open = |id: &'static str, label: &'static str, url: String| button(id, label, None, Variant::Secondary, &d).on_click(move |_, _, cx| cx.open_url(&url));
        let line = || div().mt(px(16.)).pt(px(14.)).border_t_1().border_color(d.divider);
        let mut used: Vec<Div> = BUILT_WITH.iter().map(|(name, what, license)| option(name, what, small(license, &d), &d)).collect();
        used.push(option(
            "All libraries",
            &format!("{LIBRARIES} open source libraries, counting the ones these use"),
            open("about-all", "See the list", format!("{SOURCE}/blob/main/THIRD_PARTY.md")),
            &d,
        ));
        div()
            .v_flex()
            .child(text("Melven brings your AI agents into one window. You talk to Claude Code, Codex, Antigravity, Ollama and OpenCode, by text or voice, and see everything they do in your projects."))
            .child(text("It is free and open source. Your chats stay on this computer."))
            .child(
                line()
                    .child(option(concat!("Version ", env!("CARGO_PKG_VERSION")), "", news, &d))
                    .child(option("Source code", "GPL-3.0 license", open("about-source", "Open GitHub", SOURCE.into()), &d)),
            )
            .child(block("Built with", false, used, &d))
    }

    /// O nome da página, no alto e fora da rolagem; na de um agente, com o botão de voltar.
    fn render_settings_title(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let d = ds(cx);
        let title = match self.settings.agent.filter(|_| self.settings.section == 1) {
            Some(agent) => agent_name(agent).to_string(),
            None => ["Appearance", "Agents", "Browser", "About"][self.settings.section.min(3)].into(),
        };
        let back = self.settings.agent.filter(|_| self.settings.section == 1).map(|agent| {
            let back = icon_button("agent-back", "back", false, &d).ml(px(-8.)).on_click(cx.listener(|this, _, _, cx| {
                this.close_agent_page();
                cx.notify();
            }));
            div().h_flex().items_center().gap(px(8.)).child(back).child(agent_logo(agent, false, &d))
        });
        div()
            .h_flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(24.))
            .mb(px(16.))
            .text_size(px(16.))
            .line_height(px(24.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(d.text_strong)
            .children(back)
            .child(title)
    }

    /// O que falta para usar este agente: instalar ou entrar na conta.
    fn agent_action(&self, agent: &'static str, d: &Ds, cx: &mut Context<Self>) -> (AnyElement, &'static str) {
        let id = ("agent-login", agent_index(agent));
        if !installed(agent) {
            let go = button(id, "Install", None, Variant::Secondary, d).on_click(move |_, _, cx| cx.open_url(install_page(agent)));
            return (go.into_any_element(), "Not installed on this computer.");
        }
        let Some(cmd) = login_command(agent) else { return (div().into_any_element(), "") };
        let go = button(id, "Sign in", None, Variant::Secondary, d).on_click(cx.listener(move |this, _, _, cx| {
            // O login dos CLIs é interativo: roda num terminal.
            if !in_terminal(cmd) {
                this.toasts.error(format!("Couldn't find a terminal. Open yours and run “{cmd}”."));
                cx.notify();
            }
        }));
        (go.into_any_element(), "Sign in to use it here.")
    }

    /// A lista da primeira tela: os agentes, com o que já está pronto e o que falta.
    pub(crate) fn render_welcome_agents(&self, cx: &mut Context<Self>) -> Div {
        let d = ds(cx);
        let rows = AGENTS.into_iter().map(|agent| {
            let ready = signed_in(agent) && installed(agent);
            let (end, note) = if ready {
                let ok = div().h_flex().items_center().gap(px(6.)).child(icon("check", 14., d.success)).child(small("Ready", &d));
                (ok.into_any_element(), if ["ollama", "opencode"].contains(&agent) { "Runs on this computer, no account." } else { "Signed in." })
            } else {
                self.agent_action(agent, &d, cx)
            };
            option(agent_name(agent), note, end, &d).pl(px(46.)).pr(px(8.)).child(agent_mark(agent, &d).when(!ready, |s| s.opacity(0.5)))
        });
        let rows: Vec<_> = rows.collect();
        div().v_flex().children(rows)
    }

    fn render_agents(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let d = ds(cx);
        let (ready, locked): (Vec<_>, Vec<_>) = AGENTS.into_iter().partition(|a| signed_in(a));
        let mut page = div().v_flex();
        if !ready.is_empty() {
            let rows = ready.iter().map(|&agent| {
                let (email, plan) = self.settings.accounts.get(agent).cloned().unwrap_or_else(|| ("Signed in".into(), String::new()));
                let hover = d.hover;
                let end = div().h_flex().items_center().gap(px(10.)).child(small(&plan, &d)).child(icon("caret", 14., d.icon_default));
                option(agent_name(agent), &email, end, &d)
                    .id(("agent-open", agent_index(agent)))
                    .mx(px(-8.))
                    .pl(px(46.))
                    .pr(px(8.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_agent_page(agent, cx)))
                    .child(agent_mark(agent, &d))
                    .into_any_element()
            });
            let rows: Vec<_> = rows.collect();
            page = page.child(block("On this computer", true, rows, &d));
        }
        if !locked.is_empty() {
            let rows = locked.iter().map(|&agent| {
                let (action, note) = self.agent_action(agent, &d, cx);
                option(agent_name(agent), note, action, &d).mx(px(-8.)).pl(px(46.)).pr(px(8.)).child(agent_mark(agent, &d).opacity(0.5)).into_any_element()
            });
            let rows: Vec<_> = rows.collect();
            page = page.child(block("Not set up yet", ready.is_empty(), rows, &d));
        }
        page
    }

    /// A tela de um agente: só os grupos que ele tem.
    fn render_agent_page(&self, agent: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        let d = ds(cx);
        let (email, plan) = self.settings.accounts.get(agent).cloned().unwrap_or_else(|| ("Signed in".into(), String::new()));
        let mut page = div().v_flex().child(block("Account", true, vec![option(&email, &plan, div(), &d)], &d));
        let mut plans = vec![("Usage".to_string(), usage(agent))];
        if agent == "gemini" {
            plans = self.quota.groups.iter().map(|g| (format!("Usage · {}", g.name), g.rows())).collect();
            if let Some(note) = self.quota.note() {
                page = page.child(block("Usage", false, vec![plain(note, "", &d)], &d));
            }
        }
        for (title, rows) in plans.into_iter().filter(|(_, rows)| !rows.is_empty()) {
            let rows = rows.into_iter().map(|(name, pct, note)| option(&name, &note, bar(pct, &d), &d)).collect();
            page = page.child(block(&title, false, rows, &d));
        }
        let models = match self.settings.models.get(agent) {
            Some(Some(list)) => list.iter().map(|(name, levels)| plain(name, levels, &d)).collect(),
            _ => vec![plain("Loading…", "", &d)],
        };
        if !models.is_empty() {
            page = page.child(block("Models", false, models, &d));
        }
        page
    }
}

fn agent_index(agent: &str) -> usize {
    AGENTS.iter().position(|a| *a == agent).unwrap_or(0)
}

fn small(text: &str, d: &Ds) -> Div {
    div().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(text.to_string())
}

/// O logo fica antes do nome, no espaço que a linha guarda para ele.
fn agent_mark(agent: &str, d: &Ds) -> Div {
    div().absolute().left(px(8.)).top_0().bottom_0().flex().items_center().child(agent_logo(agent, false, d))
}

/// Um grupo de linhas: título, e uma linha fina antes dele se não for o primeiro.
fn block<E: IntoElement>(title: &str, first: bool, rows: Vec<E>, d: &Ds) -> Div {
    div()
        .v_flex()
        .when(!first, |s| s.mt(px(16.)).pt(px(18.)).border_t_1().border_color(d.divider))
        .child(
            div()
                .mb(px(4.))
                .text_size(px(14.))
                .line_height(px(20.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(d.text_primary)
                .child(title.to_string()),
        )
        .children(rows)
}

/// Uma configuração: o nome, uma frase embaixo e o controle à direita.
fn option(label: &str, note: &str, control: impl IntoElement, d: &Ds) -> Div {
    div()
        .relative()
        .h_flex()
        .items_center()
        .gap(px(16.))
        .min_h(px(52.))
        .py(px(6.))
        .child(
            div()
                .v_flex()
                .flex_1()
                .min_w_0()
                .child(div().truncate().text_size(px(14.)).line_height(px(20.)).text_color(d.text_primary).child(label.to_string()))
                .when(!note.is_empty(), |s| s.child(small(note, d))),
        )
        .child(div().flex_none().child(control))
}

/// Uma linha baixa, só para ler: um modelo e os níveis dele.
fn plain(name: &str, note: &str, d: &Ds) -> Div {
    div()
        .h_flex()
        .items_center()
        .gap(px(16.))
        .min_h(px(32.))
        .child(div().flex_1().min_w_0().truncate().text_size(px(14.)).line_height(px(20.)).text_color(d.text_primary).child(name.to_string()))
        .child(small(note, d).flex_none())
}

/// A barra de uso e a porcentagem.
fn bar(pct: f32, d: &Ds) -> Div {
    let fill = div().h_full().w(relative(pct / 100.)).rounded(px(2.)).bg(if pct >= 80. { d.warning } else { d.action });
    div()
        .h_flex()
        .items_center()
        .gap(px(12.))
        .child(div().w(px(180.)).h(px(4.)).rounded(px(2.)).bg(d.meter_track).overflow_hidden().child(fill))
        .child(div().w(px(36.)).text_right().text_size(px(13.)).text_color(d.text_secondary).child(format!("{pct:.0}%")))
}

/// `.ds-usage-row`: nome, porcentagem, barra de 4px e nota.
pub fn meter(name: &str, pct: f32, note: &str, d: &Ds) -> impl IntoElement {
    let high = pct >= 80.;
    div()
        .v_flex()
        .flex_1()
        .child(
            div()
                .h_flex()
                .justify_between()
                .text_size(px(14.))
                .text_color(d.text_primary)
                .child(name.to_string())
                .child(format!("{pct:.0}%")),
        )
        .child(
            div()
                .h(px(4.))
                .my(px(6.))
                .rounded(px(2.))
                .bg(d.meter_track)
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(pct / 100.))
                        .rounded(px(2.))
                        .bg(if high { d.warning } else { d.action }),
                ),
        )
        .child(div().text_size(px(12.)).text_color(d.text_secondary).child(note.to_string()))
}

/// Véu escuro com o cartão no centro; entra com fade e uma leve escala.
pub fn veil(
    card: impl IntoElement + 'static,
    d: &Ds,
    (fade, lift): (f32, f32),
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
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
                    .relative()
                    .w_full()
                    .flex()
                    .justify_center()
                    .top(px(8. * (1. - lift)))
                    .child(card),
            ),
    )
    .with_priority(2)
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::levels;

    #[test]
    fn the_levels_of_a_model_share_a_line() {
        let names = ["Gemini Neon (High)", "Gemini Neon (XHigh)", "Gemini Neon (Low)", "Opus", "Orchestrator (Neon)", "Orchestrator (Carbon)", "qwen3:8b"];
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            levels(names.map(String::from).to_vec()),
            [pair("Gemini Neon", "Low, High, XHigh"), pair("Opus", ""), pair("Orchestrator", "Neon, Carbon"), pair("qwen3:8b", "")]
        );
    }
}
