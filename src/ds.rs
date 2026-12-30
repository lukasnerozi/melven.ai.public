//! Design system: cores, sombras, medidas e os componentes comuns do app.
//! As telas usam só o que está aqui.

use gpui_kit::*;
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use std::borrow::Cow;
use std::sync::{Arc, LazyLock};

/// Cores por papel. A rampa neutra inverte no tema escuro; os papéis seguem.
#[derive(Clone, Copy)]
pub struct Ds {
    pub dark: bool,
    pub surface: Hsla,
    /// fundo da sidebar dos chats: um tom abaixo do `surface`
    pub surface_side: Hsla,
    pub surface_muted: Hsla,
    pub surface_raised: Hsla,
    pub action: Hsla,
    pub action_hover: Hsla,
    pub on_action: Hsla,
    pub danger: Hsla,
    pub danger_hover: Hsla,
    pub danger_surface: Hsla,
    pub danger_text: Hsla,
    pub warning: Hsla,
    pub success: Hsla,
    pub meter_track: Hsla,
    pub divider: Hsla,
    pub hover: Hsla,
    pub overlay: Hsla,
    pub text_strong: Hsla,
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_on_muted: Hsla,
    pub text_subtle: Hsla,
    pub icon_active: Hsla,
    pub icon_default: Hsla,
    pub neutral_300: Hsla,
    pub illu_top: Hsla,
    pub illu_side: Hsla,
    pub illu_line: Hsla,
    ring: Hsla,
    pub ring_hover: Hsla,
    drop: Hsla,
    drop_hover: Hsla,
    menu_drop: Hsla,
}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}
fn ca(hex: u32, a: f32) -> Hsla {
    let mut h: Hsla = rgb(hex).into();
    h.a = a;
    h
}

impl Ds {
    pub fn light() -> Self {
        Ds {
            dark: false,
            surface: c(0xffffff),
            surface_side: c(0xfafafa),
            surface_muted: c(0xf5f5f5),
            surface_raised: c(0xffffff),
            action: c(0x0a0a0a),
            action_hover: c(0x262626),
            on_action: c(0xffffff),
            danger: c(0xdc2626),
            danger_hover: c(0xb91c1c),
            danger_surface: c(0xfef2f2),
            danger_text: c(0xdc2626),
            warning: c(0xeab308),
            success: c(0x16a34a),
            meter_track: c(0xebebeb),
            divider: c(0xf5f5f5),
            hover: c(0xf5f5f5),
            overlay: ca(0x000000, 0.40),
            text_strong: c(0x0a0a0a),
            text_primary: c(0x171717),
            text_secondary: c(0x737373),
            text_on_muted: c(0x525252),
            text_subtle: c(0xa1a1a1),
            icon_active: c(0x262626),
            icon_default: c(0x525252),
            neutral_300: c(0xd5d5d5),
            illu_top: c(0xebebeb),
            illu_side: c(0xd5d5d5),
            illu_line: c(0xa1a1a1),
            ring: ca(0x000000, 0.20),
            ring_hover: ca(0x000000, 0.28),
            drop: ca(0x000000, 0.03),
            drop_hover: ca(0x000000, 0.06),
            menu_drop: ca(0x000000, 0.08),
        }
    }

    pub fn dark() -> Self {
        Ds {
            dark: true,
            surface: c(0x171717),
            surface_side: c(0x121212),
            surface_muted: c(0x242424),
            surface_raised: c(0x1f1f1f),
            action: c(0xfafafa),
            action_hover: c(0xe5e5e5),
            on_action: c(0x171717),
            danger: c(0xdc2626),
            danger_hover: c(0xb91c1c),
            danger_surface: c(0x3b1717),
            danger_text: c(0xf87171),
            warning: c(0xfbbf24),
            success: c(0x4ade80),
            meter_track: c(0x383838),
            divider: c(0x242424),
            hover: c(0x242424),
            overlay: ca(0x000000, 0.60),
            text_strong: c(0xfafafa),
            text_primary: c(0xf0f0f0),
            text_secondary: c(0xa1a1a1),
            text_on_muted: c(0xb8b8b8),
            text_subtle: c(0x7d7d7d),
            icon_active: c(0xe5e5e5),
            icon_default: c(0xb8b8b8),
            neutral_300: c(0x4a4a4a),
            illu_top: c(0x333333),
            illu_side: c(0x1f1f1f),
            illu_line: c(0x5c5c5c),
            ring: ca(0xffffff, 0.22),
            ring_hover: ca(0xffffff, 0.36),
            drop: ca(0x000000, 0.01),
            drop_hover: ca(0x000000, 0.02),
            menu_drop: ca(0x000000, 0.40),
        }
    }

    // O GPUI usa o raio de blur como sigma; o CSS usa a metade (sigma = blur / 2).
    // Por isso cada blur do protótipo entra aqui dividido por 2.
    fn css(x: f32, y: f32, blur: f32, color: Hsla) -> BoxShadow {
        BoxShadow::new(px(x), px(y), shade(color)).blur_radius(px(blur / 2.))
    }
    /// `--shadow-ring`: 0 0 1.5px 0 (contorno)
    /// A linha de 0,5 px das tabelas. O GPUI não desenha menos de um pixel da tela: a espessura vira metade da força.
    pub fn hairline(&self) -> Hsla {
        self.meter_track.opacity(0.5)
    }

    fn ring_line(color: Hsla) -> BoxShadow {
        Self::css(0., 0., 1.5, color)
    }
    /// `--shadow-surface`: anel fino + sombra leve.
    pub fn shadow_surface(&self) -> Vec<BoxShadow> {
        vec![
            Self::ring_line(self.ring),
            Self::css(0., 4., 10., self.drop),
        ]
    }
    /// Só o contorno de `--shadow-surface`.
    pub fn shadow_line(&self) -> Vec<BoxShadow> {
        vec![Self::ring_line(self.ring)]
    }
    /// Linha de 1px no topo do elemento (que precisa ser `relative`), no tom do contorno.
    /// Para partes de um painel que já tem contorno: a sombra nos quatro lados somaria com a dele.
    pub fn top_line(&self) -> Div {
        div().absolute().top_0().left_0().right_0().h(px(1.)).bg(self.ring.opacity(0.25))
    }
    /// Só a queda de `--shadow-surface`.
    pub fn shadow_drop(&self) -> Vec<BoxShadow> {
        vec![Self::css(0., 4., 10., self.drop)]
    }
    pub fn shadow_hover(&self) -> Vec<BoxShadow> {
        vec![
            Self::ring_line(self.ring_hover),
            Self::css(0., 6., 16., self.drop_hover),
        ]
    }
    pub fn shadow_selected(&self) -> Vec<BoxShadow> {
        let mut r = self.ring;
        r.a = if self.dark { 0.3 } else { 0.25 };
        vec![Self::ring_line(r)]
    }
    pub fn shadow_menu(&self) -> Vec<BoxShadow> {
        vec![
            Self::ring_line(self.ring),
            Self::css(0., 8., 24., self.menu_drop),
        ]
    }
    /// Anel de foco do teclado (`--shadow-focus`).
    pub fn shadow_focus(&self) -> Vec<BoxShadow> {
        vec![
            BoxShadow::new(px(0.), px(0.), shade(self.surface)).spread_radius(px(2.)),
            BoxShadow::new(px(0.), px(0.), shade(self.action)).spread_radius(px(4.)),
        ]
    }
}

impl Global for Ds {}

// No GPUI a sombra é um retângulo cheio desenhado *por baixo* do fundo, não só
// em volta dele. Com o elemento semitransparente (no fade de abrir e fechar) ela
// aparece através do fundo: o contorno branco do modo escuro clareia o menu.
// Enquanto um menu ou diálogo está em transição, as sombras dele são montadas
// com este fator e só aparecem no fim do fade.
thread_local! {
    static SHADE: std::cell::Cell<f32> = const { std::cell::Cell::new(1.) };
}

pub fn shade(mut c: Hsla) -> Hsla {
    c.a *= SHADE.with(|k| k.get());
    c
}

/// Fator atual das sombras (1 fora de transições).
pub fn shade_k() -> f32 {
    SHADE.with(|k| k.get())
}

/// Enquanto viver, as sombras montadas saem atenuadas para um fade em `t` (0 a 1).
pub struct Faded(f32);

pub fn faded(t: f32) -> Faded {
    let k = if t >= 0.999 { 1. } else { t.powi(6) };
    Faded(SHADE.with(|s| s.replace(k)))
}

impl Drop for Faded {
    fn drop(&mut self) {
        SHADE.with(|s| s.set(self.0));
    }
}

pub fn ds(cx: &App) -> Ds {
    *cx.global::<Ds>()
}

/// Tema do sistema (GNOME): claro ou escuro.
pub fn system_dark() -> bool {
    std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("dark"))
        .unwrap_or(false)
}

/// Largura e altura do que se vê da janela: solta, ela tem uma sombra e um fio em volta, que também contam no tamanho.
pub fn inside(window: &Window) -> (f32, f32) {
    let (all, out) = (window.viewport_size(), gpui_kit::component::window_paddings(window));
    let less = |a: Pixels, b: Pixels| {
        let edge = |p: Pixels| if p > px(0.) { f32::from(p) + 1. } else { 0. };
        edge(a) + edge(b)
    };
    (f32::from(all.width) - less(out.left, out.right), f32::from(all.height) - less(out.top, out.bottom))
}

pub fn set_theme(dark: bool, window: Option<&mut Window>, cx: &mut App) {
    cx.set_global(if dark { Ds::dark() } else { Ds::light() });
    let mode = if dark {
        gpui_kit::component::ThemeMode::Dark
    } else {
        gpui_kit::component::ThemeMode::Light
    };
    gpui_kit::component::Theme::change(mode, window, cx);
    let d = ds(cx);
    let theme = gpui_kit::component::Theme::global_mut(cx);
    theme.font_family = FONT.into();
    theme.font_size = px(14.);
    theme.background = d.surface;
    theme.foreground = d.text_primary;
    theme.muted_foreground = d.text_secondary;
    // as linhas entre as fileiras das tabelas do chat saem daqui; a grade dos gráficos tem a cor dela
    theme.border = d.hairline();
    theme.chart_grid = d.meter_track;
    theme.table_hover = d.hover.opacity(0.5);
    // coluna dos números de linha na cor do painel de arquivos
    std::sync::Arc::make_mut(&mut theme.highlight_theme).style.editor_gutter_background = Some(d.surface_side);
    theme.accent = d.hover;
    theme.secondary = d.surface_muted;
    theme.caret = d.text_primary;
    theme.ring = d.action;
    theme.radius = px(10.);
    theme.window_radius = px(16.);
}

thread_local! {
    static CORNERS: std::cell::Cell<Corners<Pixels>> = const { std::cell::Cell::new(Corners { top_left: px(0.), top_right: px(0.), bottom_right: px(0.), bottom_left: px(0.) }) };
}

/// Lê as quinas da janela; chamar no começo de cada desenho. Maximizada ou encostada, são retas.
pub fn read_corners(window: &Window, cx: &App) {
    // por dentro da linha de 1 px da moldura
    CORNERS.set(gpui_kit::component::window_corner_radii(window, cx).map(|r| (*r - px(1.)).max(px(0.))));
}

/// O GPUI só corta em retângulo: tudo o que tem fundo e encosta numa quina da janela precisa
/// arredondar junto, com uma destas.
pub trait WindowCorners: Styled + Sized {
    fn window_top(self) -> Self {
        let c = CORNERS.get();
        self.rounded_tl(c.top_left).rounded_tr(c.top_right)
    }
    fn window_bottom_left(self) -> Self {
        self.rounded_bl(CORNERS.get().bottom_left)
    }
    fn window_bottom_right(self) -> Self {
        self.rounded_br(CORNERS.get().bottom_right)
    }
    fn window_all(self) -> Self {
        self.window_top().window_bottom_left().window_bottom_right()
    }
}
impl<T: Styled> WindowCorners for T {}

/// O protótipo usa Inter; o Adwaita Sans, do GNOME, é derivado dela. Vai dentro do app, porque muitos Linux não a têm.
pub const FONT: &str = "Adwaita Sans";

pub fn add_fonts(cx: &App) {
    let files: [&'static [u8]; 2] = [
        include_bytes!("../assets/fonts/AdwaitaSans-Regular.ttf"),
        include_bytes!("../assets/fonts/AdwaitaSans-Italic.ttf"),
    ];
    if let Err(e) = cx.text_system().add_fonts(files.map(std::borrow::Cow::Borrowed).to_vec()) {
        eprintln!("fonts: {e}");
    }
}

// Ícones (Phosphor, extraídos do protótipo) e logos dos agentes.
macro_rules! embedded {
    ($($name:literal),* $(,)?) => {
        fn embedded(path: &str) -> Option<&'static [u8]> {
            match path {
                $(concat!("melven/", $name, ".svg") => Some(include_bytes!(concat!("../assets/icons/", $name, ".svg"))),)*
                _ => None,
            }
        }
    };
}
embedded!(
    "arrow", "caret", "chat", "check", "chevron", "close", "columns", "copy", "dash", "bolt", "book", "calendar", "car", "cart", "chartbar", "clock", "food", "gift", "heart", "home", "money", "plane", "star", "target", "trenddown", "trendup", "wallet", "dots", "edit", "file", "folder",
    "folderopen", "grid", "gridfill", "gear", "image", "list", "listfill", "logo", "mic", "micoff", "minimize", "nome",
    "branch", "paste", "path", "ollama", "opencode", "plus", "restore", "send", "sidebar", "sliders", "spinner", "stop", "terminal",
    "trash", "updown", "voice", "appearance", "appearancefill", "agents", "agentsfill", "alert",
    "pets", "petsfill", "orb", "orbfill", "slime", "slimefill", "back", "globe", "reload", "sun", "sunfill", "moon", "moonfill", "tipdown", "tipdownline", "tipup", "tipupline",
    "tipleft", "tipleftline", "info", "success", "error", "folderplus", "chatplus", "petsplus", "search", "sort", "question", "keyboard", "phone", "sound", "download", "fileplus",
);

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(b) = embedded(path) {
            return Ok(Some(Cow::Borrowed(b)));
        }
        gpui_kit::assets::Assets.load(path)
    }
    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

pub fn icon(name: &str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(SharedString::from(format!("melven/{name}.svg")))
        .size(px(size))
        .flex_none()
        .text_color(color)
}

fn png(bytes: &'static [u8]) -> Arc<Image> {
    Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))
}
static CLAUDE: LazyLock<Arc<Image>> = LazyLock::new(|| png(include_bytes!("../assets/logos/claude.png")));
static CODEX: LazyLock<Arc<Image>> = LazyLock::new(|| png(include_bytes!("../assets/logos/codex.png")));
static ANTIGRAVITY: LazyLock<Arc<Image>> =
    LazyLock::new(|| png(include_bytes!("../assets/logos/antigravity.png")));

/// Nome do agente como aparece na interface.
pub fn agent_name(agent: &str) -> &str {
    match agent {
        "claude" => "Claude",
        "codex" => "Codex",
        "gemini" => "Antigravity",
        "ollama" => "Ollama",
        "opencode" => "OpenCode",
        other => other,
    }
}

/// Logo do agente (24px, ou 16px quando `small`).
pub fn agent_logo(agent: &str, small: bool, d: &Ds) -> AnyElement {
    logo(agent, if small { 16. } else { 24. }, false, d)
}

/// Dentro de um orbe, que é escuro nos dois temas.
pub fn agent_logo_orb(agent: &str, side: f32) -> AnyElement {
    if !["ollama", "opencode"].contains(&agent) {
        return logo(agent, side, false, &Ds::dark());
    }
    // o traço dele enche o quadro; os outros têm folga
    div().size(px(side)).flex().items_center().justify_center().child(icon(agent, side * 0.76, white())).into_any_element()
}

/// O da sidebar: cinza, a não ser no que está em uso.
pub fn agent_logo_side(agent: &str, on: bool, d: &Ds) -> AnyElement {
    logo(agent, 16., !on, d)
}

fn logo(agent: &str, box_: f32, gray: bool, d: &Ds) -> AnyElement {
    let k = box_ / 24.;
    let image = match agent {
        "claude" => Some(CLAUDE.clone()),
        "gemini" => Some(ANTIGRAVITY.clone()),
        "codex" => Some(CODEX.clone()),
        _ => None,
    };
    let inner = match image {
        Some(src) => img(src).size(px(22. * k)).grayscale(gray).when(gray, |s| s.opacity(0.8)).into_any_element(),
        None if ["ollama", "opencode"].contains(&agent) => icon(agent, 22. * k, if gray { d.text_secondary } else { d.text_strong }).into_any_element(),
        None => icon("terminal", 22. * k, d.icon_default).into_any_element(),
    };
    div()
        .size(px(box_))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(inner)
        .into_any_element()
}

#[derive(Clone, Copy, PartialEq)]
pub enum Variant {
    Primary,
    Secondary,
    Ghost,
    Quiet,
    Danger,
}

/// `.ds-btn`: 32px, raio 10, ícone opcional à esquerda.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    glyph: Option<&str>,
    variant: Variant,
    d: &Ds,
) -> Stateful<Div> {
    let (bg, fg, hover_bg, hover_fg) = match variant {
        Variant::Primary => (d.action, d.on_action, d.action_hover, d.on_action),
        Variant::Secondary => (d.surface, d.text_primary, d.hover, d.text_primary),
        Variant::Ghost | Variant::Quiet => {
            (gpui_kit::transparent_black(), d.icon_default, d.hover, d.text_primary)
        }
        Variant::Danger => (d.danger, gpui_kit::white(), d.danger_hover, gpui_kit::white()),
    };
    let quiet = variant == Variant::Quiet;
    let mut b = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(px(if quiet { 24. } else { 32. }))
        .pl(px(if glyph.is_some() { 8. } else { 12. }))
        .pr(px(if quiet { 8. } else { 12. }))
        .rounded(px(if quiet { 8. } else { 10. }))
        .bg(bg)
        .text_color(fg)
        .text_size(px(14.))
        .line_height(px(20.))
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).text_color(hover_fg));
    match variant {
        Variant::Primary | Variant::Danger => b = b.shadow(d.shadow_surface()),
        Variant::Secondary => b = b.shadow(d.shadow_surface()),
        _ => {}
    }
    if let Some(g) = glyph {
        // O ícone segue a cor do texto do botão.
        b = b.child(
            svg()
                .path(SharedString::from(format!("melven/{g}.svg")))
                .size(px(16.))
                .flex_none()
                .text_color(fg),
        );
    }
    b.child(label.into())
}

/// Altura de uma lista de opções antes de rolar.
pub const LIST_TALL: f32 = 236.;

/// Etiqueta curta ao lado de um nome: tonal, no laranja da marca, em pílula e sem contorno.
pub fn chip(text: &'static str) -> Div {
    let color: Hsla = rgb(0xff6a13).into();
    div()
        .flex_none()
        .h(px(20.))
        .px(px(8.))
        .rounded_full()
        .bg(color.opacity(0.14))
        .text_size(px(11.))
        .line_height(px(20.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child(text)
}

/// `.ds-icon-btn`: quadrado de 32px (ou 24px pequeno), fundo só no hover.
pub fn icon_button(id: impl Into<ElementId>, name: &str, small: bool, d: &Ds) -> Stateful<Div> {
    icon_button_tone(id, name, small, false, d)
}

/// Botão de 28px com ícone de 16px na cor `text-subtle` (mais discreto).
pub fn icon_button_quiet(id: impl Into<ElementId>, name: &str, d: &Ds) -> Stateful<Div> {
    let hover = d.hover;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.))
        // centraliza com o "+" de 24px da mesma coluna
        .mr(px(2.))
        .rounded(px(8.))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(icon(name, 16., d.text_subtle))
}

/// Igual ao `icon_button`, mas vermelho no hover (`.is-danger`).
pub fn icon_button_tone(
    id: impl Into<ElementId>,
    name: &str,
    small: bool,
    danger: bool,
    d: &Ds,
) -> Stateful<Div> {
    let (side, glyph, radius, color) = if small {
        (24., 14., 8., d.text_secondary)
    } else {
        (32., 18., 10., d.icon_default)
    };
    let hover = if danger { d.danger_surface } else { d.hover };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(side))
        .rounded(px(radius))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(icon(name, glyph, color))
}

/// O botão redondo que leva ao fim da conversa; o ponto azul avisa de texto novo.
pub fn to_end_button(id: impl Into<ElementId>, news: bool, d: &Ds) -> Stateful<Div> {
    let hover = d.surface_muted;
    div()
        .id(id)
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .size(px(32.))
        .rounded_full()
        .bg(d.surface_raised)
        .shadow(d.shadow_menu())
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(icon("arrow", 16., d.icon_active).with_transformation(Transformation::rotate(radians(std::f32::consts::FRAC_PI_2))))
        .when(news, |s| s.child(div().absolute().top(px(1.)).right(px(1.)).size(px(8.)).rounded_full().bg(rgb(0x1a80ff))))
}

/// `.ds-send`: botão preto quadrado do composer.
pub fn send_button(id: impl Into<ElementId>, name: &str, enabled: bool, d: &Ds) -> Stateful<Div> {
    let b = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(32.))
        .rounded(px(10.));
    if enabled {
        let hover = d.action_hover;
        b.bg(d.action)
            .shadow(d.shadow_surface())
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(icon(name, 16., d.on_action))
    } else {
        b.bg(d.surface_muted).child(icon(name, 16., d.text_secondary))
    }
}

/// Curva do protótipo para o seletor (`--slide`: 260ms cubic-bezier(0.2, 0, 0, 1)).
pub fn slide() -> Animation {
    Animation::new(std::time::Duration::from_millis(260)).with_easing(ease_out_quint())
}
/// O giro de quem está trabalhando (`.ds-spin`: uma volta a cada 0,8 s, sem parar). A 30 quadros por segundo, para não pesar.
pub fn spin() -> Animation {
    Animation::new(std::time::Duration::from_millis(800)).repeat().with_max_fps(30.)
}
/// Troca de conteúdo (`--fade`: 130ms ease-out).
pub fn fade() -> Animation {
    Animation::new(std::time::Duration::from_millis(130)).with_easing(ease_out_quint())
}

/// `--ring-field` + `--shadow-surface`: campo ou árvore com foco.
pub fn field_ring(d: &Ds) -> Vec<BoxShadow> {
    let mut ring = vec![BoxShadow::new(px(0.), px(0.), shade(d.action)).spread_radius(px(1.5))];
    ring.extend(d.shadow_surface());
    ring
}

/// `.ds-field` + `.ds-input`: rótulo em cima, campo de 32px com sombra; anel de 1.5px no foco.
pub fn field(
    label: &str,
    input: &Entity<gpui_kit::component::input::InputState>,
    window: &Window,
    cx: &App,
) -> Div {
    let d = ds(cx);
    div()
        .v_flex()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(14.))
                .line_height(px(20.))
                .text_color(d.icon_active)
                .child(label.to_string()),
        )
        .child(field_box(label, input, window, cx))
}

/// Só o campo, sem o rótulo.
/// O fundo de pontinhos dos cartões e dos diálogos.
pub fn dotted(d: &Ds) -> Div {
    let dot = d.text_subtle.opacity(0.5);
    div().relative().bg(d.surface_side).child(canvas(|_, _, _| {}, move |b, _, window, _| crate::workspaces::home::dots(b, dot, window)).absolute().inset_0())
}

pub fn field_box(label: &str, input: &Entity<gpui_kit::component::input::InputState>, window: &Window, cx: &App) -> Stateful<Div> {
    let d = ds(cx);
    let focused = input.read(cx).focus_handle(cx).is_focused(window);
    let ring = field_ring(&d);
    let hover = d.shadow_hover();
    div()
        .id(SharedString::from(format!("field-{label}")))
        .h(px(32.))
        .px(px(12.))
        .flex()
        .items_center()
        .rounded(px(10.))
        .bg(d.surface)
        .map(|s| if focused { s.shadow(ring) } else { s.shadow(d.shadow_surface()).hover(move |s| s.shadow(hover.clone())) })
        .child(
            gpui_kit::component::input::Input::new(input)
                .appearance(false)
                .w_full()
                .h(px(20.))
                .p_0()
                .text_size(px(14.)),
        )
}

/// Diferença do fuso local em segundos (lida uma vez com `date +%z`).
static UTC_OFFSET: LazyLock<i64> = LazyLock::new(|| {
    let out = std::process::Command::new("date").arg("+%z").output();
    let s = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let n: i64 = s.get(1..).and_then(|x| x.parse().ok()).unwrap_or(0);
    let secs = (n / 100) * 3600 + (n % 100) * 60;
    if s.starts_with('-') { -secs } else { secs }
});

/// Primeiro nome do usuário, para a saudação.
pub fn first_name() -> String {
    let user = std::env::var("USER").unwrap_or_default();
    let gecos = std::process::Command::new("getent")
        .args(["passwd", &user])
        .output()
        .ok()
        .and_then(|o| {
            let s = String::from_utf8_lossy(&o.stdout).to_string();
            s.split(':').nth(4).map(|g| g.split(',').next().unwrap_or("").to_string())
        })
        .unwrap_or_default();
    let name = gecos.split_whitespace().next().unwrap_or("").to_string();
    if name.is_empty() {
        let mut u = user.chars();
        u.next()
            .map(|f| f.to_uppercase().collect::<String>() + u.as_str())
            .unwrap_or_default()
    } else {
        name
    }
}

/// "Good morning", "Good afternoon" ou "Good evening", pela hora daqui.
pub fn greeting(at: f64) -> &'static str {
    match (at as i64 + *UTC_OFFSET).rem_euclid(86400) / 3600 {
        5..12 => "Good morning",
        12..18 => "Good afternoon",
        _ => "Good evening",
    }
}

/// Dia civil (ano, mês, dia) a partir de dias desde 1970-01-01.
pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + (m <= 2) as i64, m, d)
}

/// Hora de envio como no protótipo: "Today, 3:42 PM", "Yesterday, …", "Dec 3, …".
pub fn when(at: f64) -> String {
    let local = |t: f64| t as i64 + *UTC_OFFSET;
    let t = local(at);
    let day = t.div_euclid(86400);
    let today = local(crate::store::now()).div_euclid(86400);
    let secs = t.rem_euclid(86400);
    let (h, m) = (secs / 3600, secs % 3600 / 60);
    let time = format!("{}:{m:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" });
    let date = match today - day {
        0 => "Today".to_string(),
        1 => "Yesterday".to_string(),
        _ => {
            let (_, mo, d) = civil(day);
            let names = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
            format!("{} {d}", names[(mo - 1) as usize])
        }
    };
    format!("{date}, {time}")
}

/// cubic-bezier(0.2, 0, 0, 1): acha o parâmetro da curva para o tempo `x`.
fn slide_curve(x: f32) -> f32 {
    if x <= 0. || x >= 1. {
        return x.clamp(0., 1.);
    }
    let (mut lo, mut hi) = (0f32, 1f32);
    for _ in 0..20 {
        let u = (lo + hi) / 2.;
        if 0.6 * (1. - u).powi(2) * u + u.powi(3) < x { lo = u } else { hi = u }
    }
    let u = (lo + hi) / 2.;
    3. * (1. - u) * u * u + u.powi(3)
}

/// Abre e fecha com transição nos dois sentidos (o GPUI só anima a entrada).
/// Cada chave guarda para onde está indo, de onde saiu e quando trocou.
#[derive(Default)]
pub struct Fx {
    map: std::cell::RefCell<std::collections::HashMap<String, (bool, f32, std::time::Instant)>>,
    busy: std::cell::Cell<bool>,
}

impl Fx {
    /// Progresso de 0 (fechado) a 1 (aberto), com ease-out; `None` quando já fechou.
    pub fn show(&self, key: &str, open: bool, ms: u64) -> Option<f32> {
        self.show_after(key, open, ms, 0)
    }

    /// Como `show`, mas espera `delay` ms antes de começar a abrir.
    pub fn show_after(&self, key: &str, open: bool, ms: u64, delay: u64) -> Option<f32> {
        self.run(key, open, ms, delay, |p| 1. - (1. - p).powi(3))
    }

    /// Como `show`, na curva `--slide` (260ms cubic-bezier(0.2, 0, 0, 1)).
    pub fn slide(&self, key: &str, open: bool) -> Option<f32> {
        self.run(key, open, 260, 0, slide_curve)
    }

    /// Como `show`, começando e terminando devagar: para o que cresce ou encolhe no lugar.
    pub fn smooth(&self, key: &str, open: bool, ms: u64) -> Option<f32> {
        self.run(key, open, ms, 0, |p| if p < 0.5 { 4. * p.powi(3) } else { 1. - (2. - 2. * p).powi(3) / 2. })
    }

    /// Esquece as transições cujas chaves começam com `prefix`.
    pub fn forget(&self, prefix: &str) {
        self.map.borrow_mut().retain(|k, _| !k.starts_with(prefix));
    }

    fn run(&self, key: &str, open: bool, ms: u64, delay: u64, ease: fn(f32) -> f32) -> Option<f32> {
        let mut map = self.map.borrow_mut();
        let now = std::time::Instant::now();
        let value = |(to, from, at): (bool, f32, std::time::Instant)| {
            let p = (now.saturating_duration_since(at).as_secs_f32() * 1000. / ms as f32).clamp(0., 1.);
            let e = ease(p);
            (from + ((to as u8 as f32) - from) * e, p < 1.)
        };
        // a primeira vez já começa no estado pedido, sem animar
        let entry = map
            .entry(key.to_string())
            .or_insert((open, open as u8 as f32, now - std::time::Duration::from_secs(60)));
        if entry.0 != open {
            let (v, _) = value(*entry);
            let wait = if open { delay } else { 0 };
            *entry = (open, v, now + std::time::Duration::from_millis(wait));
        }
        let (v, moving) = value(*entry);
        if moving {
            self.busy.set(true);
        }
        (open || moving).then_some(v)
    }

    /// Pede o próximo quadro para uma animação controlada de fora.
    pub fn keep_going(&self) {
        self.busy.set(true);
    }

    /// Alguma transição ainda andando (pede o próximo quadro).
    pub fn take_busy(&self) -> bool {
        self.busy.replace(false)
    }
}

/// Rolagem suave: a rodinha muda o destino e a posição vai até ele acelerando e
/// freando (mola amortecida), sem pular.
#[derive(Default)]
pub struct Glide {
    pub at: std::cell::Cell<f32>,
    pub to: std::cell::Cell<f32>,
    speed: std::cell::Cell<f32>,
    last: std::cell::Cell<Option<std::time::Instant>>,
}

/// Quanto cada clique da rodinha anda: 3 linhas deste tamanho.
pub const WHEEL_LINE: f32 = 16.;

impl Glide {
    /// Vai direto, sem deslizar.
    pub fn jump(&self, to: f32) {
        self.to.set(to);
        self.at.set(to);
        self.speed.set(0.);
        self.last.set(None);
    }

    /// O conteúdo acima mudou de altura: anda junto, sem deslizar.
    pub fn shift(&self, by: f32) {
        self.at.set(self.at.get() + by);
        self.to.set(self.to.get() + by);
    }

    /// Um quadro da rolagem: leva `scroll` até o destino.
    pub fn follow(&self, scroll: &ScrollHandle, fx: &Fx) {
        let max = f32::from(scroll.max_offset().y).abs();
        let real = -f32::from(scroll.offset().y);
        // algo mais mexeu na rolagem (seleção de texto, janela menor): parte dali
        if (real - self.at.get()).abs() > 1. {
            self.at.set(real);
            if self.to.get().is_finite() {
                self.to.set(real);
            }
        }
        if self.step(self.to.get().min(max)) {
            fx.keep_going();
        }
        if (self.at.get() - real).abs() > 0.01 {
            scroll.set_offset(point(px(0.), px(-self.at.get())));
        }
    }

    /// Anda um quadro até `goal`. Devolve se ainda falta chegar.
    pub fn step(&self, goal: f32) -> bool {
        // um quadro atrasado não pode virar um salto
        self.advance(goal, 1. / 30.)
    }

    /// Como `step`, para quem dita o próprio ritmo: conta o tempo que passou, até `longest` segundos.
    pub fn advance(&self, goal: f32, longest: f32) -> bool {
        const TIME: f32 = 0.11;
        let gap = self.at.get() - goal;
        if gap.abs() < 0.3 && self.speed.get().abs() < 8. {
            self.at.set(goal);
            self.speed.set(0.);
            self.last.set(None);
            return false;
        }
        let now = std::time::Instant::now();
        let dt = self.last.replace(Some(now)).map_or(1. / 60., |t| (now - t).as_secs_f32()).min(longest);
        let w = 2. / TIME;
        let x = w * dt;
        let decay = 1. / (1. + x + 0.48 * x * x + 0.235 * x * x * x);
        let push = (self.speed.get() + w * gap) * dt;
        let next = goal + (gap + push) * decay;
        // não passa do destino
        if (goal - self.at.get()) * (next - goal) > 0. {
            self.at.set(goal);
            self.speed.set(0.);
        } else {
            self.speed.set((self.speed.get() - w * push) * decay);
            self.at.set(next);
        }
        true
    }
}

/// Quanto andar para o lado para caber entre 0 e `room`, com 8px de folga.
fn nudge(left: f32, width: f32, room: f32) -> f32 {
    left.min(room - 8. - width).max(8.) - left
}

/// Desenha o que tem dentro sem passar das laterais da janela.
struct Inside(AnyElement);

impl Element for Inside {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.0.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        let x = nudge(bounds.left().into(), bounds.size.width.into(), window.viewport_size().width.into());
        window.with_element_offset(point(px(x.round()), px(0.)), |window| {
            self.0.prepaint(window, cx);
        });
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.0.paint(window, cx);
    }
}

/// De que lado do elemento o tooltip aparece.
#[derive(Clone, Copy, PartialEq)]
pub enum Side {
    Top,
    Bottom,
    Right,
}

/// O começo de um texto, até `n` letras. Para nomes que a pessoa digita, dentro de frases e de dicas.
pub fn cut(text: &str, n: usize) -> String {
    if text.chars().count() <= n {
        return text.into();
    }
    format!("{}…", text.chars().take(n - 1).collect::<String>().trim_end())
}

/// `Tooltip` do design system: balão centralizado no elemento, com a setinha.
/// Vai como filho do elemento (que precisa ser `relative`); `t` é o fade.
pub fn tooltip(text: SharedString, side: Side, t: f32, d: &Ds) -> AnyElement {
    let _shade = faded(t);
    // --tooltip e --on-tooltip
    let (bg, fg): (Hsla, Hsla) = if d.dark {
        (rgb(0x171717).into(), rgb(0xf0f0f0).into())
    } else {
        (rgb(0x171717).into(), rgb(0xffffff).into())
    };
    let name = match side {
        Side::Top => "tipdown",
        Side::Bottom => "tipup",
        Side::Right => "tipleft",
    };
    // 8px de distância; entra andando 3px
    let gap = 8. - 3. * (1. - t);
    // presa ao elemento, e não ao balão, que pode andar para caber na janela
    let caret = |name: &str, color: Hsla| {
        let c = div().absolute().child(icon(name, 12., color));
        match side {
            Side::Top => c.left_0().right_0().bottom(px(gap - 11.)).flex().justify_center(),
            Side::Bottom => c.left_0().right_0().top(px(gap - 11.)).flex().justify_center(),
            Side::Right => c.top_0().bottom_0().left(px(gap - 11.)).flex().items_center(),
        }
    };
    let bubble = div()
        .relative()
        .flex_none()
        .px(px(8.))
        .py(px(6.))
        .rounded(px(8.))
        .bg(bg)
        .shadow(d.shadow_surface())
        .font_family(FONT)
        .font_weight(FontWeight::NORMAL)
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(fg)
        .whitespace_nowrap()
        .child(text);
    let away = px(gap);
    let place = div().absolute().flex().opacity(t);
    let place = match side {
        Side::Top => place.left_0().right_0().bottom(relative(1.)).pb(away).justify_center(),
        Side::Bottom => place.left_0().right_0().top(relative(1.)).pt(away).justify_center(),
        Side::Right => place.top_0().bottom_0().left(relative(1.)).pl(away).items_center(),
    };
    let place = place
        .child(Inside(bubble.into_any_element()))
        // o brilho do contorno vai por baixo: só aparece do lado de fora da setinha
        .child(caret(&format!("{name}line"), shade(d.ring)))
        .child(caret(name, bg));
    deferred(place).with_priority(3).into_any_element()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_tip_stays_inside_the_window() {
        assert_eq!(super::nudge(-20., 80., 1000.), 28.);
        assert_eq!(super::nudge(950., 80., 1000.), -38.);
        assert_eq!(super::nudge(300., 80., 1000.), 0.);
        // maior que a janela: começa na beirada
        assert_eq!(super::nudge(10., 500., 300.), -2.);
    }
}
