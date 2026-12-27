//! Quem aparece no cartão de um projeto e na linha de um workspace: os bichinhos das salas deles.
use super::*;
use std::cell::RefCell;

/// Quantos cabem no cartão; os outros viram um número.
pub const SHOWN: usize = 4;

/// Um bichinho no cartão.
pub struct Guest {
    pub pet: Pet,
    pub awake: bool,
}

type Ready = HashMap<(LookKey, bool), Option<Arc<RenderImage>>>;
/// Os desenhos prontos, acordado e dormindo.
#[derive(Default)]
pub struct Porch(RefCell<Ready>);

impl MelvenApp {
    /// Os bichinhos dos projetos em `here`, os acordados antes, e quantos ficaram de fora. Está acordado quem
    /// trabalha ou espera uma resposta. Uma conversa sem sala traz o bichinho do agente dela, se
    /// estiver acordada ou se não houver sala nenhuma.
    pub fn guests(&self, here: impl Fn(&str) -> bool) -> (Vec<Guest>, usize) {
        let awake = |id: &str| self.running.contains_key(id);
        let chats: Vec<(&str, &str, bool)> = self
            .store
            .chats
            .iter()
            .filter(|c| !c.items.is_empty() && here(&c.cwd))
            .map(|c| (c.id.as_str(), c.agent.as_str(), awake(&c.id)))
            .collect();
        let pets = self.room.all().filter(|(den, _)| here(&den.project)).flat_map(|(_, pets)| pets.iter().cloned());
        gather(pets.map(|p| (awake(&p.chat), p)).collect(), &chats)
    }

    /// O desenho de um deles, com `side` de lado; `None` enquanto fica pronto.
    pub fn standing(&self, guest: &Guest, awake: bool, side: f32, window: &Window, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        let key = (guest.pet.look((side * window.scale_factor()).round() as u32, ds(cx).dark), awake);
        let mut ready = self.room.porch.0.borrow_mut();
        if let Some(done) = ready.get(&key) {
            return done.clone();
        }
        // trocou de tema, de tela ou de aparência muitas vezes: solta os que sobraram
        if ready.len() > 120 {
            for image in ready.drain().filter_map(|(_, v)| v) {
                cx.drop_image(image, None);
            }
        }
        ready.insert(key.clone(), None);
        cx.spawn(async move |this, cx| {
            let k = key.clone();
            let image = cx.background_executor().spawn(async move { pets::standing(&k.0, k.1) }).await;
            let _ = this.update(cx, |me, cx| {
                me.room.porch.0.borrow_mut().insert(key, Some(image));
                cx.notify();
            });
        })
        .detach();
        None
    }
}

/// `chats`: a conversa, o agente e se está acordada.
fn gather(rooms: Vec<(bool, Pet)>, chats: &[(&str, &str, bool)]) -> (Vec<Guest>, usize) {
    let alone = rooms.is_empty();
    let mut pets: Vec<Pet> = vec![];
    let mut on: Vec<bool> = vec![];
    for (awake, pet) in rooms {
        pets.push(pet);
        on.push(awake);
    }
    let mut agents: Vec<&str> = vec![];
    // as acordadas antes: um agente parado só entra se ainda não apareceu
    for wanted in [true, false] {
        for (id, agent, awake) in chats.iter().filter(|c| c.2 == wanted) {
            if pets.iter().any(|p| p.chat == *id) || !awake && (!alone || agents.contains(agent)) {
                continue;
            }
            agents.push(agent);
            pets.push(newcomer(&pets, agent, id));
            on.push(*awake);
        }
    }
    let mut all: Vec<Guest> = pets.into_iter().zip(on).map(|(pet, awake)| Guest { pet, awake }).collect();
    all.sort_by_key(|g| !g.awake);
    let more = all.len().saturating_sub(SHOWN);
    all.truncate(SHOWN);
    (all, more)
}

#[cfg(test)]
mod tests {
    use super::{Guest, Pet, SHOWN, gather};

    #[test]
    fn the_awake_come_first_and_the_rest_is_a_number() {
        let pet = |chat: &str| Pet { chat: chat.into(), ..Pet::new("claude", "cat", "ff6a13", "none") };
        let seen = |(all, more): (Vec<Guest>, usize)| (all.iter().map(|g| (g.pet.chat.clone(), g.awake)).collect::<Vec<_>>(), more);
        let is = |id: &str, awake| (id.to_string(), awake);
        // sem sala: um por agente
        let chats = [("1", "claude", false), ("2", "claude", false), ("3", "codex", false)];
        assert_eq!(seen(gather(vec![], &chats)), (vec![is("1", false), is("3", false)], 0));
        // com sala: das conversas soltas, só a acordada
        let chats = [("1", "claude", false), ("2", "claude", true), ("3", "codex", false)];
        assert_eq!(seen(gather(vec![(false, pet("1"))], &chats)), (vec![is("2", true), is("1", false)], 0));
        let many = (0..6).map(|i| (i == 5, pet(&i.to_string()))).collect();
        let (all, more) = seen(gather(many, &[]));
        assert_eq!((all[0].clone(), all.len(), more), (is("5", true), SHOWN, 2));
        assert_eq!(seen(gather(vec![], &[])), (vec![], 0));
    }
}
