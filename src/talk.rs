//! As falas da ligação enquanto ela acontece, lidas da tela: as do Claude em `Held`, as do Antigravity em
//! `Live`.
//!
//! O Antigravity só as grava quando
//! passa um pedido ao agente ou quando a ligação termina: o que chega depois por lá é conferido com o que
//! já foi mostrado (`settle`), para nada se repetir.
use crate::backend::Ev;

/// Letras do fim de um texto que bastam para reconhecê-lo.
const TAIL: usize = 16;

/// Uma fala: se é da pessoa, e o texto.
type Line = (bool, String);

#[derive(Default)]
pub struct Live {
    all: Vec<Line>,
    /// quantas palavras de cada fala já vieram pela gravação
    settled: Vec<usize>,
    /// a leitura anterior: só vale o que aparece igual em duas seguidas
    before: Vec<Line>,
    /// como termina cada texto que o agente escreveu, só letras e números
    wrote: Vec<String>,
}

fn words(t: &str) -> Vec<&str> {
    t.split_whitespace().collect()
}

fn letters(t: &str) -> String {
    t.chars().filter(|c| c.is_alphanumeric()).collect()
}

fn grew(old: &Line, new: &Line) -> bool {
    old.0 == new.0 && new.1.starts_with(&old.1)
}

/// Continua `p` com a linha de baixo. O terminal parte um endereço comprido no meio, e ali não há espaço.
/// `row` é a linha em que `p` acabou, e `wide`, a largura da tela.
fn join(p: &mut String, row: &str, next: &str, wide: usize) {
    let end = p.rsplit(char::is_whitespace).next().unwrap_or("");
    let link = end.rsplit_once("](").is_some_and(|(_, url)| !url.contains(')'));
    let whole = end.chars().count() + next.split_whitespace().next().unwrap_or("").chars().count();
    let cut = end.contains("://") && row.trim_end().chars().count() + 1 >= wide && whole > wide;
    if !link && !cut {
        p.push(' ');
    }
    p.push_str(next);
}

/// Falas gravadas antes da 0.65.2 podem ter um espaço no meio do endereço de um link, e aí ele não é lido
/// como link.
pub fn mend_links(t: &str) -> String {
    let mut out = String::new();
    let mut rest = t;
    while let Some(at) = rest.find("](http") {
        let (before, link) = rest.split_at(at);
        let end = link.find(')').unwrap_or(link.len());
        out.push_str(before);
        // com aspas é um título, que tem espaços de verdade
        if link[..end].contains('"') {
            out.push_str(&link[..end]);
        } else {
            out.extend(link[..end].split_whitespace());
        }
        rest = &link[end..];
    }
    out + rest
}

fn width(lines: &[&str]) -> usize {
    lines.iter().map(|l| l.trim_end().chars().count()).max().unwrap_or(0)
}

impl Live {
    /// Outra ligação: as falas da anterior não contam mais.
    pub fn restart(&mut self) {
        (self.all, self.settled, self.before) = Default::default();
    }

    /// Um texto do agente, que não é fala.
    pub fn wrote(&mut self, t: &str) {
        let t = letters(t);
        let from = t.char_indices().rev().nth(TAIL - 1).map_or(0, |(i, _)| i);
        if !t.is_empty() {
            self.wrote.push(t[from..].into());
        }
    }

    /// É aqui que acaba um texto do agente? Só o fim serve de marca: no meio, a tela desenha tabelas,
    /// imagens e links de um jeito que não bate com o texto.
    fn ends_text(&self, p: &str) -> bool {
        let p = letters(p);
        self.wrote.iter().any(|w| if w.chars().count() < TAIL { p == *w } else { p.ends_with(w.as_str()) })
    }

    /// As falas novas e as que cresceram. `lines` vai até a caixa de texto; `typed` são as mensagens
    /// escritas; `quiet` diz que o agente terminou, e o que ele escreveu já é conhecido.
    pub fn read(&mut self, lines: &[&str], typed: &[String], quiet: bool) -> Vec<Ev> {
        let now = self.parse(lines, typed, quiet);
        if now != self.before {
            self.before = now;
            return vec![];
        }
        // cada fala da tela é procurada, em ordem, entre as que já foram mostradas. Nem tudo precisa bater:
        // o começo pode ter rolado para fora, e a gravação traz falas que a tela não tem
        let mut next = 0;
        let mut found = vec![];
        for line in &now {
            let at = (next..self.all.len()).find(|i| grew(&self.all[*i], line) || grew(line, &self.all[*i]));
            next = at.map_or(next, |i| i + 1);
            found.push(at);
        }
        // sem par no meio das conhecidas é só diferença de escrita; nova é a que vem depois de todas
        let known = found.iter().rposition(Option::is_some);
        let mut out = vec![];
        for (i, (line, at)) in now.into_iter().zip(found).enumerate() {
            let at = match at {
                None if known.is_some_and(|k| i < k) => continue,
                // a última pode ter sido corrigida enquanto era transcrita
                None if next + 1 == self.all.len() && self.all[next].0 == line.0 && self.settled[next] == 0 => Some(next),
                at => at,
            };
            next = next.max(at.map_or(0, |i| i + 1));
            match at {
                // igual, ou a gravação já trouxe mais do que a tela mostra
                Some(i) if grew(&line, &self.all[i]) => {}
                Some(i) => {
                    self.all[i] = line.clone();
                    if self.last_of(line.0) == Some(i) {
                        out.push(Ev::TalkNow(line.0, line.1));
                    }
                }
                None => {
                    self.all.push(line.clone());
                    self.settled.push(0);
                    next = self.all.len();
                    out.push(Ev::Talk(line.0, line.1));
                }
            }
        }
        out
    }

    /// Uma fala que veio da gravação: some se já foi mostrada, ou completa a que ficou pela metade.
    pub fn settle(&mut self, e: Ev) -> Option<Ev> {
        let (user, t) = match &e {
            Ev::Talk(user, t) => (*user, t.clone()),
            Ev::TalkMore(t) => (false, t.clone()),
            _ => return Some(e),
        };
        let new = words(&t);
        let left = |me: &Self, i: usize| -> Vec<String> {
            words(&me.all[i].1).iter().skip(me.settled[i]).map(|w| w.to_string()).collect()
        };
        let fits = |a: &[String], b: &[&str]| a.iter().zip(b).all(|(a, b)| a == b);
        let mine: Vec<usize> = (0..self.all.len()).filter(|i| self.all[*i].0 == user && !left(self, *i).is_empty()).collect();
        if let Some(first) = mine.iter().position(|i| fits(&left(self, *i), &new)) {
            // uma linha da gravação pode juntar o fim de uma fala com a seguinte
            let mut rest = &new[..];
            let mut at = mine[first];
            for &i in &mine[first..] {
                let have = left(self, i);
                if rest.is_empty() || !fits(&have, rest) {
                    break;
                }
                let n = have.len().min(rest.len());
                self.settled[i] += n;
                rest = &rest[n..];
                at = i;
            }
            if rest.is_empty() || self.last_of(user) != Some(at) {
                return None;
            }
            let full = format!("{} {}", self.all[at].1.trim(), rest.join(" "));
            self.settled[at] = words(&full).len();
            self.all[at].1 = full.clone();
            return Some(Ev::TalkNow(user, full));
        }
        // chegou antes de aparecer na tela
        match (&e, self.last_of(false)) {
            (Ev::TalkMore(_), Some(i)) => {
                self.all[i].1 = format!("{} {}", self.all[i].1, new.join(" "));
                self.settled[i] = words(&self.all[i].1).len();
            }
            _ => {
                self.all.push((user, new.join(" ")));
                self.settled.push(new.len());
            }
        }
        Some(e)
    }

    fn last_of(&self, user: bool) -> Option<usize> {
        self.all.iter().rposition(|l| l.0 == user)
    }

    /// Na tela, cada pedido é um bloco: "> o que a pessoa disse", uma linha em branco e a resposta
    /// falada. Se ele passa a tarefa ao agente, vêm os passos, o que o agente escreveu e, no fim, o
    /// resumo que ele fala.
    fn parse(&self, lines: &[&str], typed: &[String], quiet: bool) -> Vec<Line> {
        let from = lines.iter().rposition(|l| l.contains("Started voice chat")).unwrap_or(0);
        // o primeiro é o pedido que já rolou para fora: dele só se aproveita o resumo no fim
        let mut blocks: Vec<Vec<(bool, String)>> = vec![vec![(false, String::new())]];
        let (mut open, mut worked) = (false, true);
        let wide = width(lines);
        for (n, l) in lines.iter().enumerate().skip(from) {
            let rule = l.chars().count() >= 40 && l.trim().chars().all(|c| c == '─');
            if let Some(t) = l.strip_prefix("> ") {
                blocks.push(vec![(false, t.trim().into())]);
                (open, worked) = (true, false);
            } else if rule || l.trim().is_empty() || l.trim_start().starts_with('⎿') {
                open = false;
                if rule {
                    // o que vier sem ">" depois da régua não é deste bloco
                    worked = false;
                }
            } else if let (Some(t), Some(b)) = (l.strip_prefix("  "), blocks.last_mut()) {
                match b.last_mut().filter(|_| open) {
                    Some((_, p)) => join(p, lines[n - 1], t.trim(), wide),
                    None => b.push((worked, t.trim().into())),
                }
                open = true;
            } else {
                // um passo do agente
                (open, worked) = (false, true);
            }
        }
        let mut out = vec![];
        for b in blocks {
            let said = &b[0].1;
            if said.starts_with('/') || typed.iter().any(|t| crate::term::same(t, said)) {
                continue;
            }
            if !said.is_empty() {
                out.push((true, said.clone()));
            }
            out.extend(b[1..].iter().filter(|p| !p.0).map(|p| (false, p.1.clone())));
            let after: Vec<&String> = b[1..].iter().filter(|p| p.0).map(|p| &p.1).collect();
            // só é fala o que vem depois do fim do texto do agente; sem achar o fim, a gravação traz depois
            let written = after.iter().rposition(|p| self.ends_text(p));
            for (i, p) in after.iter().enumerate() {
                let line = (false, p.to_string());
                if written.is_some_and(|w| i > w) && (quiet || self.all.iter().any(|a| grew(a, &line))) {
                    out.push(line);
                }
            }
        }
        out
    }
}

/// As falas da ligação do Claude, lidas da tela. Enquanto ele trabalha, elas só aparecem lá: a gravação
/// vem quando ele termina, e nunca vem se ele fechar antes.
#[derive(Default)]
pub struct Held {
    /// toda fala já mostrada ou gravada
    known: Vec<Said>,
    /// a leitura anterior, e a última que ficou igual em duas seguidas
    before: Vec<Line>,
    steady: Vec<Line>,
}

struct Said {
    user: bool,
    /// como está no chat
    text: String,
    letters: String,
    /// a gravação já a trouxe
    saved: bool,
}

impl Said {
    /// A versão inteira de uma fala que a tela só mostrou até o fim da primeira linha.
    fn grow(&mut self, letters: String, text: &str) -> Option<Ev> {
        if letters.len() <= self.letters.len() || !letters.starts_with(&self.letters) {
            return None;
        }
        self.letters = letters;
        let old = std::mem::replace(&mut self.text, text.into());
        Some(Ev::TalkWhole(self.user, old, text.into()))
    }
}

/// O texto sem os endereços dos links, como a tela mostra.
fn no_links(t: &str) -> String {
    let mut out = String::new();
    let mut rest = t;
    while let Some((a, b)) = rest.split_once("](") {
        out.push_str(a);
        rest = b.split_once(')').map_or("", |(_, after)| after);
    }
    out + rest
}

/// A mesma fala, mesmo que a tela desenhe um trecho dela de outro jeito?
fn alike(a: &str, b: &str) -> bool {
    let start = a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count();
    let end = a.chars().rev().zip(b.chars().rev()).take_while(|(a, b)| a == b).count();
    a == b || start >= 24 && (end >= 12 || a.starts_with(b) || b.starts_with(a))
}

impl Held {
    /// Uma fala que veio da gravação: some se a tela já a mostrou, ou completa a que ficou cortada.
    pub fn settle(&mut self, e: Ev) -> Option<Ev> {
        let Ev::Talk(user, text) = &e else { return Some(e) };
        let t = letters(&no_links(text));
        let open = |k: &Said| k.user == *user && !k.saved;
        let at = self.known.iter().position(|k| open(k) && k.letters == t);
        match at.or_else(|| self.known.iter().position(|k| open(k) && alike(&k.letters, &t))) {
            Some(i) => {
                self.known[i].saved = true;
                self.known[i].grow(t, text)
            }
            None => {
                self.known.push(Said { user: *user, text: text.clone(), letters: t, saved: true });
                Some(e)
            }
        }
    }

    /// As falas que apareceram na tela e ainda não são conhecidas.
    pub fn read(&mut self, lines: &[&str], working: bool) -> Vec<Ev> {
        let now = Self::parse(lines);
        if now != self.before {
            self.before = now;
            return vec![];
        }
        if now == self.steady {
            return vec![];
        }
        let old = std::mem::replace(&mut self.steady, now.clone());
        // o que entrou embaixo do que já estava na tela
        let kept = (1..=old.len().min(now.len())).rev().find(|n| old[old.len() - n..] == now[..*n]);
        let count = |all: &[Line], l: &Line| all.iter().filter(|x| *x == l).count();
        let mut used = vec![false; self.known.len()];
        let mut out = vec![];
        for (i, line) in now.iter().enumerate() {
            let text = letters(&no_links(&line.1));
            let find = |exact: bool| {
                (0..used.len()).find(|k| {
                    let k = (&self.known[*k], used[*k]);
                    !k.1 && k.0.user == line.0 && if exact { k.0.letters == text } else { alike(&k.0.letters, &text) }
                })
            };
            let at = find(true).or_else(|| find(false));
            // a mesma frase dita outra vez, com a primeira já fora da tela
            let again = working && kept.is_some_and(|n| i >= n) && count(&now, line) > count(&old, line);
            if let Some(k) = at.filter(|k| !again || !self.known[*k].saved) {
                used[k] = true;
                out.extend(self.known[k].grow(text, &line.1));
                continue;
            }
            self.known.push(Said { user: line.0, text: line.1.clone(), letters: text, saved: false });
            used.push(true);
            out.push(Ev::Talk(line.0, line.1.clone()));
        }
        out
    }

    /// Cada fala começa na beira da tela com "User (voice): " ou "Claude (voice): " e vai até a linha em branco.
    /// As linhas dela ficam sempre na beira: um aviso recuado ("/clear to start fresh") às vezes ocupa a
    /// linha em branco, e a régua é o campo de digitar. Nenhum dos dois é fala.
    fn parse(lines: &[&str]) -> Vec<Line> {
        let mut out: Vec<Line> = vec![];
        let mut open = false;
        let wide = width(lines);
        for (n, l) in lines.iter().enumerate() {
            let start = l.strip_prefix("User (voice):").map(|t| (true, t));
            if let Some((user, t)) = start.or_else(|| l.strip_prefix("Claude (voice):").map(|t| (false, t))) {
                out.push((user, t.trim().into()));
                open = true;
            } else if open && n > 0 && lines[n - 1].chars().count() >= wide && l.starts_with(' ') && !l[1..].starts_with(char::is_whitespace) && l.len() > 1 {
                // a linha de cima encheu a tela até a beira, e o espaço entre as palavras caiu nesta
                if let Some((_, t)) = out.last_mut() {
                    join(t, lines[n - 1], l.trim(), wide);
                }
            } else if l.trim().is_empty() || l.starts_with(char::is_whitespace) || l.starts_with("────") {
                open = false;
            } else if let Some((_, t)) = out.last_mut().filter(|_| open) {
                join(t, lines[n - 1], l.trim(), wide);
            }
        }
        out.retain(|l| !l.1.is_empty());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(h: &mut Held, screen: &str, working: bool) -> Vec<String> {
        let lines: Vec<&str> = screen.lines().collect();
        h.read(&lines, working);
        // a tela parada não repete nada
        let out = if h.before == h.steady { vec![] } else { h.read(&lines, working) };
        assert!(h.read(&lines, working).is_empty());
        out.iter().map(|e| format!("{e:?}")).collect()
    }

    #[test]
    fn claude_lines_show_before_they_are_recorded() {
        let mut h = Held::default();
        // conversa retomada: o que já estava gravado não volta
        h.settle(Ev::Talk(true, "Oi.".into()));
        let a = "User (voice): Oi.\n\n● Waiting\n  User (voice): escrito\n\nUser (voice): O que é um\nabacaxi?\n\nClaude (voice): Uma fruta.\n\n✻ Working…";
        assert_eq!(held(&mut h, a, true), [r#"Talk(true, "O que é um abacaxi?")"#, r#"Talk(false, "Uma fruta.")"#]);
        // a gravação chega depois, até fora de ordem, e a tela redesenha as falas
        assert!(h.settle(Ev::Talk(false, "Uma fruta.".into())).is_none());
        assert!(h.settle(Ev::Talk(true, "O que é um abacaxi?".into())).is_none());
        assert!(held(&mut h, "Claude (voice): Uma fruta.\n\nUser (voice): O que é um\nabacaxi?", true).is_empty());
        // o que a tela não mostrou vem da gravação, uma vez só
        assert!(h.settle(Ev::Talk(true, "Valeu!".into())).is_some());
        assert!(held(&mut h, "User (voice): O que é um\nabacaxi?\n\nUser (voice): Valeu!", false).is_empty());
    }

    #[test]
    fn a_line_cut_by_the_screen_is_completed() {
        let cut = "Claude (voice): Deixa eu olhar a pasta. Ainda falta uma parte: os testes";
        let whole = "Deixa eu olhar a pasta. Ainda falta uma parte: os testes ainda rodam, e aviso no fim.";
        let grown = format!("TalkWhole(false, {:?}, {whole:?})", &cut[16..]);
        // a tela mostra o resto depois, já com outra fala embaixo; a gravação não repete nada
        let mut h = Held::default();
        assert_eq!(held(&mut h, &format!("{cut}\n\nUser (voice): Tá."), true).len(), 2);
        let after = format!("{cut}\nainda rodam, e aviso no fim.\n\nUser (voice): Tá.");
        assert_eq!(held(&mut h, &after, true), std::slice::from_ref(&grown));
        assert!(h.settle(Ev::Talk(false, whole.into())).is_none());
        // a tela nunca mostra o resto: quem completa é a gravação, e a tela cortada não encolhe a fala
        let mut h = Held::default();
        assert_eq!(held(&mut h, cut, true).len(), 1);
        assert_eq!(format!("{:?}", h.settle(Ev::Talk(false, whole.into())).unwrap()), grown);
        assert!(held(&mut h, &format!("{cut}\n\nUser (voice): Tá."), true).iter().all(|e| e.contains("Tá.")));
    }

    #[test]
    fn a_row_that_fills_the_screen_does_not_end_the_line() {
        let full = "contador. Um CLT equivalente costuma ficar em torno de 30 a 40% a menos do que o";
        assert_eq!(full.chars().count(), 80);
        let screen = format!("Claude (voice): Depende do que você compara, e você ainda paga imposto e\n{full}\n PJ pra render igual.\n\n✻ Working…");
        let said = format!("Depende do que você compara, e você ainda paga imposto e {full} PJ pra render igual.");
        assert_eq!(held(&mut Held::default(), &screen, true), [format!("Talk(false, {said:?})")]);
        // um aviso recuado embaixo de uma linha cheia continua fora
        let screen = format!("Claude (voice): Depende\n{full}\n   ~106k uncached");
        assert_eq!(held(&mut Held::default(), &screen, true), [format!("Talk(false, {:?})", format!("Depende {full}"))]);
    }

    #[test]
    fn the_footer_is_not_part_of_what_was_said() {
        let foot = "❯ abre o arquivo\n────────────────────────────────────────────────────────────\n  ⠠ Opus 5.6  │  ctx 26%\n  ✔ Call · listening · ctrl+x h to hang up";
        let rule = "────────────────────────────────────────────────────────────";
        for hint in ["                    ~106k uncached · /clear to start fresh\n", ""] {
            let screen = format!("User (voice): Tudo\nbem?\n{hint}{rule}\n{foot}");
            assert_eq!(held(&mut Held::default(), &screen, false), [r#"Talk(true, "Tudo bem?")"#]);
        }
    }

    #[test]
    fn the_same_words_can_be_said_again() {
        let mut h = Held::default();
        h.settle(Ev::Talk(true, "Sim.".into()));
        assert_eq!(held(&mut h, "Claude (voice): Posso?", true).len(), 1);
        assert_eq!(held(&mut h, "Claude (voice): Posso?\n\nUser (voice): Sim.", true), [r#"Talk(true, "Sim.")"#]);
        assert!(h.settle(Ev::Talk(false, "Posso?".into())).is_none());
        assert!(h.settle(Ev::Talk(true, "Sim.".into())).is_none());
        assert!(h.settle(Ev::Talk(true, "Sim.".into())).is_some());
    }

    #[test]
    fn a_link_in_the_recording_is_the_same_line() {
        let mut h = Held::default();
        let shown = "Claude (voice): Ficou pronto, com duas páginas. Deixei ao lado o Guia Completo (https://x.y/z) e o resto do caminho.";
        assert_eq!(held(&mut h, shown, true).len(), 1);
        let t = "Ficou pronto, com duas páginas. Deixei ao lado [o Guia Completo](https://x.y/z) e o resto do caminho.";
        assert!(h.settle(Ev::Talk(false, t.into())).is_none());
        assert_eq!(no_links("a [b](c) d"), "a [b d");
    }

    #[test]
    fn old_lines_with_a_broken_address_are_links_again() {
        assert_eq!(mend_links("Abre [a página](https://x.y/e mpre/z). Lá [b c](https://k.w) e (isto aqui)."), "Abre [a página](https://x.y/empre/z). Lá [b c](https://k.w) e (isto aqui).");
        assert_eq!(mend_links(r#"[a](https://x.y "um título")"#), r#"[a](https://x.y "um título")"#);
        assert_eq!(mend_links("sem link, [só](isto aqui)"), "sem link, [só](isto aqui)");
    }

    #[test]
    fn a_long_address_has_no_space_where_the_screen_breaks_it() {
        let rule = "─".repeat(40);
        let say = |t: &str| held(&mut Held::default(), &format!("Claude (voice): {t}\n\n{rule}"), false).concat();
        assert!(say("Abre [a página\nde baixa](https://www.exemplo.com/pt-br/m\nateriais/lista). Lá\nvocê clica.").contains("(https://www.exemplo.com/pt-br/materiais/lista). Lá você"));
        assert!(say("Abre\nhttps://www.exemplo.com/moveis-e-materiais/\npt-br/lista agora").contains("materiais/pt-br/lista agora"));
        // um endereço que coube na linha continua separado da palavra seguinte
        assert!(say("Abre https://x.y/z\nagora").contains("z agora"));
        // a fala com link que a tela mostrou não volta pela gravação
        let mut h = Held::default();
        assert_eq!(held(&mut h, "Claude (voice): Toma: [aqui](https://x.y/z).", true).len(), 1);
        assert!(h.settle(Ev::Talk(false, "Toma: [aqui](https://x.y/z).".into())).is_none());
    }

    const RULE: &str = "────────────────────────────────────────────────────────────";

    fn show(live: &mut Live, screen: &str, quiet: bool) -> Vec<String> {
        let screen = screen.replace("---", RULE);
        let lines: Vec<&str> = screen.lines().map(str::trim_end).collect();
        let typed = ["escrevi isto".to_string()];
        assert!(live.read(&lines, &typed, quiet).is_empty() || lines.is_empty());
        live.read(&lines, &typed, quiet).iter().map(|e| format!("{e:?}")).collect()
    }

    const START: &str = "> /voice\n  ⎿  🎤 Started voice chat · 3:20AM\n     Talk to the agent; typed prompts still work.\n\n---\n";

    #[test]
    fn lines_show_while_they_are_said() {
        let mut l = Live::default();
        let a = format!("{START}> Olá, eu queria saber uma\n  coisa\n\n  Olá! Tudo");
        assert_eq!(show(&mut l, &a, true), [r#"Talk(true, "Olá, eu queria saber uma coisa")"#, r#"Talk(false, "Olá! Tudo")"#]);
        assert_eq!(show(&mut l, &format!("{a} ótimo\n  por aqui."), true), [r#"TalkNow(false, "Olá! Tudo ótimo por aqui.")"#]);
        // o começo saiu da tela, e entrou outra pergunta
        assert_eq!(show(&mut l, "  coisa\n\n  Olá! Tudo\n---\n> Alô?\n", true), [r#"Talk(true, "Alô?")"#]);
        // a transcrição mudou no meio
        assert_eq!(show(&mut l, &format!("{a} ótimo\n  por aqui.\n---\n> Alô, tudo?\n"), true), [r#"TalkNow(true, "Alô, tudo?")"#]);
        // a gravação traz o mesmo depois
        assert!(l.settle(Ev::Talk(true, "Olá, eu queria saber uma coisa".into())).is_none());
        assert!(l.settle(Ev::Talk(false, "Olá! Tudo".into())).is_none());
        assert!(l.settle(Ev::TalkMore("ótimo por aqui.".into())).is_none());
        assert!(l.settle(Ev::Talk(true, "Alô, tudo?".into())).is_none());
        assert!(matches!(l.settle(Ev::Talk(false, "Tudo.".into())), Some(Ev::Talk(false, _))));
        // e o que ela trouxe antes não se repete quando aparece na tela
        assert!(show(&mut l, "---\n> Alô, tudo?\n\n  Tudo.\n", true).is_empty());
    }

    #[test]
    fn only_the_spoken_summary_of_a_task_is_talk() {
        let mut l = Live::default();
        let a = format!("{START}> Apague o arquivo.\n\n  Vou apagar.\n\n● Ran (rm x) (ctrl+o to expand)\n");
        assert_eq!(show(&mut l, &a, false).len(), 2);
        let b = format!("{a}\n▸ Thought for 2s\n\n  E pronto: apaguei.\n\n  O arquivo foi apagado.\n");
        assert!(show(&mut l, &b, false).is_empty());
        l.wrote("E **pronto**: apaguei.");
        assert_eq!(show(&mut l, &b, true), [r#"Talk(false, "O arquivo foi apagado.")"#]);
        // a pergunta rolou para fora da tela, e o resumo continua crescendo
        let long = "  E pronto: apaguei.\n\n  O arquivo foi apagado. Mais";
        assert_eq!(show(&mut l, long, true), [r#"TalkNow(false, "O arquivo foi apagado. Mais")"#]);
        l.all.last_mut().unwrap().1 = "O arquivo foi apagado.".into();
        // de volta ao trabalho, o que já foi dito continua valendo; o que foi escrito não é fala
        let c = format!("{b}\n---\n> escrevi isto\n\n● Ran (ls)\n\n  Resposta.\n---\n> Valeu!\n");
        assert_eq!(show(&mut l, &c, false), [r#"Talk(true, "Valeu!")"#]);
    }

    #[test]
    fn tables_and_images_are_not_talk() {
        let mut l = Live::default();
        l.wrote("O rio **subiu**.\n\n![Medição](/tmp/rio.png)\n\n| Marco | Data |\n| :--- | :--- |\n| Início da janela | 24/11 |\n\nA média ficou em **2,31 m** (sem medida em [25/12](x.png)).");
        let a = format!("{START}> Faz um gráfico.\n\n  Já faço.\n\n▸ Thought for 2s\n\n  O rio subiu.\n\n  🖼 Image: Medição →\n  /tmp/rio.png\n\n   Marco     │ Data\n  ───────────┼──────\n   Início da │ 24/11\n   janela    │\n");
        // o fim do texto ainda não apareceu
        assert_eq!(show(&mut l, &a, true).len(), 2);
        assert!(show(&mut l, &format!("{a}\n  A média ficou em 2,31 m (sem medida em x.png)."), true).is_empty());
        l.wrote("A média ficou em 2,31 m (sem medida em 25/12).");
        let b = format!("{a}\n  A média ficou em 2,31 m (sem\n  medida em 25/12).\n\n  O rio subiu dois centímetros.\n");
        assert_eq!(show(&mut l, &b, true), [r#"Talk(false, "O rio subiu dois centímetros.")"#]);
    }

    #[test]
    fn a_line_only_in_the_recording_does_not_break_the_rest() {
        let mut l = Live::default();
        let a = format!("{START}> Oi.\n\n  Olá.\n\n---\n> Como funciona?\n\n  Vou ver.\n");
        assert_eq!(show(&mut l, &a, true).len(), 4);
        assert!(l.settle(Ev::Talk(true, "Como funciona? user: How does it work?".into())).is_some());
        assert!(l.settle(Ev::Talk(false, "Outra coisa.".into())).is_some());
        // o resumo cresce na mesma fala, em vez de virar uma por pedaço
        l.wrote("Funciona como um painel ao lado da conversa.");
        let b = format!("{a}\n▸ Thought for 2s\n\n  Funciona como um painel ao lado da conversa.\n\n  É um");
        assert_eq!(show(&mut l, &b, true), [r#"Talk(false, "É um")"#]);
        assert_eq!(show(&mut l, &format!("{b} painel"), true), [r#"TalkNow(false, "É um painel")"#]);
        assert_eq!(show(&mut l, &format!("{b} painel\n  interativo."), true), [r#"TalkNow(false, "É um painel interativo.")"#]);
        assert_eq!(show(&mut l, &format!("{b} painel\n  interativo.\n\n---\n> Valeu!"), true), [r#"Talk(true, "Valeu!")"#]);
    }

    #[test]
    fn a_recorded_line_can_join_two() {
        let mut l = Live::default();
        l.wrote("Funciona como um painel ao lado da conversa.");
        let a = format!("{START}> Como?\n\n  Vou ver como eles mostram.\n\n▸ Thought for 2s\n\n  Funciona como um painel ao lado da conversa.\n\n  É um painel");
        assert_eq!(show(&mut l, &a, true).len(), 3);
        assert!(l.settle(Ev::Talk(false, "Vou ver como".into())).is_none());
        let got = l.settle(Ev::TalkMore("eles mostram. É um painel interativo.".into()));
        assert!(matches!(got, Some(Ev::TalkNow(false, t)) if t == "É um painel interativo."));
        // nada disso volta quando a tela é lida de novo
        assert!(show(&mut l, &a, true).is_empty());
    }

    #[test]
    fn the_recording_completes_a_cut_line() {
        let mut l = Live::default();
        show(&mut l, &format!("{START}> Oi.\n\n  Vou verificar\n"), true);
        let got = l.settle(Ev::Talk(false, "Vou verificar agora.".into()));
        assert!(matches!(got, Some(Ev::TalkNow(false, t)) if t == "Vou verificar agora."));
        l.restart();
        assert_eq!(show(&mut l, &format!("{START}> Oi.\n"), true), [r#"Talk(true, "Oi.")"#]);
    }
}
