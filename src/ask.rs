//! As telas em que o agente pede uma escolha (modelo, permissão, confiar na pasta, perguntas),
//! desenhadas com a cara do Melven. Quem manda segue sendo o menu do próprio agente: aqui o texto
//! dele é lido e cada clique vira a tecla que ele espera. O que não der para entender aparece como
//! veio (`MelvenApp::render_menu`).
use crate::ds::{self, Ds, Variant, button, ds, icon, icon_button};
use crate::term::{Cmd, Menu};
use crate::MelvenApp;
use gpui_kit::component::{ActiveTheme, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Largura do terminal dos agentes: uma linha que chega perto dela continua na seguinte.
const FULL: usize = 74;

#[derive(Debug, PartialEq, Clone)]
pub enum Part {
    Text(String),
    /// comando ou caminho, em letra de código
    Code(String),
}

#[derive(Debug, PartialEq, Clone, Default)]
pub struct Choice {
    pub label: String,
    pub detail: String,
    /// é a que vale hoje
    pub on: bool,
}

/// Um ajuste que anda com ← e →.
#[derive(Debug, PartialEq, Clone)]
pub enum Level {
    /// só o nome do nível de agora
    Now(String),
    /// todos os níveis, e o de agora
    All(Vec<String>, usize),
}

#[derive(Debug, PartialEq, Clone, Default)]
pub struct Sheet {
    pub title: String,
    pub before: Vec<Part>,
    pub choices: Vec<Choice>,
    pub level: Option<Level>,
    pub after: Vec<Part>,
    /// outras teclas que a tela oferece: o que apertar e o que faz
    pub keys: Vec<(Vec<String>, String)>,
    pub cancel: bool,
    /// a lista continua para baixo
    pub more: bool,
}

fn rule(l: &str) -> bool {
    let l = l.trim();
    let bar = |c: char| matches!(c, '─' | '╌' | '▔' | '━');
    // na borda de cima o Claude às vezes escreve um aviso dele
    l.starts_with("▔▔▔▔") || (l.chars().count() >= 8 && l.chars().all(bar))
}

/// Junta uma linha à anterior, se for a mesma frase quebrada pela largura do terminal.
fn wraps(before: &str, next: &str) -> bool {
    before.chars().count() + 1 + next.split_whitespace().next().map_or(0, |w| w.chars().count()) > FULL
}

fn join(to: &mut String, more: &str) {
    if !to.is_empty() && !to.ends_with('/') {
        to.push(' ');
    }
    to.push_str(more);
}

fn parts(lines: &[String]) -> Vec<Part> {
    let mut out: Vec<Part> = vec![];
    // a linha de cima, se ainda é o mesmo trecho
    let mut above: Option<&str> = None;
    for raw in lines {
        let l = raw.trim();
        if l.is_empty() || rule(l) {
            above = None;
            continue;
        }
        // campo de busca vazio
        if l == "Search:" {
            continue;
        }
        let quoted = l.strip_prefix("│").map(|c| c.strip_prefix(' ').unwrap_or(c)).or(l.strip_prefix("$ "));
        let deeper = above.is_some_and(|a| a.trim_end().ends_with(':') && indent(raw) > indent(a));
        match (out.last_mut(), quoted) {
            (Some(Part::Code(c)), code) if above.is_some() => {
                c.push('\n');
                c.push_str(code.unwrap_or(l));
            }
            (_, Some(code)) => out.push(Part::Code(code.into())),
            _ if deeper => out.push(Part::Code(l.into())),
            (Some(Part::Text(t)), _) if above.is_some() => {
                if above.is_some_and(|a| wraps(a, l)) {
                    join(t, l);
                } else {
                    t.push('\n');
                    t.push_str(l);
                }
            }
            _ => out.push(Part::Text(l.into())),
        }
        above = Some(raw);
    }
    out
}

fn indent(l: &str) -> usize {
    l.chars().take_while(|c| *c == ' ').count()
}

/// Tira do fim ou do meio do nome o que marca a opção de agora: "✔", "(current)", "(current · 400000)".
fn mark_off(label: &str) -> (String, bool) {
    let mut l = label.replace(['✔', '✓', '\u{fe0f}'], "");
    let mut on = l.len() != label.len();
    if let Some(a) = l.find("(current")
        && let Some(b) = l[a..].find(')')
    {
        l.replace_range(a..a + b + 1, "");
        on = true;
    }
    // o Codex repete no fim a tecla que escolhe: "(y)", "(esc)"
    let mut l = l.trim().to_string();
    if let Some((name, key)) = l.rsplit_once(" (")
        && let Some(key) = key.strip_suffix(')')
        && (key == "esc" || (key.len() == 1 && key.chars().all(|c| c.is_ascii_lowercase())))
    {
        l = name.trim().into();
    }
    (l, on)
}

fn choice(line: &str) -> Choice {
    let l = line.trim_start().trim_start_matches(['❯', '›', '>']).trim_start();
    let l = match l.split_once('.') {
        Some((n, rest)) if n.parse::<u8>().is_ok() => rest,
        _ => l,
    };
    let l = l.trim_start().trim_start_matches('▸').trim_start();
    let (label, detail) = l.split_once("  ").unwrap_or((l, ""));
    // "Gemini Carbon     (current · 400000)": a marca vem na coluna do detalhe
    let (label, on) = mark_off(label);
    let (detail, too) = mark_off(detail);
    let label = label.replacen("[ ] ", "☐ ", 1).replacen("[x] ", "☑ ", 1);
    Choice { label, detail, on: on || too }
}

/// As teclas do rodapé: "tab to amend · ctrl+x r to report · esc to cancel".
fn footer(line: &str, sheet: &mut Sheet) -> bool {
    let l = line.trim().trim_start_matches("Keyboard:").trim();
    let low = l.to_lowercase();
    if !["esc ", "enter ", "navigate", "tab to "].iter().any(|k| low.contains(k)) {
        return false;
    }
    sheet.cancel |= low.contains("esc ");
    for piece in l.split(" · ").flat_map(|p| p.split("  ")).map(str::trim) {
        let Some((key, mut does)) = piece.split_once(' ') else { continue };
        let mut keys = match key {
            "tab" => vec!["Tab".to_string()],
            k if k.len() == 1 && k.chars().all(|c| c.is_ascii_lowercase()) => vec![k.into()],
            k => match k.strip_prefix("ctrl+") {
                Some(c) if c.len() == 1 && c.chars().all(|c| c.is_ascii_lowercase()) => vec![format!("C-{c}")],
                _ => continue,
            },
        };
        if let Some((second, rest)) = does.split_once(' ').filter(|(s, _)| s.len() == 1) {
            keys.push(second.into());
            does = rest;
        }
        let does = does.trim_start_matches("to ").trim();
        let mut c = does.chars();
        if let Some(first) = c.next() {
            sheet.keys.push((keys, first.to_uppercase().collect::<String>() + c.as_str()));
        }
    }
    true
}

/// A linha de um ajuste, e quantas linhas ele ocupa.
fn level(lines: &[String]) -> Option<(Level, usize)> {
    let l = lines[0].trim();
    if let Some((name, _)) = l.split_once("←/→ to adjust") {
        let name = name.trim_start_matches(|c: char| !c.is_alphanumeric()).trim();
        return (!name.is_empty()).then(|| (Level::Now(name.into()), 1));
    }
    if !l.contains('◂') || !l.contains('◉') {
        return None;
    }
    let dots: Vec<char> = l.chars().filter(|c| matches!(c, '●' | '○' | '◉')).collect();
    let names: Vec<String> = lines.get(1)?.split_whitespace().map(String::from).collect();
    let at = dots.iter().position(|c| *c == '◉')?;
    (names.len() == dots.len()).then_some((Level::All(names, at), 2))
}

/// A tela como o app a desenha; `None` quando não há opções ou falta entender alguma coisa.
pub fn read(menu: &Menu) -> Option<Sheet> {
    let (first, last) = (*menu.options.first()?, *menu.options.last()?);
    let mut sheet = Sheet { before: parts(&menu.lines[..first]), ..Default::default() };
    match sheet.before.first_mut() {
        Some(Part::Text(t)) => {
            let (title, rest) = t.split_once('\n').map_or((t.clone(), None), |(a, b)| (a.into(), Some(b.to_string())));
            sheet.title = title.trim_end_matches(':').into();
            match rest {
                Some(rest) => *t = rest,
                None => drop(sheet.before.remove(0)),
            }
        }
        _ => sheet.title = "Choose an option".into(),
    }
    let mut end = last + 1;
    while menu.lines.get(end).is_some_and(|l| !l.trim().is_empty() && !rule(l)) {
        end += 1;
    }
    let mut above = "";
    for i in first..end {
        let l = &menu.lines[i];
        if menu.options.contains(&i) {
            sheet.choices.push(choice(l));
        } else if matches!(l.trim(), "↓" | "↑") {
            sheet.more |= l.trim() == "↓";
        } else if !l.trim().is_empty() && !rule(l) {
            // o rodapé pode vir logo embaixo da última opção
            if i > last && footer(l, &mut sheet) {
                continue;
            }
            let c = sheet.choices.last_mut()?;
            if c.detail.is_empty() && wraps(above, l.trim()) {
                join(&mut c.label, l.trim());
                c.label = mark_off(&c.label).0;
            } else {
                join(&mut c.detail, l.trim());
            }
        }
        above = l;
    }
    if sheet.choices.iter().any(|c| c.label.is_empty()) {
        return None;
    }
    let mut rest = vec![];
    let mut i = end;
    while i < menu.lines.len() {
        if let Some((l, n)) = level(&menu.lines[i..]) {
            sheet.level = Some(l);
            i += n;
            continue;
        }
        if !footer(&menu.lines[i], &mut sheet) {
            rest.push(menu.lines[i].clone());
        }
        i += 1;
    }
    sheet.after = parts(&rest);
    Some(sheet)
}

fn draw(parts: &[Part], mono: &SharedString, d: &Ds) -> Vec<Div> {
    parts
        .iter()
        .map(|p| match p {
            Part::Text(t) => div().text_size(px(13.)).line_height(px(20.)).text_color(d.text_secondary).child(t.clone()),
            Part::Code(c) => div()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(8.))
                .bg(d.surface_muted)
                .font_family(mono.clone())
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(d.text_primary)
                .child(c.clone()),
        })
        .collect()
}

impl MelvenApp {
    fn press(&mut self, keys: &[String], window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |s, cx| s.focus(window, cx));
        for k in keys {
            self.type_in(Cmd::Key(k.clone()), cx);
        }
    }

    pub(crate) fn render_sheet(&self, sheet: Sheet, selected: usize, cx: &mut Context<Self>) -> AnyElement {
        let d = ds(cx);
        let mono = cx.theme().mono_font_family.clone();
        let hover = d.hover;
        let close = sheet.cancel.then(|| {
            let el = icon_button("ask-close", "close", true, &d);
            self.tip(el, "ask-close", "Cancel (Esc)", ds::Side::Top, cx)
                .on_click(cx.listener(|this, _, window, cx| this.press(&["Escape".into()], window, cx)))
        });
        let head = div()
            .h_flex()
            .items_start()
            .gap(px(8.))
            .child(ds_title(&sheet.title, &d).flex_1().min_w_0())
            .children(close);
        let mut list = div().v_flex().gap(px(2.));
        for (n, c) in sheet.choices.iter().enumerate() {
            let row = div()
                .id(("ask", n))
                .h_flex()
                .items_center()
                .gap(px(12.))
                .px(px(8.))
                .py(px(6.))
                .rounded(px(8.))
                .cursor_pointer()
                .when(n == selected, |s| s.bg(hover))
                .when(n != selected, |s| s.hover(move |s| s.bg(hover)))
                .child(
                    div()
                        .v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_size(px(14.)).line_height(px(20.)).text_color(d.text_primary).child(c.label.clone()))
                        .when(!c.detail.is_empty(), |s| {
                            s.child(div().text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary).child(c.detail.clone()))
                        }),
                )
                .when(c.on, |s| s.child(icon("check", 16., d.icon_default)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.input.update(cx, |s, cx| s.focus(window, cx));
                    this.type_in(Cmd::Pick(n), cx)
                }));
            list = list.child(row);
        }
        if sheet.more {
            // descer da última opção traz as que faltam
            let steps = vec!["Down".to_string(); sheet.choices.len().saturating_sub(selected)];
            list = list.child(
                button("ask-more", "Show more", None, Variant::Quiet, &d)
                    .on_click(cx.listener(move |this, _, window, cx| this.press(&steps, window, cx))),
            );
        }
        let level = sheet.level.as_ref().map(|l| match l {
            Level::Now(name) => {
                let step = |id: &'static str, sign: &'static str, key: &'static str| {
                    button(id, sign, None, Variant::Secondary, &d)
                        .on_click(cx.listener(move |this, _, window, cx| this.press(&[key.into()], window, cx)))
                };
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().text_size(px(13.)).text_color(d.text_primary).child(name.clone()))
                    .child(step("ask-less", "−", "Left"))
                    .child(step("ask-plus", "+", "Right"))
            }
            Level::All(names, at) => {
                let at = *at;
                let mut row = div().h_flex().gap(px(2.)).p(px(2.)).rounded(px(10.)).bg(d.surface_muted);
                for (n, name) in names.iter().enumerate() {
                    let keys = vec![if n < at { "Left" } else { "Right" }.to_string(); n.abs_diff(at)];
                    row = row.child(
                        div()
                            .id(("ask-level", n))
                            .flex_1()
                            .h(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.))
                            .text_size(px(13.))
                            .text_color(if n == at { d.text_primary } else { d.text_secondary })
                            .cursor_pointer()
                            .when(n == at, |s| s.bg(d.surface_raised))
                            .when(n != at, |s| s.hover(move |s| s.bg(hover)))
                            .child(name.clone())
                            .on_click(cx.listener(move |this, _, window, cx| this.press(&keys, window, cx))),
                    );
                }
                row
            }
        });
        let mut keys = div().h_flex().flex_wrap().gap(px(8.));
        for (n, (press, does)) in sheet.keys.iter().enumerate() {
            let press = press.clone();
            keys = keys.child(
                button(("ask-key", n), does.clone(), None, Variant::Secondary, &d)
                    .on_click(cx.listener(move |this, _, window, cx| this.press(&press, window, cx))),
            );
        }
        let pad = |s: Div| s.px(px(8.));
        div()
            .id("term-menu")
            .v_flex()
            .gap(px(10.))
            .p(px(6.))
            .max_h(px(460.))
            .overflow_y_scroll()
            .child(pad(head))
            .children(draw(&sheet.before, &mono, &d).into_iter().map(|p| div().px(px(8.)).child(p)))
            .child(list)
            .children(level.map(|l| div().px(px(8.)).child(l)))
            .children(draw(&sheet.after, &mono, &d).into_iter().map(|p| div().px(px(8.)).child(p)))
            .when(!sheet.keys.is_empty(), |s| s.child(pad(keys)))
            .into_any_element()
    }
}

fn ds_title(text: &str, d: &Ds) -> Div {
    crate::label(text, d)
}

#[cfg(test)]
mod tests {
    use super::{Choice, Level, Part, Sheet, read};
    use crate::term::{Menu, menu_on};

    fn sheet(agent: &str, screen: &str) -> Sheet {
        read(&menu_on(agent, screen).unwrap()).unwrap()
    }

    fn labels(s: &Sheet) -> Vec<&str> {
        s.choices.iter().map(|c| c.label.as_str()).collect()
    }

    #[test]
    fn model_lists() {
        let s = sheet("claude", include_str!("term/claude-modelos.txt"));
        assert_eq!(s.title, "Select model");
        assert_eq!(labels(&s), ["Default (recommended)", "Opus 5.6", "Sonnet 5.6", "Fable 5.2", "Haiku 5.5", "More models"]);
        assert_eq!(s.choices[1], Choice { label: "Opus 5.6".into(), detail: "For complex work and everyday tasks".into(), on: true });
        assert_eq!(s.level, Some(Level::Now("Medium effort (default)".into())));
        assert_eq!(s.keys, [(vec!["s".to_string()], "Use this session only".to_string())]);
        assert!(s.cancel && s.after.is_empty());

        let s = sheet("codex", include_str!("term/codex-modelos.txt"));
        assert_eq!((s.title.as_str(), s.choices.len(), s.more, s.cancel), ("Select Model and Effort", 8, true, true));
        assert_eq!(s.choices[1].detail, "Previous generation model for complex coding and professional work.");
        assert!(s.choices[0].on && s.choices[0].label == "GPT-6.3 Astra");

        let s = sheet("gemini", include_str!("term/agy-modelos.txt"));
        assert_eq!((s.title.as_str(), s.choices.len()), ("Switch Model", 7));
        assert!(s.choices[1].on && s.choices[1].label == "Gemini Carbon" && s.choices[1].detail.is_empty());
        assert_eq!(s.level, Some(Level::All(["low", "medium", "high"].map(String::from).into(), 2)));
        assert!(s.before.is_empty() && s.keys.is_empty() && s.cancel);
    }

    #[test]
    fn permissions() {
        let s = sheet("claude", include_str!("term/claude-permissao.txt"));
        assert_eq!(s.title, "Bash command");
        assert!(matches!(&s.before[1], Part::Code(c) if c.starts_with("curl -s https") && c.contains("./pagina2.html")), "{s:?}");
        assert!(s.choices[1].label.ends_with("commands in /home/pessoa/projeto") && s.choices[1].detail.is_empty(), "{s:?}");
        assert_eq!(s.keys.iter().map(|k| k.0.len()).collect::<Vec<_>>(), [1, 2]);

        let s = sheet("codex", include_str!("term/codex-permissao.txt"));
        assert_eq!((s.title.as_str(), s.choices[0].label.as_str()), ("Would you like to run the following command?", "Yes, proceed"));
        assert!(s.before.iter().any(|p| matches!(p, Part::Code(c) if c.starts_with("touch /home"))), "{s:?}");
        assert!(s.choices[1].label.contains("`touch /home/pessoa/") && s.cancel, "{s:?}");

        let s = sheet("gemini", include_str!("term/agy-permissao.txt"));
        assert!(s.before.iter().any(|p| matches!(p, Part::Code(c) if c.starts_with("curl"))), "{s:?}");
        assert_eq!((s.choices.len(), s.choices[3].label.as_str()), (4, "No, cancel"));
        assert!(s.choices[1].label.ends_with("./pagina2.html'"), "{s:?}");
    }

    #[test]
    fn questions_and_trust() {
        let s = sheet("claude", include_str!("term/ask-claude.txt"));
        assert_eq!((s.title.as_str(), s.choices[0].label.as_str()), ("Ask · Cor", "Azul"));
        assert!(s.choices[0].detail.starts_with("Tom frio") && s.choices.len() == 4);
        let s = sheet("claude", include_str!("term/plan-claude.txt"));
        assert_eq!((s.title.as_str(), s.choices.len()), ("Ready to code?", 3));
        assert!(s.before.iter().any(|p| matches!(p, Part::Text(t) if t.contains("conferir com ls que ele") && t.contains("existe."))), "{s:?}");
        let s = sheet("claude", include_str!("term/trust-claude.txt"));
        assert_eq!((s.title.as_str(), labels(&s)), ("Trust this folder?", vec!["No, exit", "Yes, I trust this folder"]));
        let s = sheet("gemini", include_str!("term/trust-agy.txt"));
        assert_eq!((s.title.as_str(), s.choices.len()), ("Accessing workspace", 2));
    }

    #[test]
    fn without_options_it_stays_as_it_came() {
        assert_eq!(read(&Menu { lines: vec!["Paste the code:".into()], ..Default::default() }), None);
    }
}
