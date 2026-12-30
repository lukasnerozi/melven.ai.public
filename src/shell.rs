//! O terminal integrado: um shell de verdade por workspace. O motor é o do Alacritty
//! (`alacritty_terminal`, só a tela e o processo); quem desenha é o app, com as cores do tema.
use crate::ds::{Ds, ds};
use alacritty_terminal::event::{Event as TermEvent, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Point as Spot, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{Config, Term, TermMode, viewport_to_point};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};
use gpui_kit::component::ActiveTheme;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const FONT_SIZE: f32 = 13.;
const LINE: f32 = 18.;
const PAD: (f32, f32) = (16., 4.);

/// O shell terminou (`exit`).
pub struct Ended;

/// Leva os avisos do motor, que roda numa thread dele, até a tela.
#[derive(Clone)]
struct Proxy {
    tx: smol::channel::Sender<TermEvent>,
    /// já há um "mudou" a caminho: uma saída muito rápida não enfileira milhares
    waiting: Arc<AtomicBool>,
}

impl EventListener for Proxy {
    fn send_event(&self, event: TermEvent) {
        if matches!(event, TermEvent::Wakeup) && self.waiting.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = self.tx.try_send(event);
    }
}

/// Tamanho em letras.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Grid {
    cols: usize,
    rows: usize,
}

impl Dimensions for Grid {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

pub struct Shell {
    term: Arc<FairMutex<Term<Proxy>>>,
    tx: EventLoopSender,
    pub focus: FocusHandle,
    pub pid: u32,
    grid: Grid,
    /// largura de uma letra e a área do texto, medidas no desenho
    cell: f32,
    area: Bounds<Pixels>,
    /// acento ou texto de outro teclado ainda sendo composto
    marked: String,
    selecting: bool,
    /// botão que o programa de tela cheia sabe que está apertado
    held: Option<u8>,
    /// última casa informada a ele
    told: Option<(usize, usize)>,
    /// giro da rodinha que ainda não deu uma linha
    turn: f32,
    pub ended: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Ended> for Shell {}

impl Drop for Shell {
    fn drop(&mut self) {
        // a thread fecha o shell ao sair
        let _ = self.tx.send(Msg::Shutdown);
    }
}

impl Shell {
    pub fn open(folder: &Path, window: &mut Window, cx: &mut App) -> std::io::Result<Entity<Self>> {
        let grid = Grid { cols: 80, rows: 24 };
        let size = WindowSize { num_lines: 24, num_cols: 80, cell_width: 8, cell_height: LINE as u16 };
        let options = tty::Options {
            working_directory: Some(folder.into()),
            drain_on_exit: true,
            env: [("TERM", "xterm-256color"), ("COLORTERM", "truecolor")].map(|(k, v)| (k.into(), v.into())).into(),
            ..Default::default()
        };
        let (tx, rx) = smol::channel::unbounded();
        let proxy = Proxy { tx, waiting: Default::default() };
        let waiting = proxy.waiting.clone();
        let term = Arc::new(FairMutex::new(Term::new(Config::default(), &grid, proxy.clone())));
        let pty = tty::new(&options, size, 0)?;
        let pid = pty.child().id();
        let engine = EventLoop::new(term.clone(), proxy, pty, true, false)?;
        let tx = engine.channel();
        engine.spawn();
        Ok(cx.new(|cx| {
            let focus = cx.focus_handle();
            let subs = vec![
                cx.on_focus(&focus, window, |me: &mut Self, _, cx| me.focused(true, cx)),
                cx.on_blur(&focus, window, |me: &mut Self, _, cx| me.focused(false, cx)),
            ];
            cx.spawn(async move |me, cx| {
                while let Ok(event) = rx.recv().await {
                    if matches!(event, TermEvent::Wakeup) {
                        waiting.store(false, Ordering::Release);
                    }
                    if me.update(cx, |me: &mut Self, cx| me.news(event, cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
            Self {
                term,
                tx,
                focus,
                pid,
                grid,
                cell: 8.,
                area: Default::default(),
                marked: String::new(),
                selecting: false,
                held: None,
                told: None,
                turn: 0.,
                ended: false,
                _subs: subs,
            }
        }))
    }

    /// Encerra o shell e o que roda nele, com a última tela ainda à vista.
    pub fn stop(&mut self) {
        self.ended = true;
        let _ = self.tx.send(Msg::Shutdown);
    }

    fn news(&mut self, event: TermEvent, cx: &mut Context<Self>) {
        match event {
            TermEvent::Wakeup | TermEvent::MouseCursorDirty | TermEvent::CursorBlinkingChange => cx.notify(),
            TermEvent::PtyWrite(text) => self.write(text.into_bytes()),
            TermEvent::ClipboardStore(_, text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            // o programa quer saber as cores, para escolher o tema dele
            TermEvent::ColorRequest(i, reply) => {
                let own = if i < 269 { self.term.lock().colors()[i].map(hsla_of) } else { return };
                let c: Rgba = own.unwrap_or_else(|| indexed(i, &ds(cx))).into();
                let byte = |v: f32| (v * 255.).round() as u8;
                self.write(reply(Rgb { r: byte(c.r), g: byte(c.g), b: byte(c.b) }).into_bytes());
            }
            TermEvent::TextAreaSizeRequest(reply) => self.write(reply(self.size()).into_bytes()),
            TermEvent::Exit => {
                self.ended = true;
                cx.emit(Ended);
                cx.notify();
            }
            _ => {}
        }
    }

    fn write(&self, bytes: Vec<u8>) {
        // o motor trava com uma escrita vazia
        if !bytes.is_empty() {
            let _ = self.tx.send(Msg::Input(bytes.into()));
        }
    }

    /// O que a pessoa digitou: volta para o fim, como em qualquer terminal.
    fn typed(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        let mut term = self.term.lock();
        term.scroll_display(Scroll::Bottom);
        term.selection = None;
        drop(term);
        self.write(bytes);
        cx.notify();
    }

    fn focused(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.mode().contains(TermMode::FOCUS_IN_OUT) {
            self.write(if on { b"\x1b[I".to_vec() } else { b"\x1b[O".to_vec() });
        }
        self.marked.clear();
        cx.notify();
    }

    fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    fn size(&self) -> WindowSize {
        WindowSize {
            num_lines: self.grid.rows as u16,
            num_cols: self.grid.cols as u16,
            cell_width: self.cell.round() as u16,
            cell_height: LINE as u16,
        }
    }

    /// Ajusta o shell ao espaço que tem na tela.
    fn fit(&mut self, area: Bounds<Pixels>, cell: f32) {
        (self.area, self.cell) = (area, cell);
        let grid = Grid {
            cols: ((f32::from(area.size.width) / cell) as usize).clamp(2, 1000),
            rows: ((f32::from(area.size.height) / LINE) as usize).clamp(1, 500),
        };
        if grid != self.grid {
            self.grid = grid;
            self.term.lock().resize(grid);
            let _ = self.tx.send(Msg::Resize(self.size()));
        }
    }

    /// Uma tecla. As de texto ficam de fora (`false`): chegam prontas, com acento, por `EntityInputHandler`.
    pub fn key(&mut self, stroke: &Keystroke, cx: &mut Context<Self>) -> bool {
        // compondo um acento: a tecla é da composição
        if !self.marked.is_empty() {
            return false;
        }
        let (key, m) = (stroke.key.as_str(), &stroke.modifiers);
        let ours = if cfg!(target_os = "macos") { m.platform && !m.control } else { m.control && m.shift && !m.platform };
        let page = |up| if up { Scroll::PageUp } else { Scroll::PageDown };
        match key {
            "c" if ours && !m.alt => self.copy(cx),
            "v" if ours && !m.alt => self.paste(cx.read_from_clipboard(), cx),
            "insert" if m.shift && !m.control => self.paste(cx.read_from_clipboard(), cx),
            "pageup" | "pagedown" if m.shift && !self.mode().contains(TermMode::ALT_SCREEN) => {
                self.term.lock().scroll_display(page(key == "pageup"));
                cx.notify();
            }
            _ => {
                let Some(bytes) = bytes(stroke, self.mode().contains(TermMode::APP_CURSOR)) else { return false };
                self.typed(bytes, cx);
            }
        }
        true
    }

    fn copy(&self, cx: &mut Context<Self>) {
        if let Some(text) = self.term.lock().selection_to_string().filter(|t| !t.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn paste(&mut self, item: Option<ClipboardItem>, cx: &mut Context<Self>) {
        if let Some(text) = item.and_then(|c| c.text()) {
            let bytes = pasted(&text, self.mode().contains(TermMode::BRACKETED_PASTE));
            self.typed(bytes, cx);
        }
    }

    /// A casa sob o mouse e o lado dela; fora da área, a mais próxima.
    fn at(&self, p: Point<Pixels>) -> (usize, usize, Side) {
        let x = f32::from(p.x - self.area.origin.x).max(0.) / self.cell;
        let y = f32::from(p.y - self.area.origin.y).max(0.) / LINE;
        let side = if x.fract() < 0.5 && x < self.grid.cols as f32 { Side::Left } else { Side::Right };
        ((x as usize).min(self.grid.cols - 1), (y as usize).min(self.grid.rows - 1), side)
    }

    /// O programa de tela cheia pediu o mouse; Shift o devolve à seleção, como nos outros terminais.
    fn mouse_is_theirs(&self, m: &Modifiers) -> bool {
        !m.shift && self.mode().intersects(TermMode::MOUSE_MODE)
    }

    fn report(&self, button: u8, down: bool, p: Point<Pixels>, m: &Modifiers) {
        let (col, row, _) = self.at(p);
        let button = button + 8 * m.alt as u8 + 16 * m.control as u8;
        self.write(mouse(button, down, col, row, self.mode().contains(TermMode::SGR_MOUSE)));
    }

    fn press(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let button = match ev.button {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
            _ => return,
        };
        if self.mouse_is_theirs(&ev.modifiers) {
            self.report(button, true, ev.position, &ev.modifiers);
            self.held = Some(button);
            return;
        }
        match ev.button {
            MouseButton::Left => {
                let (col, row, side) = self.at(ev.position);
                let mut term = self.term.lock();
                let spot = viewport_to_point(term.grid().display_offset(), Spot::new(row, Column(col)));
                match term.selection.as_mut() {
                    Some(s) if ev.modifiers.shift => s.update(spot, side),
                    _ => {
                        let kind = match ev.click_count {
                            2 => SelectionType::Semantic,
                            3 => SelectionType::Lines,
                            _ => SelectionType::Simple,
                        };
                        term.selection = Some(Selection::new(kind, spot, side));
                    }
                }
                drop(term);
                self.selecting = true;
            }
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            MouseButton::Middle => self.paste(cx.read_from_primary(), cx),
            _ => {}
        }
        cx.notify();
    }

    fn moved(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.selecting {
            if ev.pressed_button != Some(MouseButton::Left) {
                return self.release(ev.position, &ev.modifiers, cx);
            }
            let (col, row, side) = self.at(ev.position);
            let mut term = self.term.lock();
            // passou da borda: rola junto
            if ev.position.y < self.area.top() {
                term.scroll_display(Scroll::Delta(1));
            } else if ev.position.y > self.area.bottom() {
                term.scroll_display(Scroll::Delta(-1));
            }
            let spot = viewport_to_point(term.grid().display_offset(), Spot::new(row, Column(col)));
            if let Some(s) = term.selection.as_mut() {
                s.update(spot, side);
            }
            drop(term);
            cx.notify();
            return;
        }
        let mode = self.mode();
        let wanted = mode.contains(TermMode::MOUSE_MOTION) || (mode.contains(TermMode::MOUSE_DRAG) && self.held.is_some());
        let inside = self.held.is_some() || self.area.contains(&ev.position);
        if wanted && inside && !ev.modifiers.shift {
            let (col, row, _) = self.at(ev.position);
            if self.told.replace((col, row)) != Some((col, row)) {
                self.report(32 + self.held.unwrap_or(3), true, ev.position, &ev.modifiers);
            }
        }
    }

    fn release(&mut self, p: Point<Pixels>, m: &Modifiers, cx: &mut Context<Self>) {
        if let Some(button) = self.held.take()
            && self.mode().intersects(TermMode::MOUSE_MODE)
        {
            self.report(button, false, p, m);
        }
        if std::mem::take(&mut self.selecting) {
            let mut term = self.term.lock();
            let text = term.selection_to_string().filter(|t| !t.is_empty());
            if text.is_none() {
                term.selection = None;
            }
            drop(term);
            // no Linux, o que se marca já pode ser colado com o botão do meio
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            if let Some(text) = text {
                cx.write_to_primary(ClipboardItem::new_string(text));
            }
            cx.notify();
        }
    }

    fn wheel(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.turn += f32::from(ev.delta.pixel_delta(px(3. * LINE)).y) / LINE;
        let lines = self.turn.trunc();
        self.turn -= lines;
        let (n, up) = (lines.abs() as usize, lines > 0.);
        if n == 0 {
            return;
        }
        let mode = self.mode();
        if self.mouse_is_theirs(&ev.modifiers) {
            for _ in 0..n {
                self.report(if up { 64 } else { 65 }, true, ev.position, &ev.modifiers);
            }
        } else if mode.contains(TermMode::ALT_SCREEN) {
            // `less`, `man`: a tela cheia não tem histórico, a rodinha vira seta
            if mode.contains(TermMode::ALTERNATE_SCROLL) && !ev.modifiers.shift {
                let arrow = match (mode.contains(TermMode::APP_CURSOR), up) {
                    (true, true) => "\x1bOA",
                    (true, false) => "\x1bOB",
                    (false, true) => "\x1b[A",
                    (false, false) => "\x1b[B",
                };
                self.write(arrow.repeat(n).into_bytes());
            }
        } else {
            self.term.lock().scroll_display(Scroll::Delta(lines as i32));
            cx.notify();
        }
    }
}

/// O que roda em cada shell, do mais novo para o mais velho dos filhos dele.
pub fn running<'a>(shells: impl Iterator<Item = &'a Shell>) -> Vec<String> {
    let pids: Vec<u32> = shells.filter(|s| !s.ended).map(|s| s.pid).collect();
    if pids.is_empty() {
        return vec![];
    }
    let out = std::process::Command::new("ps").args(["-axo", "ppid=,stat=,comm="]).output();
    out.map(|o| children(&String::from_utf8_lossy(&o.stdout), &pids)).unwrap_or_default()
}

fn children(table: &str, pids: &[u32]) -> Vec<String> {
    table
        .lines()
        .filter_map(|l| {
            let (ppid, rest) = l.trim_start().split_once(' ')?;
            let (stat, name) = rest.trim_start().split_once(' ')?;
            let name = name.trim();
            (pids.contains(&ppid.parse().ok()?) && !stat.starts_with('Z')).then(|| name.rsplit('/').next().unwrap_or(name).to_string())
        })
        .collect()
}

/// O nome de cada shell: o programa que está na frente nele ou, parado, o do próprio shell.
pub fn names(pids: &[u32]) -> Vec<Option<String>> {
    let out = std::process::Command::new("ps").args(["-axo", "pid=,ppid=,stat=,comm="]).output();
    let table = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    pids.iter().map(|p| in_front(&table, *p)).collect()
}

fn in_front(table: &str, shell: u32) -> Option<String> {
    let rows = table.lines().filter_map(|l| {
        let mut words = l.split_whitespace();
        let (pid, ppid, stat) = (words.next()?.parse::<u32>().ok()?, words.next()?.parse::<u32>().ok()?, words.next()?);
        let path = words.collect::<Vec<_>>().join(" ");
        // o shell de entrada se chama "-fish"
        let name = path.rsplit('/').next().unwrap_or_default().trim_start_matches('-').to_string();
        Some((pid, ppid, stat.contains('+') && !stat.starts_with('Z'), name))
    });
    let mut own = None;
    let mut front = None;
    for (pid, ppid, ahead, name) in rows {
        if pid == shell {
            own = Some(name);
        } else if ppid == shell && ahead {
            front = Some(name);
        }
    }
    front.or(own).filter(|n| !n.is_empty())
}

/// O que o terminal recebe por uma tecla que não é texto.
fn bytes(stroke: &Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    let (key, m) = (stroke.key.as_str(), &stroke.modifiers);
    if m.platform {
        return None;
    }
    let with = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.control as u8;
    let letter = |c: char| match (with, app_cursor) {
        (1, true) => format!("\x1bO{c}"),
        (1, false) => format!("\x1b[{c}"),
        _ => format!("\x1b[1;{with}{c}"),
    };
    let number = |n: u8| if with == 1 { format!("\x1b[{n}~") } else { format!("\x1b[{n};{with}~") };
    let f = |c: char| if with == 1 { format!("\x1bO{c}") } else { format!("\x1b[1;{with}{c}") };
    let esc = |s: &str| if m.alt { format!("\x1b{s}") } else { s.to_string() };
    let text = match key {
        "enter" => esc("\r"),
        "tab" if m.shift => "\x1b[Z".into(),
        "tab" => esc("\t"),
        "backspace" => esc(if m.control { "\x08" } else { "\x7f" }),
        "escape" => esc("\x1b"),
        "up" => letter('A'),
        "down" => letter('B'),
        "right" => letter('C'),
        "left" => letter('D'),
        "home" => letter('H'),
        "end" => letter('F'),
        "insert" => number(2),
        "delete" => number(3),
        "pageup" => number(5),
        "pagedown" => number(6),
        "f1" => f('P'),
        "f2" => f('Q'),
        "f3" => f('R'),
        "f4" => f('S'),
        "f5" => number(15),
        "f6" => number(17),
        "f7" => number(18),
        "f8" => number(19),
        "f9" => number(20),
        "f10" => number(21),
        "f11" => number(23),
        "f12" => number(24),
        _ if m.control => {
            let c = match key {
                "space" | "2" | "@" => 0,
                "/" | "7" | "_" | "-" => 0x1f,
                "3" | "[" => 0x1b,
                "4" | "\\" => 0x1c,
                "5" | "]" => 0x1d,
                "6" | "^" => 0x1e,
                "8" => 0x7f,
                _ if key.len() == 1 && key.as_bytes()[0].is_ascii_alphabetic() => key.as_bytes()[0] & 0x1f,
                _ => return None,
            };
            let mut out = if m.alt { vec![0x1b] } else { vec![] };
            out.push(c);
            return Some(out);
        }
        // no Mac, Option escreve símbolos
        _ if m.alt && !cfg!(target_os = "macos") => {
            let c = if key == "space" { " " } else { stroke.key_char.as_deref().unwrap_or(key) };
            if c.chars().count() != 1 {
                return None;
            }
            format!("\x1b{}", if m.shift { c.to_uppercase() } else { c.into() })
        }
        _ => return None,
    };
    Some(text.into_bytes())
}

/// Texto colado. Marcado, o shell não roda cada linha; o que fecharia a marca antes da hora sai.
pub fn pasted(text: &str, marked: bool) -> Vec<u8> {
    if marked {
        format!("\x1b[200~{}\x1b[201~", text.replace(['\x1b', '\x03'], "")).into_bytes()
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

/// O mouse, no formato que o programa de tela cheia entende.
fn mouse(button: u8, down: bool, col: usize, row: usize, sgr: bool) -> Vec<u8> {
    if sgr {
        return format!("\x1b[<{button};{};{}{}", col + 1, row + 1, if down { 'M' } else { 'm' }).into_bytes();
    }
    // o formato antigo não alcança além da casa 223
    if col.max(row) >= 223 {
        return vec![];
    }
    let button = if down { button } else { 3 + (button & !3) };
    vec![0x1b, b'[', b'M', 32 + button, 33 + col as u8, 33 + row as u8]
}

const DARK: [u32; 16] = [
    0x383838, 0xf87171, 0x4ade80, 0xfbbf24, 0x60a5fa, 0xc084fc, 0x22d3ee, 0xd5d5d5, 0x7d7d7d, 0xfca5a5, 0x86efac, 0xfde047, 0x93c5fd,
    0xd8b4fe, 0x67e8f9, 0xfafafa,
];
/// No claro, os "brancos" escurecem: texto branco sumiria no fundo.
const LIGHT: [u32; 16] = [
    0x171717, 0xdc2626, 0x15803d, 0xa16207, 0x2563eb, 0x9333ea, 0x0e7490, 0x737373, 0x8a8a8a, 0xb91c1c, 0x166534, 0x854d0e, 0x1d4ed8,
    0x7e22ce, 0x155e75, 0x404040,
];

fn indexed(i: usize, d: &Ds) -> Hsla {
    const BG: usize = NamedColor::Background as usize;
    const DIM: usize = NamedColor::DimBlack as usize;
    let hex = match i {
        0..16 => (if d.dark { DARK } else { LIGHT })[i],
        16..232 => {
            let n = i as u32 - 16;
            let v = |c: u32| if c == 0 { 0 } else { 55 + 40 * c };
            (v(n / 36) << 16) | (v(n / 6 % 6) << 8) | v(n % 6)
        }
        232..=255 => (8 + 10 * (i as u32 - 232)) * 0x010101,
        BG => return d.surface_side,
        _ if (DIM..DIM + 8).contains(&i) => return indexed(i - DIM, d).opacity(0.6),
        _ if i == NamedColor::DimForeground as usize => return d.text_primary.opacity(0.6),
        _ => return d.text_primary,
    };
    rgb(hex).into()
}

fn color(c: Color, own: &Colors, d: &Ds) -> Hsla {
    let i = match c {
        Color::Spec(c) => return hsla_of(c),
        Color::Indexed(i) => i as usize,
        Color::Named(n) => n as usize,
    };
    own[i].map_or_else(|| indexed(i, d), hsla_of)
}

fn hsla_of(c: Rgb) -> Hsla {
    rgb(((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32).into()
}

/// Um trecho de texto com o mesmo jeito.
#[derive(PartialEq, Debug)]
struct Piece {
    row: usize,
    col: usize,
    cells: usize,
    text: String,
    color: Hsla,
    flags: Flags,
}

/// O que há na tela agora, pronto para desenhar.
#[derive(Default)]
struct Picture {
    /// fundos: linha, coluna, quantas casas, cor
    fills: Vec<(usize, usize, usize, Hsla)>,
    marks: Vec<(usize, usize, usize)>,
    pieces: Vec<Piece>,
    /// linha, coluna, casas, formato, letra embaixo
    cursor: Option<(usize, usize, usize, CursorShape, char)>,
}

fn picture<T: EventListener>(term: &Term<T>, d: &Ds) -> Picture {
    let style = Flags::BOLD | Flags::ITALIC | Flags::ALL_UNDERLINES | Flags::STRIKEOUT;
    let content = term.renderable_content();
    let offset = content.display_offset as i32;
    let rows = term.screen_lines() as i32;
    let mut out = Picture::default();
    let under = content.cursor.point;
    let row = under.line.0 + offset;
    if content.cursor.shape != CursorShape::Hidden && (0..rows).contains(&row) {
        let cell = &term.grid()[under];
        let wide = if cell.flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
        out.cursor = Some((row as usize, under.column.0, wide, content.cursor.shape, cell.c));
    }
    for cell in content.display_iter {
        let (row, col, flags) = ((cell.point.line.0 + offset) as usize, cell.point.column.0, cell.flags);
        let (mut fg, mut bg) = (color(cell.fg, content.colors, d), color(cell.bg, content.colors, d));
        let mut filled = cell.bg != Color::Named(NamedColor::Background);
        if flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
            filled = true;
        }
        if filled {
            match out.fills.last_mut() {
                Some((r, c, n, b)) if *r == row && *c + *n == col && *b == bg => *n += 1,
                _ => out.fills.push((row, col, 1, bg)),
            }
        }
        if content.selection.is_some_and(|s| s.contains(cell.point)) {
            match out.marks.last_mut() {
                Some((r, c, n)) if *r == row && *c + *n == col => *n += 1,
                _ => out.marks.push((row, col, 1)),
            }
        }
        if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER | Flags::HIDDEN) {
            continue;
        }
        let blank = matches!(cell.c, ' ' | '\t' | '\0') && cell.zerowidth().is_none();
        if blank && !flags.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT) {
            continue;
        }
        if flags.contains(Flags::DIM) {
            fg = fg.opacity(0.6);
        }
        let (kind, extra) = (flags & style, cell.zerowidth().unwrap_or_default());
        let c = if blank { ' ' } else { cell.c };
        // só letras simples andam juntas: uma larga ou composta teria outra largura na fonte
        let plain = c.is_ascii() && extra.is_empty();
        match out.pieces.last_mut() {
            Some(p) if plain && p.row == row && p.col + p.cells == col && p.color == fg && p.flags == kind && p.text.is_ascii() => {
                p.text.push(c);
                p.cells += 1;
            }
            _ => {
                let text = std::iter::once(c).chain(extra.iter().copied()).collect();
                let cells = if flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
                out.pieces.push(Piece { row, col, cells, text, color: fg, flags: kind });
            }
        }
    }
    out
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (me, us) = (cx.entity(), cx.entity());
        div()
            .id("shell")
            .track_focus(&self.focus)
            .size_full()
            .px(px(PAD.0))
            .py(px(PAD.1))
            .cursor_text()
            .overflow_hidden()
            .on_any_mouse_down(cx.listener(|me, ev, window, cx| me.press(ev, window, cx)))
            .on_scroll(cx.listener(|me, ev, _, cx| me.wheel(ev, cx)))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let font = font(cx.theme().mono_font_family.clone());
                        let text = window.text_system();
                        let cell = text.ch_advance(text.resolve_font(&font), px(FONT_SIZE)).map_or(8., f32::from).max(1.);
                        let d = ds(cx);
                        me.update(cx, |me, _| {
                            me.fit(bounds, cell);
                            let picture = picture(&me.term.lock(), &d);
                            (picture, font, cell)
                        })
                    },
                    move |bounds, (picture, font, cell), window, cx| {
                        let (focus, marked) = {
                            let me = us.read(cx);
                            (me.focus.clone(), me.marked.clone())
                        };
                        window.handle_input(&focus, ElementInputHandler::new(bounds, us.clone()), cx);
                        let v = us.clone();
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble {
                                v.update(cx, |me, cx| me.moved(ev, cx));
                            }
                        });
                        let v = us.clone();
                        window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                v.update(cx, |me, cx| me.release(ev.position, &ev.modifiers, cx));
                            }
                        });
                        paint(&picture, &font, cell, bounds, &marked, focus.is_focused(window), window, cx);
                    },
                )
                .size_full(),
            )
    }
}

#[allow(clippy::too_many_arguments)]
fn paint(all: &Picture, font: &Font, cell: f32, bounds: Bounds<Pixels>, marked: &str, focused: bool, window: &mut Window, cx: &mut App) {
    let d = ds(cx);
    let selection = cx.theme().selection;
    let place = |row: usize, col: usize| bounds.origin + point(px(col as f32 * cell), px(row as f32 * LINE));
    let block = |row, col, n: usize| Bounds::new(place(row, col), size(px(n as f32 * cell), px(LINE)));
    for (row, col, n, color) in &all.fills {
        window.paint_quad(fill(block(*row, *col, *n), *color));
    }
    for (row, col, n) in &all.marks {
        window.paint_quad(fill(block(*row, *col, *n), selection));
    }
    let write = |row: usize, col: usize, text: &str, color: Hsla, flags: Flags, window: &mut Window, cx: &mut App| {
        let mut font = font.clone();
        if flags.contains(Flags::BOLD) {
            font.weight = FontWeight::BOLD;
        }
        if flags.contains(Flags::ITALIC) {
            font.style = FontStyle::Italic;
        }
        let run = TextRun {
            len: text.len(),
            font,
            color,
            background_color: None,
            underline: flags.intersects(Flags::ALL_UNDERLINES).then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(color),
                wavy: flags.contains(Flags::UNDERCURL),
            }),
            strikethrough: flags.contains(Flags::STRIKEOUT).then(|| StrikethroughStyle { thickness: px(1.), color: Some(color) }),
        };
        let wide = text.is_ascii().then_some(px(cell));
        let line = window.text_system().shape_line(text.to_string().into(), px(FONT_SIZE), &[run], wide);
        let _ = line.paint(place(row, col), px(LINE), TextAlign::Left, None, window, cx);
    };
    for p in &all.pieces {
        write(p.row, p.col, &p.text, p.color, p.flags, window, cx);
    }
    let Some((row, col, n, shape, under)) = all.cursor else { return };
    if !marked.is_empty() {
        let n = marked.chars().count();
        window.paint_quad(fill(block(row, col, n), d.surface_side));
        write(row, col, marked, d.text_primary, Flags::UNDERLINE, window, cx);
        return;
    }
    let at = block(row, col, n);
    match shape {
        _ if !focused => window.paint_quad(outline(at, d.text_subtle, BorderStyle::Solid)),
        CursorShape::Beam => window.paint_quad(fill(Bounds::new(at.origin, size(px(2.), px(LINE))), d.text_primary)),
        CursorShape::Underline => {
            let low = at.origin + point(px(0.), px(LINE - 2.));
            window.paint_quad(fill(Bounds::new(low, size(at.size.width, px(2.))), d.text_primary));
        }
        CursorShape::HollowBlock => window.paint_quad(outline(at, d.text_primary, BorderStyle::Solid)),
        _ => {
            window.paint_quad(fill(at, d.text_primary));
            if !matches!(under, ' ' | '\t' | '\0') {
                write(row, col, &under.to_string(), d.surface_side, Flags::empty(), window, cx);
            }
        }
    }
}

/// O texto chega por aqui, já com os acentos e os teclados de outras línguas resolvidos.
impl EntityInputHandler for Shell {
    fn text_for_range(&mut self, _: std::ops::Range<usize>, _: &mut Option<std::ops::Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        None
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<std::ops::Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        cx.notify();
    }

    fn replace_text_in_range(&mut self, _: Option<std::ops::Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        self.typed(text.replace('\n', "\r").into_bytes(), cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = text.into();
        cx.notify();
    }

    /// Onde a janelinha de outros teclados deve aparecer: no cursor.
    fn bounds_for_range(&mut self, _: std::ops::Range<usize>, area: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let at = self.term.lock().grid().cursor.point;
        let place = area.origin + point(px(at.column.0 as f32 * self.cell), px(at.line.0 as f32 * LINE));
        Some(Bounds::new(place, size(px(self.cell), px(LINE))))
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{Ds, Grid, Picture, bytes, children, indexed, mouse, pasted, picture, in_front};
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::cell::Flags;
    use alacritty_terminal::term::{Config, Term};
    use alacritty_terminal::vte::ansi::Processor;
    use gpui_kit::Keystroke;

    fn shown(text: &str) -> Picture {
        let mut term = Term::new(Config::default(), &Grid { cols: 20, rows: 3 }, VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, text.as_bytes());
        picture(&term, &Ds::dark())
    }

    fn key(name: &'static str) -> Option<String> {
        bytes(&Keystroke::parse(name).unwrap(), false).map(|b| String::from_utf8(b).unwrap())
    }

    #[test]
    fn the_screen_keeps_colours_and_places() {
        let p = shown("ab \x1b[31;1mcd\x1b[0m\r\n\x1b[42m  \x1b[0m日本 ç");
        let all: Vec<_> = p.pieces.iter().map(|p| (p.row, p.col, p.cells, p.text.as_str())).collect();
        assert_eq!(all, [(0, 0, 2, "ab"), (0, 3, 2, "cd"), (1, 2, 2, "日"), (1, 4, 2, "本"), (1, 7, 1, "ç")]);
        assert_eq!((p.pieces[1].color, p.pieces[1].flags), (indexed(1, &Ds::dark()), Flags::BOLD));
        assert_eq!(p.fills, [(1, 0, 2, indexed(2, &Ds::dark()))]);
        assert_eq!(p.cursor.map(|c| (c.0, c.1)), Some((1, 8)));
        // o programa escondeu o cursor
        assert!(shown("\x1b[?25l").cursor.is_none());
    }

    #[test]
    fn keys_become_what_programs_expect() {
        let sent = |name: &'static str, what: &str| assert_eq!(key(name).as_deref(), Some(what), "{name}");
        sent("enter", "\r");
        sent("ctrl-c", "\x03");
        sent("ctrl-d", "\x04");
        sent("backspace", "\x7f");
        sent("shift-tab", "\x1b[Z");
        sent("up", "\x1b[A");
        sent("ctrl-right", "\x1b[1;5C");
        sent("delete", "\x1b[3~");
        sent("f5", "\x1b[15~");
        sent("alt-b", "\x1bb");
        assert_eq!(bytes(&Keystroke::parse("up").unwrap(), true).unwrap(), b"\x1bOA");
        // texto vai pelo outro caminho, com acento e tudo
        assert!(key("a").is_none() && key("space").is_none() && key("shift-a").is_none());
    }

    #[test]
    fn a_paste_does_not_run_by_itself() {
        assert_eq!(pasted("a\nb\x1b[201~c", true), b"\x1b[200~a\nb[201~c\x1b[201~");
        assert_eq!(pasted("a\r\nb\n", false), b"a\rb\r");
    }

    #[test]
    fn the_mouse_is_reported_in_both_ways() {
        assert_eq!(mouse(0, false, 4, 2, true), b"\x1b[<0;5;3m");
        assert_eq!(mouse(0, true, 0, 0, false), b"\x1b[M !!");
        assert_eq!(mouse(0, false, 0, 0, false), b"\x1b[M#!!");
        assert!(mouse(0, true, 300, 0, false).is_empty());
    }

    #[test]
    fn what_runs_in_the_shell_is_found() {
        let table = "    1 Ss   systemd\n  700 Sl+  npm run dev\n  700 Z    old\n  701 S    /usr/bin/vim\n";
        assert_eq!(children(table, &[700]), ["npm run dev"]);
        assert_eq!(children(table, &[701]), ["vim"]);
        assert!(children(table, &[9]).is_empty());
    }

    #[test]
    fn a_tab_is_named_after_what_is_in_front() {
        let table = "  700     1 Ss   -fish\n  701   700 S    sleep\n  702   700 Sl+  /usr/bin/ollama\n  703     1 Ss+  /bin/zsh\n  704   703 Z+   old\n  705     1 Ss   fish\n  706   705 S    sleep\n";
        assert_eq!(in_front(table, 700).as_deref(), Some("ollama"));
        assert_eq!(in_front(table, 703).as_deref(), Some("zsh"));
        // o que roda por trás não dá nome à aba
        assert_eq!(in_front(table, 705).as_deref(), Some("fish"));
        assert_eq!(in_front(table, 9), None);
    }
}
