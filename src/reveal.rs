//! Faz a resposta nova aparecer palavra por palavra.
//!
//! O texto do agente chega em blocos inteiros. Aqui ele é liberado aos poucos; o fade de
//! cada palavra é do próprio `TextView` (`stream_fade`), que só anima o que é acrescentado.

use std::time::{Duration, Instant};

/// Tempo por palavra e o teto da liberação (o fade da última palavra soma mais 280 ms).
const PER_WORD: Duration = Duration::from_millis(14);
const LONGEST: Duration = Duration::from_millis(720);
/// De quanto em quanto tempo entra mais texto.
const STEP: Duration = Duration::from_millis(40);

#[derive(Clone, Copy)]
pub struct Reveal {
    /// até onde (em bytes) o texto já estava na tela
    from: usize,
    /// começa a contar no primeiro quadro desenhado
    start: Option<Instant>,
}

impl Reveal {
    pub fn new(from: usize) -> Self {
        Reveal { from, start: None }
    }

    /// O pedaço visível agora e se já acabou.
    pub fn visible<'a>(&mut self, text: &'a str, now: Instant) -> (&'a str, bool) {
        let from = self.from.min(text.len());
        let Some(rest) = text.get(from..) else {
            return (text, true);
        };
        let start = *self.start.get_or_insert(now);
        let words = rest.split_whitespace().count();
        let total = (PER_WORD * words as u32).min(LONGEST);
        let steps = now.saturating_duration_since(start).as_millis() / STEP.as_millis();
        let elapsed = STEP * steps as u32;
        if words == 0 || (elapsed >= total && steps > 0) {
            return (text, true);
        }
        let n = (words as f32 * elapsed.as_secs_f32() / total.as_secs_f32()).ceil() as usize;
        let end = from + word_end(rest, n);
        (&text[..settled(text, end).max(from)], false)
    }

    /// Chegou mais texto no mesmo bloco: segue de onde a tela está.
    pub fn extend(&mut self, before: &str, now: Instant) {
        let shown = if self.start.is_some() { self.visible(before, now).0.len() } else { self.from };
        *self = Reveal::new(shown);
    }
}

/// Fim da n-ésima palavra.
fn word_end(text: &str, n: usize) -> usize {
    let (mut seen, mut inside) = (0, false);
    for (i, c) in text.char_indices() {
        if c.is_whitespace() {
            if inside && seen == n {
                return i;
            }
            inside = false;
        } else if !inside {
            if seen == n {
                return i;
            }
            inside = true;
            seen += 1;
        }
    }
    text.len()
}

/// Recua o corte para não mostrar marcação pela metade (`**negrito`, `` `código ``,
/// `[link](`, a primeira linha de uma tabela).
fn settled(text: &str, end: usize) -> usize {
    let start = text[..end].rfind('\n').map_or(0, |i| i + 1);
    let line = &text[start..end];
    let mut cut = line.len();
    if line.trim_start().starts_with('|') {
        // tabela entra linha a linha, e só depois do separador
        let above = text[..start].trim_end_matches('\n');
        let head = above.rfind('\n').map_or(0, |i| i + 1);
        let table = start > 0 && !text[..start].ends_with("\n\n") && above[head..].trim_start().starts_with('|');
        let first = !table || above[..head].is_empty() || !above[..head].trim_end_matches('\n').lines().next_back().is_some_and(|l| l.trim_start().starts_with('|'));
        return if table && first { head } else { start };
    }
    for mark in ["**", "`"] {
        if !line.trim_start().starts_with("```") && line.matches(mark).count() % 2 == 1 {
            cut = cut.min(line.rfind(mark).unwrap_or(cut));
        }
    }
    if let Some(open) = line.rfind('[') {
        let tail = &line[open..];
        let half = match tail.find(']') {
            None => true,
            Some(i) => tail[i..].starts_with("](") && !tail[i..].contains(')'),
        };
        if half {
            cut = cut.min(open);
        }
    }
    // sem o espaço que sobra antes da marcação
    start + line[..cut].trim_end().len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(text: &str) -> Vec<String> {
        let (mut r, t0, mut seen) = (Reveal::new(0), Instant::now(), vec![]);
        for ms in (0..2000).step_by(16) {
            let (s, done) = r.visible(text, t0 + Duration::from_millis(ms));
            seen.push(s.to_string());
            if done {
                break;
            }
        }
        seen
    }

    #[test]
    fn starts_empty_only_grows_and_ends_whole() {
        let long = "Olá, **mundo bem grande** com `um código` e [um link](https://x.y/z) aqui.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n- item é\n".repeat(20);
        for text in [long.as_str(), "ok", "ação à toa", "```rust\nfn a() {}\n```", "\n\n"] {
            let seen = play(text);
            assert!(seen.len() == 1 || seen[0].is_empty(), "{text:?}");
            assert_eq!(seen.last().unwrap(), text);
            for w in seen.windows(2) {
                assert!(w[1].starts_with(&w[0]), "{:?} -> {:?}", w[0], w[1]);
            }
            // 720 ms + um passo
            assert!(seen.len() <= 50);
        }
    }

    #[test]
    fn never_shows_half_markup() {
        for s in play(&"uma **palavra em negrito** e `outro código aqui` fim ".repeat(8)) {
            assert_eq!(s.matches("**").count() % 2, 0, "{s}");
            assert_eq!(s.matches('`').count() % 2, 0, "{s}");
        }
        for s in play("Veja:\n\n| a | b |\n|---|---|\n| 1 | 2 |\n| 3 | 4 |\n\nfim da tabela de hoje") {
            assert!(!s.contains("| a") || s.contains("|---|---|\n") || s.ends_with("|---|---|"), "{s:?}");
        }
    }

    #[test]
    fn more_text_continues_from_the_screen() {
        let (t0, a) = (Instant::now(), "um dois três quatro cinco seis sete oito nove dez");
        let mut r = Reveal::new(0);
        r.visible(a, t0);
        let now = t0 + Duration::from_millis(80);
        let shown = r.visible(a, now).0.to_string();
        assert!(!shown.is_empty() && shown.len() < a.len());
        r.extend(a, now);
        assert_eq!(r.visible(&format!("{a} onze"), now).0, shown);
    }
}
