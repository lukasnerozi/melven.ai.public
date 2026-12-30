//! O que o agente fez por trás da resposta: uma linha com a setinha, e a lista ao abrir.

use gpui_kit::component::StyledExt;
use gpui_kit::component::shimmer::ShimmerText;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::ds::{ds, icon};
use crate::{ChatRun, MelvenApp};

type Part = (String, String);

/// Separa os passos do que fica à vista. Tudo até a última ação vai para a lista;
/// o texto depois dela é a resposta. Erros que param a resposta ficam sempre à vista.
pub fn split(parts: &[Part], busy: bool) -> (Vec<usize>, Vec<usize>) {
    let Some(last) = parts.iter().rposition(|(k, _)| k == "tool" || k == "tool_err") else {
        return (vec![], (0..parts.len()).collect());
    };
    let (mut steps, mut shown): (Vec<_>, Vec<_>) = (0..parts.len()).partition(|&j| j <= last && !["error", "chart", "voice"].contains(&parts[j].0.as_str()));
    // terminou sem texto depois da última ação: o último recado é a resposta
    if !busy
        && !shown.iter().any(|&j| parts[j].0 == "md")
        && let Some(at) = steps.iter().rposition(|&j| parts[j].0 == "md")
    {
        shown.insert(0, steps.remove(at));
        shown.sort_unstable();
    }
    (steps, shown)
}

/// "$ cargo test" vira "Running cargo test"; "Edit src/main.rs" vira "Editing main.rs".
pub fn doing(tool: &str) -> String {
    let (name, arg) = tool.split_once(' ').unwrap_or((tool, ""));
    let file = || arg.rsplit('/').next().unwrap_or(arg).to_string();
    let text = match name {
        "$" => format!("Running {}", arg.lines().next().unwrap_or("")),
        "Edit" | "MultiEdit" | "NotebookEdit" => format!("Editing {}", file()),
        "Write" => format!("Writing {}", file()),
        "Read" => format!("Reading {}", file()),
        "Grep" | "Glob" | "Search" | "WebSearch" => format!("Searching {arg}"),
        "Chart" => "Drawing a chart".into(),
        "WebFetch" => format!("Opening {arg}"),
        _ => format!("Using {name}"),
    };
    let text = text.trim();
    if text.chars().count() > 60 { format!("{}…", text.chars().take(59).collect::<String>().trim_end()) } else { text.into() }
}

pub fn time(secs: u64) -> String {
    if secs < 60 { format!("{secs}s") } else { format!("{}m {}s", secs / 60, secs % 60) }
}

/// O que o agente está fazendo, com o brilho que passa pelas letras.
pub fn shimmer(id: impl Into<ElementId>, text: impl Into<SharedString>, d: &crate::ds::Ds) -> AnyElement {
    ShimmerText::new(text.into())
        .id(id)
        .duration(std::time::Duration::from_millis(1800))
        .highlight_color(if d.dark { d.text_strong } else { d.neutral_300 })
        .truncate()
        .into_any_element()
}

fn summary(actions: usize, took: f64) -> String {
    let steps = format!("{actions} {}", if actions == 1 { "step" } else { "steps" });
    if took > 0. { format!("Worked for {} · {steps}", time(took.round().max(1.) as u64)) } else { steps }
}

impl MelvenApp {
    /// A linha do que o agente está fazendo (ou fez) e, se aberta, a lista dos passos.
    pub(crate) fn render_steps(
        &self,
        i: usize,
        parts: &[Part],
        steps: &[usize],
        took: f64,
        run: Option<&ChatRun>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if steps.is_empty() && run.is_none() {
            return None;
        }
        let d = ds(cx);
        let key = (self.current.clone().unwrap_or_default(), i);
        let open = self.steps_open.contains(&key);
        let on = open && !steps.is_empty();
        let shown = self.fx.slide(&format!("steps-{}-{i}", key.0), on);
        let fade = self.fx.show(&format!("steps-fade-{}-{i}", key.0), on, if on { 260 } else { 130 }).unwrap_or(0.);
        let tall = self.steps_tall.borrow().get(&key).copied().unwrap_or(0.);
        let (heights, tall_key) = (self.steps_tall.clone(), key.clone());
        let busy = run.is_some();
        let label = match run {
            Some(r) => div()
                .h_flex()
                .min_w_0()
                .child(if r.status == "Waiting for you" {
                    div().truncate().child(r.status.clone()).into_any_element()
                } else {
                    shimmer(("shimmer", i), r.status.clone(), &d)
                })
                .child(div().flex_none().child(format!(" · {}", time(r.started.elapsed().as_secs())))),
            None => {
                let actions = steps.iter().filter(|&&j| parts[j].0 == "tool").count().max(1);
                div().child(summary(actions, took))
            }
        };
        let row = div()
            .id(("steps", i))
            .h_flex()
            .items_center()
            .gap(px(6.))
            .max_w_full()
            .self_start()
            .text_size(px(14.))
            .line_height(px(22.))
            .text_color(d.text_secondary)
            .child(label)
            .when(!steps.is_empty(), |row| {
                let turn = shown.unwrap_or(0.) * std::f32::consts::PI;
                row.cursor_pointer()
                    .hover(|s| s.text_color(d.text_primary))
                    .child(icon("chevron", 12., d.icon_default).with_transformation(Transformation::rotate(radians(turn))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.steps_open.remove(&key) {
                            this.steps_open.insert(key.clone());
                        }
                        // relendo: a linha clicada fica onde está, em vez de ir para o fim
                        if !busy {
                            this.glide.to.set(this.glide.at.get());
                        }
                        cx.notify();
                    }))
            });
        let list = shown.map(|t| {
            let mut list = div()
                .v_flex()
                .gap(px(6.))
                .min_w_0()
                .pl(px(12.))
                .border_l_1()
                .border_color(d.meter_track)
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(d.text_secondary);
            for &j in steps {
                let (kind, text) = &parts[j];
                list = list.child(match kind.as_str() {
                    "md" => div()
                        .text_color(d.text_primary)
                        .child(crate::media::markdown(("step", i * 1000 + j), text.clone(), cx)),
                    "tool_err" => div().text_color(d.danger_text).child(text.clone()),
                    _ => div().child(text.clone()),
                });
            }
            // a lista tem sempre a altura inteira; o que cresce é o recorte em volta dela
            div()
                .v_flex()
                .min_w_0()
                .overflow_hidden()
                .opacity(fade)
                .when(t < 1., |s| s.h(px(tall * t)))
                .child(
                    div().relative().v_flex().flex_none().min_w_0().pt(px(8.)).child(list).child(
                        canvas(
                            move |bounds, _, _| {
                                heights.borrow_mut().insert(tall_key, f32::from(bounds.size.height));
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    ),
                )
        });
        Some(div().v_flex().min_w_0().child(row).children(list).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    // `use super::*` traria o `test` do GPUI, que não serve aqui
    use super::{Part, doing, split, summary, time};

    fn parts(kinds: &str) -> Vec<Part> {
        kinds.split(' ').map(|k| (k.to_string(), String::new())).collect()
    }

    #[test]
    fn only_the_answer_stays_in_the_chat() {
        assert_eq!(split(&parts("md tool tool md tool md"), false), (vec![0, 1, 2, 3, 4], vec![5]));
        // o texto que acabou de chegar fica à vista até vir outra ação
        assert_eq!(split(&parts("tool md"), true), (vec![0], vec![1]));
        assert_eq!(split(&parts("tool md tool"), true), (vec![0, 1, 2], vec![]));
        // sem ações não há lista
        assert_eq!(split(&parts("md info"), false), (vec![], vec![0, 1]));
        // o gráfico fica à vista, acima da resposta
        assert_eq!(split(&parts("tool chart tool md"), false), (vec![0, 2], vec![1, 3]));
        // o que foi dito na ligação também
        assert_eq!(split(&parts("tool voice tool md"), false), (vec![0, 2], vec![1, 3]));
        // erro que para a resposta nunca some; falha de um passo fica na lista
        assert_eq!(split(&parts("tool error tool_err md"), false), (vec![0, 2], vec![1, 3]));
    }

    #[test]
    fn never_ends_with_an_empty_answer() {
        assert_eq!(split(&parts("md tool md tool info"), false), (vec![0, 1, 3], vec![2, 4]));
        assert_eq!(split(&parts("tool"), false), (vec![0], vec![]));
    }

    #[test]
    fn labels() {
        assert_eq!(doing("$ cargo test"), "Running cargo test");
        assert_eq!(doing("Edit /a/b/main.rs"), "Editing main.rs");
        assert_eq!(doing("mcp__x"), "Using mcp__x");
        assert!(doing(&format!("$ {}", "ação ".repeat(40))).chars().count() <= 60);
        assert_eq!(summary(5, 48.2), "Worked for 48s · 5 steps");
        assert_eq!(summary(1, 0.), "1 step");
        assert_eq!(time(125), "2m 5s");
    }
}
