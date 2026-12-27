//! Quem está com a palavra. Com dois ou mais agentes em ligação, um fala de cada vez: enquanto um
//! fala (ou a pessoa fala com ele), a voz dos outros fica guardada (`term::Cmd::Hold`, `relay`), e
//! cada um é solto na sua vez.

/// Silêncio que encerra a vez de quem falava.
const REST: f32 = 0.7;
/// Quanto esperar por quem acabou de ser solto e talvez não tenha nada a dizer.
const TRY: f32 = 1.2;
/// Quanto esperar pela resposta a quem falou com ele.
const REPLY: f32 = 8.;

#[derive(Default)]
pub struct Floor {
    owner: Option<String>,
    /// a vez dele acaba aqui, se não falar mais
    until: f32,
    /// na ordem em que foram parados
    held: Vec<String>,
}

impl Floor {
    pub fn holds(&self, id: &str) -> bool {
        self.held.iter().any(|h| h == id)
    }

    /// `calls`: quem está em ligação, e se está falando ou com fala guardada. `user`: com quem a pessoa fala agora.
    /// Devolve quem parar (`true`) e quem soltar (`false`).
    pub fn step(&mut self, now: f32, calls: &[(String, bool)], user: Option<&str>) -> Vec<(String, bool)> {
        let speaks = |id: &str| calls.iter().any(|(c, s)| c == id && *s);
        let mut out = vec![];
        // desligou
        self.held.retain(|h| {
            let on = calls.iter().any(|(c, _)| c == h);
            if !on {
                out.push((h.clone(), false));
            }
            on
        });
        if calls.len() < 2 {
            out.extend(self.held.drain(..).map(|h| (h, false)));
            self.owner = None;
            return out;
        }
        if let Some(u) = user.filter(|u| calls.iter().any(|(c, _)| c == u)) {
            (self.owner, self.until) = (Some(u.into()), now + REPLY);
        } else if let Some(o) = self.owner.as_deref() {
            if speaks(o) {
                self.until = now + REST;
            } else if now >= self.until || !calls.iter().any(|(c, _)| c == o) {
                self.owner = None;
            }
        }
        if self.owner.is_none() {
            // antes quem já se sabe que quer falar
            let next = self.held.iter().position(|h| speaks(h)).or((!self.held.is_empty()).then_some(0));
            if let Some(i) = next {
                (self.owner, self.until) = (Some(self.held.remove(i)), now + TRY);
                out.push((self.owner.clone().unwrap(), false));
            } else if let Some((c, _)) = calls.iter().find(|(_, s)| *s) {
                (self.owner, self.until) = (Some(c.clone()), now + REST);
            }
        }
        let Some(owner) = self.owner.clone() else { return out };
        // tinha algo guardado, e a pessoa está falando com ele: espera ela terminar
        if let Some(i) = self.held.iter().position(|h| *h == owner).filter(|_| user.is_none()) {
            self.held.remove(i);
            out.push((owner.clone(), false));
        }
        // quem foi solto e não falou não é parado de novo à toa
        if user.is_some() || speaks(&owner) {
            for (c, _) in calls.iter().filter(|(c, _)| *c != owner) {
                if !self.holds(c) {
                    self.held.push(c.clone());
                    out.push((c.clone(), true));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::Floor;

    /// Agentes de mentira: cada um tem segundos de fala guardados, que só andam se não está parado.
    fn play(mut left: Vec<(f32, f32)>, user: impl Fn(f32) -> Option<&'static str>, end: f32) -> (Vec<String>, f32, Floor) {
        let names = ["a", "b", "c"];
        let (mut floor, mut said, mut both) = (Floor::default(), vec![], 0.);
        let mut stopped = [false; 3];
        let mut t = 0.;
        while t < end {
            let on: Vec<bool> = left.iter().enumerate().map(|(i, (from, len))| t >= *from && *len > 0. && !stopped[i]).collect();
            for (i, on) in on.iter().enumerate().filter(|(_, on)| **on) {
                left[i].1 -= 0.05;
                if said.last().map(String::as_str) != Some(names[i]) && *on {
                    said.push(names[i].to_string());
                }
            }
            if on.iter().filter(|o| **o).count() > 1 {
                both += 0.05;
            }
            let calls: Vec<_> = on.iter().enumerate().map(|(i, on)| (names[i].to_string(), *on)).collect();
            for (id, hold) in floor.step(t, &calls, user(t)) {
                stopped[names.iter().position(|n| *n == id).unwrap()] = hold;
            }
            t += 0.05;
        }
        assert!(left.iter().all(|l| l.1 <= 0.), "alguém não terminou: {left:?} {said:?}");
        (said, both, floor)
    }

    #[test]
    fn one_at_a_time_and_nobody_is_lost() {
        let (said, both, floor) = play(vec![(1., 4.), (2., 3.), (2.5, 2.)], |_| None, 25.);
        assert_eq!(said, ["a", "b", "c"]);
        assert!(both == 0., "{both}");
        assert!(floor.held.is_empty() && floor.owner.is_none());
    }

    #[test]
    fn starting_together_barely_overlaps() {
        let (_, both, floor) = play(vec![(1., 3.), (1., 3.)], |_| None, 15.);
        assert!(both < 0.11, "{both}");
        assert!(floor.held.is_empty());
    }

    #[test]
    fn nobody_talks_over_the_person_and_who_was_asked_answers_first() {
        let (said, both, _) = play(vec![(2., 3.), (5., 2.)], |t| (t > 1. && t < 4.).then_some("b"), 20.);
        assert_eq!(said, ["b", "a"]);
        assert!(both == 0.);
    }

    #[test]
    fn hanging_up_lets_everyone_go() {
        let mut f = Floor::default();
        let calls = |b| vec![("a".to_string(), true), ("b".to_string(), b)];
        assert_eq!(f.step(0., &calls(false), None), [("b".to_string(), true)]);
        assert!(f.holds("b"));
        assert_eq!(f.step(1., &[("b".to_string(), false)], None), [("b".to_string(), false)]);
        assert!(f.held.is_empty());
    }
}
