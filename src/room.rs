//! As salas: até cinco conversas de um workspace lado a lado, cada uma com o seu bichinho. Ficam no
//! lugar da conversa; o campo de mensagem e os pedidos do agente são os mesmos do chat.
mod leave;
pub mod members;
pub mod porch;

use members::cut;
use crate::ds::{self, Ds, Variant, agent_logo, agent_name, button, ds, icon};
use crate::history::{History, INDENT, RAMP};
use crate::pets::{self, Canvas, Cast, Light, LookKey, Kind, Pose, Wave, orbs, slimes};
use crate::store::{self, Chat, Item};
use crate::{AGENTS, Popup, MelvenApp};
use gpui_kit::component::StyledExt;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Quantos cabem na sala (e as teclas Ctrl+1 a Ctrl+5).
pub const MOST: usize = 5;
/// Parado há tanto tempo, dorme.
const NAP: f32 = 25.;
/// Quem está na vez cresce até aqui.
const BIG: f32 = 1.2;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Pet {
    /// vazio: o nome do agente
    #[serde(default)]
    name: String,
    agent: String,
    shape: String,
    color: String,
    item: String,
    /// o formato, quando a sala é de slimes; vazio até aparecer pela primeira vez
    #[serde(default)]
    slime: String,
    /// a conversa dele
    #[serde(default)]
    pub chat: String,
    /// até a 0.52, uma em cada workspace (pasta → chat)
    #[serde(default, skip_serializing)]
    chats: HashMap<String, String>,
}

impl Pet {
    fn new(agent: &str, shape: &str, color: &str, item: &str) -> Self {
        Pet {
            name: String::new(),
            agent: agent.into(),
            shape: shape.into(),
            color: color.into(),
            item: item.into(),
            slime: String::new(),
            chat: String::new(),
            chats: HashMap::new(),
        }
    }

    pub fn color(&self) -> u32 {
        u32::from_str_radix(&self.color, 16).unwrap_or(0x888888)
    }

    fn title(&self) -> &str {
        if self.name.trim().is_empty() { agent_name(&self.agent) } else { self.name.trim() }
    }

    /// O desenho dele, na aparência escolhida em Settings: bichinho, orbe ou slime.
    fn look(&self, size: u32, dark: bool) -> LookKey {
        let (shape, item) = match pets::kind() {
            Kind::Pets => (self.shape.clone(), self.item.clone()),
            Kind::Orbs => (format!("orb-{}", orbs::chosen()), if dark { "dark" } else { "light" }.into()),
            Kind::Slimes => (format!("slime-{}", self.slime), String::new()),
        };
        (shape, self.color.clone(), item, size)
    }

    /// Um valor desconhecido no arquivo vira o primeiro da lista.
    fn check(&mut self) {
        let known = |list: &[(&str, &str)], v: &mut String| {
            if !list.iter().any(|(k, _)| k == v) {
                *v = list[0].0.into();
            }
        };
        known(&pets::SHAPES, &mut self.shape);
        known(&pets::COLORS, &mut self.color);
        known(&pets::ITEMS, &mut self.item);
        if !self.slime.is_empty() {
            known(&slimes::SHAPES, &mut self.slime);
        }
        if !AGENTS.contains(&self.agent.as_str()) {
            self.agent = AGENTS[0].into();
        }
    }
}

/// Alguém segurando a tecla (ou o clique) para falar.
struct Hold {
    chat: String,
    pet: usize,
    /// pela tecla, e não pelo mouse
    key: bool,
    /// passou de um toque: o microfone foi pedido
    open: bool,
    turn: u64,
}

/// Menos que isto é só um toque, para escolher o bichinho.
const TAP: Duration = Duration::from_millis(220);

/// Quanto o microfone ainda fica aberto depois de soltar: o agente precisa de um pouco de
/// silêncio para entender que a frase acabou (o Codex, de mais).
fn tail(agent: &str) -> Duration {
    Duration::from_millis(if agent == "codex" { 1200 } else { 500 })
}

/// Quanto a cena continua abaixo dos pés, por trás dos cartões: a luz e os pontinhos somem ali.
const LOW: f32 = 66.;
/// Canto dos cartões.
const CARD: f32 = 12.;

/// O que fica em `room.json`.
#[derive(Serialize, Deserialize, Default)]
struct Saved {
    rooms: Vec<Den>,
}

/// Uma sala. Fica num projeto, e as conversas podem ser de outros do mesmo workspace.
#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Den {
    pub id: String,
    pub name: String,
    /// a pasta do projeto em que ela aparece
    pub project: String,
    #[serde(default)]
    pub pets: Vec<Pet>,
}

/// O arquivo até a 0.52: uma sala por pasta, ligada ou não.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Old {
    last: String,
    rooms: HashMap<String, OldDen>,
    /// até a 0.33.0 a sala era uma só, para todos
    pets: Vec<Pet>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct OldDen {
    pets: Vec<Pet>,
}

impl Old {
    /// Cada pasta com bichinhos fica com uma sala, só com os que tinham conversa.
    fn dens(mut self) -> Vec<Den> {
        if self.rooms.is_empty() {
            let used: Vec<String> = self.pets.iter().flat_map(|p| p.chats.keys().cloned()).chain([self.last.clone()]).collect();
            for path in used {
                self.rooms.insert(path, OldDen { pets: self.pets.clone() });
            }
        }
        let mut old: Vec<_> = self.rooms.into_iter().collect();
        old.sort_by(|a, b| a.0.cmp(&b.0));
        let mut dens = vec![];
        for (path, den) in old {
            let seat = |mut p: Pet| {
                p.chat = p.chats.remove(&path)?;
                p.chats.clear();
                Some(p)
            };
            let pets: Vec<Pet> = den.pets.into_iter().filter_map(seat).collect();
            if !pets.is_empty() {
                dens.push(Den { id: store::fresh_id("r"), name: "Room".into(), project: path, pets });
            }
        }
        dens
    }
}

/// Lê o arquivo de hoje ou o de antes; nos dois, uma conversa fica numa sala só.
fn read(text: &[u8]) -> Vec<Den> {
    let mut dens = match serde_json::from_slice::<Saved>(text) {
        Ok(s) => s.rooms,
        Err(_) => serde_json::from_slice::<Old>(text).unwrap_or_default().dens(),
    };
    let mut seen = std::collections::HashSet::new();
    for den in &mut dens {
        den.pets.retain(|p| !p.chat.is_empty() && seen.insert(p.chat.clone()));
        den.pets.truncate(MOST);
        den.pets.iter_mut().for_each(Pet::check);
    }
    dens
}

fn file() -> PathBuf {
    store::data_dir().join("room.json")
}

fn first_pets() -> Vec<Pet> {
    vec![
        Pet::new("claude", "cloud", "ff6a13", "beret"),
        Pet::new("gemini", "triangle", "ff3d9a", "bow"),
        Pet::new("codex", "square", "1a80ff", "glasses"),
        Pet::new("ollama", "ball", "f4f4f4", "cowboy"),
        Pet::new("opencode", "square", "35b88a", "none"),
    ]
}

/// O bichinho de uma conversa que entra na sala: o do agente dela, ou outro se já houver um igual.
fn newcomer(pets: &[Pet], agent: &str, chat: &str) -> Pet {
    let mut pet = first_pets().into_iter().find(|p| p.agent == agent).unwrap_or_else(|| Pet::new(agent, "cloud", "8f5bff", "none"));
    for _ in 0..20 {
        if !pets.iter().any(|p| p.color == pet.color) {
            break;
        }
        shuffle(&mut pet);
    }
    pet.chat = chat.into();
    pet
}

/// O que o bichinho está fazendo.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
enum Doing {
    #[default]
    Quiet,
    Listen,
    Talk,
    Work,
    /// chama você: o agente pergunta algo ou terminou enquanto você olhava outro
    Hand,
}

/// O movimento de um bichinho, de um quadro para o outro.
#[derive(Clone, Default)]
struct Body {
    doing: Doing,
    since: f32,
    /// quando a última resposta terminou, para notar a próxima
    seen: Option<f64>,
    /// terminou sem você ver
    called: bool,
    /// falando até este momento, depois que a resposta acabou
    talk_until: f32,
    z: (f32, f32),
    y: (f32, f32),
    lean: f32,
    gaze: (f32, f32),
    lag: ((f32, f32), (f32, f32)),
    blink: f32,
    open: f32,
    dim: f32,
    glow: f32,
    /// quanto de cada: chamando, trabalhando, falando, dormindo
    mix: [f32; 4],
    /// as luzes do orbe
    shine: orbs::Glow,
    /// o balanço do slime: esticar e inclinar (posição, velocidade), e a ondulação
    jelly: ((f32, f32), (f32, f32), f32),
    /// quando cada fala começou e terminou: as ondas ainda andam depois do fim
    talks: Vec<(f32, Option<f32>)>,
    moving: bool,
}

/// O que muda o jeito de um bichinho agora.
struct Now {
    t: f32,
    dt: f32,
    i: usize,
    n: usize,
    /// quem está falando ou ouvindo
    live: Option<usize>,
    /// para onde está o mouse, a partir dele (-1 a 1)
    mouse: Option<(f32, f32)>,
    /// o volume do seu microfone, quando dá para medir
    mic: Option<f32>,
}

fn near(v: &mut f32, to: f32, k: f32) {
    *v += (to - *v) * k.min(1.);
}

/// Mola: `v` é (posição, velocidade). Passos curtos: com poucos quadros ela não dispara.
fn spring(v: &mut (f32, f32), to: f32, pull: f32, brake: f32, dt: f32) {
    let cuts = (dt * 240.).ceil().max(1.);
    let h = dt / cuts;
    for _ in 0..cuts as usize {
        v.1 += ((to - v.0) * pull - v.1 * brake) * h;
        v.0 += v.1 * h;
    }
}

impl Body {
    fn new(i: usize) -> Self {
        Body { z: (1., 0.), open: 1., blink: 1. + i as f32 * 0.9, ..Default::default() }
    }

    fn set(&mut self, doing: Doing, t: f32) {
        if self.doing != doing {
            if let Some((_, end)) = self.talks.last_mut().filter(|_| self.doing == Doing::Talk) {
                *end = Some(t);
            }
            if doing == Doing::Talk {
                self.talks.push((t, None));
            }
            self.doing = doing;
            self.since = t;
            self.poke(1.5);
            // um pulinho ao começar a falar, ouvir ou chamar
            self.y.1 = match doing {
                Doing::Talk => -126.,
                Doing::Listen | Doing::Hand => -98.,
                _ => self.y.1,
            };
        }
    }

    /// Um empurrão na geleia: positivo estica, negativo amassa.
    fn poke(&mut self, force: f32) {
        self.jelly.0.1 += force;
        self.jelly.2 = 1.;
    }

    fn step(&mut self, now: &Now) -> Pose {
        let (t, dt) = (now.t, now.dt);
        let s = t + now.i as f32 * 1.7;
        let live = now.live == Some(now.i);
        let nap = self.doing == Doing::Quiet && now.live.is_none() && t - self.since > NAP;
        let big = if live { BIG } else if now.live.is_some() { 0.86 } else { 1. };
        spring(&mut self.z, big, 170., 17., dt);
        spring(&mut self.y, 0., 190., 13., dt);
        let aim = [self.doing == Doing::Hand, self.doing == Doing::Work, self.doing == Doing::Talk, nap];
        for (v, on) in self.mix.iter_mut().zip(aim) {
            near(v, on as u8 as f32, dt * 9.);
        }
        let voice = if self.doing == Doing::Talk { ((t * 11.).sin() * 0.6 + (t * 17.3).sin() * 0.4).abs() } else { 0. };
        let hop = if self.doing == Doing::Hand { (t * 4.).sin().abs() * 0.06 } else { 0. };
        let slow = if self.doing == Doing::Quiet { 1.4 } else { 2.2 };
        let squash = (s * slow).sin() * 0.014 + voice * 0.045 + (-self.y.0 * 0.006).clamp(-0.1, 0.1) - self.mix[3] * 0.08;
        let side = now.n as f32 / 2. - 0.5 - now.i as f32;
        let lean = match self.doing {
            Doing::Talk => (t * 3.1).sin() * 0.06,
            Doing::Listen => 0.09 * if side < 0. { -1. } else { 1. },
            Doing::Work => (t * 9.).sin() * 0.015,
            _ => 0.,
        };
        near(&mut self.lean, lean, dt * 9.);
        // quem te ouve olha para você; os outros, para quem está na vez ou para o mouse
        let look = match (self.doing, now.live, now.mouse) {
            (Doing::Work, ..) => ((t * 5.).sin() * 0.45, -0.95),
            (Doing::Hand, ..) => (0., 0.7),
            (Doing::Talk, ..) => (0., (t * 2.).sin() * 0.15),
            _ if live => (0., 0.),
            (_, Some(j), _) => (if j > now.i { 1. } else { -1. }, 0.1),
            (_, None, Some(m)) if !nap => m,
            _ => (0., 0.),
        };
        near(&mut self.gaze.0, look.0, dt * 10.);
        near(&mut self.gaze.1, look.1, dt * 10.);
        // o acessório chega um pouco depois do corpo
        let (gx, gy) = (self.lean * 1.6 + self.gaze.0 * 0.03, squash * 2.);
        spring(&mut self.lag.0, gx, 190., 13., dt);
        spring(&mut self.lag.1, gy, 230., 12., dt);
        self.blink -= dt;
        if self.blink < -0.14 {
            self.blink = 1.5 + (s * 7.7).sin().abs() * 4.;
            // de vez em quando, uma tremidinha
            self.poke(if self.doing == Doing::Hand { 1.4 } else { 0.5 });
        }
        let open = if nap {
            0.
        } else if self.blink < 0. {
            0.05
        } else {
            match self.doing {
                Doing::Listen => 1.14,
                Doing::Work => 0.72,
                Doing::Quiet if now.live.is_some() && !live => 0.8,
                _ => 1.,
            }
        };
        near(&mut self.open, open, dt * 26.);
        let away = now.live.is_some() && !live && self.doing != Doing::Hand;
        near(&mut self.dim, if away { 0.5 } else { 0. }, dt * 9.);
        // a luz de todos fica acesa bem fraca, e cresce em quem está na vez
        let glow = if live {
            1. + voice * 0.15
        } else if now.live.is_some() || nap {
            0.2
        } else {
            0.5
        };
        near(&mut self.glow, glow, dt * 4.);
        let on = |doing| (self.doing == doing) as u8 as f32;
        let to = orbs::Glow {
            heart: match self.doing {
                Doing::Talk => 1.,
                Doing::Work => 0.,
                _ if nap => 0.,
                _ => 0.08,
            },
            seek: on(Doing::Work),
            rim: on(Doing::Listen),
            call: on(Doing::Hand),
            ..Default::default()
        };
        // a voz do agente não chega ao Melven: falando, a luz tem um ritmo próprio
        let own = (0.5 + 0.5 * (t * 7.3).sin() * (t * 2.9 + 1.).sin() + 0.25 * (t * 13.).sin()).clamp(0., 1.);
        let beat = match self.doing {
            Doing::Talk => own,
            Doing::Listen => now.mic.filter(|_| live).unwrap_or(0.5 + 0.35 * (t * 2.2).sin()),
            _ => 0.5 + 0.5 * (s * 1.4).sin(),
        };
        orbs::step(&mut self.shine, to, if self.doing == Doing::Work { 2.1 } else { 0.4 }, beat, dt);
        // mola frouxa: passa do ponto e volta, como gelatina
        let stretch = (s * 1.7).sin() * 0.018 - self.mix[3] * 0.08 + (-self.y.0 * 0.004).clamp(-0.1, 0.1)
            + match self.doing {
                Doing::Talk => (self.shine.beat - 0.4) * 0.13,
                Doing::Listen => 0.03 + self.shine.beat * 0.03,
                _ => 0.,
            };
        spring(&mut self.jelly.0, stretch, 150., 6., dt);
        spring(&mut self.jelly.1, self.lean * 0.7 + (s * 0.9).sin() * 0.015, 90., 5., dt);
        self.jelly.2 *= (-dt * 1.6).exp();
        self.moving = self.jelly.0.1.abs() > 0.12 && pets::kind() == Kind::Slimes || self.doing != Doing::Quiet || (self.z.0 - big).abs() > 0.01 || self.dim > 0.01 && !away || self.y.0.abs() > 0.5;
        Pose {
            x: 0.,
            y: 0.,
            z: self.z.0,
            t,
            gaze: self.gaze,
            lean: self.lean,
            tall: 1. + squash,
            hop,
            open: self.open,
            voice,
            lag: (self.lag.0.0 - gx, self.lag.1.0 - gy),
            hand: self.mix[0],
            work: self.mix[1],
            talk: self.mix[2],
            sleep: self.mix[3],
            dim: self.dim,
            glow: self.shine,
            jelly: slimes::Jelly { tall: self.jelly.0.0, lean: self.jelly.1.0, wave: self.jelly.2 * 0.6 + self.mix[2] * 0.35 },
        }
    }
}

/// O lugar de cada um: largura de um bichinho, distância entre eles e onde começa o primeiro.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Seats {
    w: f32,
    step: f32,
    x0: f32,
}

impl Seats {
    /// Largura do nome, sem encostar no do vizinho.
    fn label(&self) -> f32 {
        if self.step > 0. { (self.step - 8.).max(40.) } else { 240. }
    }
}

fn seats(width: f32, height: f32, n: usize) -> Seats {
    let k = n.max(1) as f32;
    let w = (width / k * 1.22).min(height * 0.28).min(width * 0.75).clamp(40., 170.);
    let step = if n > 1 { (w * 0.9).max(172.).min((width - w * 1.35) / (k - 1.)) } else { 0. };
    Seats { w, step, x0: (width - step * (k - 1.) - w) / 2. }
}

/// Os pixels mudam a cada quadro. As abas e o histórico só quando o estado muda.
struct RoomLayer(WeakEntity<MelvenApp>, bool);

impl Render for RoomLayer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.1 = true;
        let frame = self.0.upgrade().and_then(|app| app.read(cx).room.frame.clone());
        div().size_full().flex().justify_center().items_end().children(frame.map(|(f, w, h)| {
            img(ImageSource::Render(f)).flex_none().w(px(w)).h(px(h)).object_fit(ObjectFit::Fill)
        }))
    }
}

pub struct Room {
    /// a sala `id` está no lugar da conversa
    on: bool,
    /// a última sala aberta, e os bichinhos dela (os de `dens` são os de quando ela abriu)
    id: String,
    pets: Vec<Pet>,
    dens: Vec<Den>,
    /// a conversa nova que entra na sala quando a pessoa escolher o agente: (chat, sala)
    pub joining: Option<(String, String)>,
    /// quem saiu junto com um chat apagado, para voltar com o "Undo": (sala, lugar)
    lost: Option<(String, usize, Pet)>,
    bring: Option<members::Bring>,
    draft: Option<members::Draft>,
    bodies: Vec<Body>,
    clock: Instant,
    /// o laço que anima está rodando
    alive: bool,
    /// a cena pronta e o tamanho dela na tela
    frame: Option<(Arc<RenderImage>, f32, f32)>,
    layer: Option<Entity<RoomLayer>>,
    place: std::rc::Rc<Cell<Bounds<Pixels>>>,
    looks: HashMap<LookKey, Arc<Cast>>,
    /// o último desenho pronto de cada bichinho, enquanto o novo não chega
    worn: Vec<Option<Arc<Cast>>>,
    sewing: std::collections::HashSet<LookKey>,
    portraits: HashMap<LookKey, Option<Arc<RenderImage>>>,
    porch: porch::Porch,
    /// a conversa de quem está escolhido, acima dos bichinhos
    history: Option<Entity<History>>,
    /// a que altura do chão ela termina, e para onde essa linha está indo (`None`: sem conversa)
    cut: f32,
    aim: Option<f32>,
    hold: Option<Hold>,
    turn: u64,
    /// o bichinho da janela de configurar, do menu ou da pergunta antes de tirar
    editing: usize,
    /// onde o menu do botão direito abriu
    menu: Point<Pixels>,
    /// título e texto da pergunta antes de tirar
    ask: (String, &'static str),
    /// quem acabou de sair, enquanto dá para desfazer
    gone: Option<leave::Gone>,
    name: Option<(Entity<InputState>, Subscription)>,
}

impl Room {
    /// O alto da cabeça, com o chapéu, para um bichinho desta largura.
    fn head(&self, i: usize, w: f32) -> f32 {
        w * match self.pets[i].item.as_str() {
            _ if pets::kind() == Kind::Orbs => 1.08,
            _ if pets::kind() == Kind::Slimes => 0.2 + slimes::height(&self.pets[i].slime) / 2.28,
            "cowboy" => 1.4,
            "beret" => 1.3,
            "headphones" | "bow" => 1.22,
            // as orelhas passam da cabeça
            _ if self.pets[i].shape == "cat" => 1.24,
            _ => 1.1,
        }
    }

    pub fn load() -> Self {
        Room {
            on: false,
            id: String::new(),
            pets: vec![],
            bodies: vec![],
            worn: vec![],
            dens: std::fs::read(file()).map(|b| read(&b)).unwrap_or_default(),
            joining: None,
            lost: None,
            bring: None,
            draft: None,
            clock: Instant::now(),
            alive: false,
            frame: None,
            layer: None,
            place: Default::default(),
            looks: HashMap::new(),
            sewing: Default::default(),
            portraits: HashMap::new(),
            porch: Default::default(),
            history: None,
            cut: 0.,
            aim: None,
            hold: None,
            turn: 0,
            editing: 0,
            menu: Default::default(),
            ask: Default::default(),
            gone: None,
            name: None,
        }
    }

    /// Todas as salas, com os bichinhos de agora.
    pub fn all(&self) -> impl Iterator<Item = (&Den, &[Pet])> {
        self.dens.iter().map(|d| (d, if d.id == self.id { &self.pets[..] } else { &d.pets[..] }))
    }

    pub fn get(&self, id: &str) -> Option<(&Den, &[Pet])> {
        self.all().find(|(d, _)| d.id == id)
    }

    /// A sala em que esta conversa está.
    pub fn owner(&self, chat: &str) -> Option<&Den> {
        self.all().find(|(_, pets)| pets.iter().any(|p| p.chat == chat)).map(|(d, _)| d)
    }

    pub fn owns(&self, chat: &str) -> bool {
        self.owner(chat).is_some()
    }

    /// Passa os bichinhos da sala aberta para a lista.
    fn settle(&mut self) {
        if let Some(d) = self.dens.iter_mut().find(|d| d.id == self.id) {
            d.pets = self.pets.clone();
        }
    }

    /// Passa para outra sala; a de antes fica guardada.
    fn go(&mut self, id: &str) {
        if self.id != id {
            self.settle();
            self.id = id.into();
            self.reload();
        }
    }

    /// Monta de novo a sala aberta, depois de a lista mudar.
    fn reload(&mut self) {
        self.pets = self.dens.iter().find(|d| d.id == self.id).map(|d| d.pets.clone()).unwrap_or_default();
        self.bodies = (0..self.pets.len()).map(Body::new).collect();
        self.worn = vec![None; self.pets.len()];
        self.gone = None;
        self.editing = 0;
    }

    /// Muda as salas; a aberta só é remontada se os bichinhos dela mudaram.
    fn change(&mut self, how: impl FnOnce(&mut Vec<Den>)) {
        self.settle();
        how(&mut self.dens);
        let now = self.dens.iter().find(|d| d.id == self.id);
        if now.is_none() {
            self.on = false;
            self.id.clear();
        }
        if now.is_none_or(|d| d.pets != self.pets) {
            self.reload();
        }
        self.save();
    }

    /// Tira as conversas que não existem mais ou foram para outro workspace, e as salas sem projeto.
    pub fn prune(&mut self, store: &store::Store) {
        self.settle();
        let home = |path: &str| store.project(path).map(|p| p.workspace.as_str());
        let fine = |d: &Den| home(&d.project).is_some_and(|ws| d.pets.iter().all(|p| store.home_of(&p.chat) == Some(ws)));
        if self.dens.iter().all(fine) {
            return;
        }
        self.change(|dens| {
            dens.retain(|d| store.project(&d.project).is_some());
            for d in dens {
                let ws = store.project(&d.project).map(|p| p.workspace.clone());
                d.pets.retain(|p| store.home_of(&p.chat) == ws.as_deref());
            }
        });
    }

    pub fn on(&self) -> bool {
        self.on
    }

    pub fn width(&self) -> f32 {
        self.place.get().size.width.into()
    }

    /// A sala à vista.
    pub fn open(&self) -> Option<&Den> {
        self.dens.iter().find(|d| self.on && d.id == self.id)
    }

    pub fn close(&mut self) {
        self.on = false;
        self.gone = None;
    }

    fn save(&mut self) {
        self.settle();
        let all = Saved { rooms: self.dens.clone() };
        if let Err(e) = store::write_json(&file(), &all) {
            eprintln!("sala: {e}");
        }
    }
}

/// A última coisa que o agente disse na resposta mais nova.
fn last_words(chat: &Chat) -> Option<(usize, &str)> {
    let turn = chat.items.len().checked_sub(1)?;
    let Item::Turn { parts, .. } = &chat.items[turn] else { return None };
    let (_, text) = parts.iter().rev().find(|(kind, t)| matches!(kind.as_str(), "md" | "voice" | "error") && !t.trim().is_empty())?;
    Some((turn, text))
}

impl MelvenApp {
    /// O bichinho do chat aberto, com a sala ligada.
    pub fn in_room(&self) -> Option<usize> {
        let id = self.current.as_deref().filter(|_| self.room.on)?;
        self.room.pets.iter().position(|p| p.chat == id)
    }

    /// A conversa deste bichinho.
    fn pet_chat(&self, i: usize) -> Option<&Chat> {
        self.store.get(&self.room.pets.get(i)?.chat)
    }

    /// Entra na sala: os bichinhos no lugar da conversa. Continua com quem já estava aberto.
    pub fn enter_room(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.room.get(id).map(|(d, _)| d.project.clone()) else { return };
        if self.room.id != id {
            self.talk_stop(true, cx);
            self.talk_stop(false, cx);
        }
        self.room.go(id);
        self.room.on = true;
        self.popup = Popup::None;
        self.place(&project);
        for p in &self.room.pets {
            self.side.unread.remove(&p.chat);
        }
        if self.room.pets.is_empty() {
            return self.switch_chat(None, window, cx);
        }
        let i = self.room.pets.iter().position(|p| self.current.as_ref() == Some(&p.chat)).unwrap_or(0);
        self.pick_pet(i, window, cx);
    }

    /// Volta para a conversa sozinha, com o chat de quem está escolhido.
    pub fn leave_room(&mut self, cx: &mut Context<Self>) {
        self.room.close();
        self.popup = Popup::None;
        cx.notify();
    }

    /// Escolhe com quem falar.
    fn pick_pet(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.pet_chat(i).map(|c| c.id.clone()) else { return };
        self.room.bodies[i].called = false;
        if self.current.as_ref() == Some(&id) {
            self.input.update(cx, |s, cx| s.focus(window, cx));
            cx.notify();
        } else {
            self.switch_chat(Some(id), window, cx);
        }
    }

    fn select_pet(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(b) = self.room.bodies.get_mut(i) {
            b.poke(-2.6);
        }
        self.pick_pet(i, window, cx);
    }

    /// Ctrl+1 a Ctrl+5 na sala.
    pub fn room_key(&mut self, stroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = stroke.modifiers;
        if !m.control || m.alt || m.shift || m.platform || self.popup != Popup::None || self.in_room().is_none() {
            return false;
        }
        let Some(n) = stroke.key.parse::<usize>().ok().filter(|n| (1..=MOST).contains(n)) else { return false };
        if n <= self.room.pets.len() {
            self.talk_start(n - 1, true, window, cx);
        }
        true
    }

    /// Começou a segurar um bichinho: escolhe, e se não soltar logo abre o microfone para ele.
    fn talk_start(&mut self, i: usize, key: bool, window: &mut Window, cx: &mut Context<Self>) {
        // a tecla apertada se repete sozinha
        if self.room.hold.as_ref().is_some_and(|h| h.pet == i && h.key == key) {
            return;
        }
        self.talk_stop(true, cx);
        self.talk_stop(false, cx);
        self.select_pet(i, window, cx);
        let Some(chat) = self.current.clone() else { return };
        self.room.turn += 1;
        let turn = self.room.turn;
        self.room.hold = Some(Hold { chat, pet: i, key, open: false, turn });
        cx.spawn(async move |this, cx| {
            smol::Timer::after(TAP).await;
            let _ = this.update(cx, |me, cx| me.talk_open(turn, cx));
        })
        .detach();
    }

    fn talk_open(&mut self, turn: u64, cx: &mut Context<Self>) {
        let Some(h) = self.room.hold.as_mut().filter(|h| h.turn == turn) else { return };
        let id = h.chat.clone();
        if self.store.get(&id).is_none_or(|c| ["ollama", "opencode"].contains(&c.agent.as_str())) {
            self.room.hold = None;
            let name = self.store.get(&id).map_or("This one", |c| agent_name(&c.agent)).to_string();
            self.toast(crate::toast::Kind::Warning, format!("{name} has no voice of its own: write to this one, or give it another agent."), None, cx);
            cx.notify();
            return;
        }
        h.open = true;
        if !self.voices.contains(&id) && self.busy_line(&id, cx) {
            self.room.hold = None;
            return;
        }
        self.open_term(&id, cx);
        self.hold_mic(&id);
        cx.notify();
    }

    /// Soltou a tecla (`key`) ou o mouse: o microfone fecha logo depois da última palavra.
    pub fn talk_stop(&mut self, key: bool, cx: &mut Context<Self>) {
        let Some(h) = self.room.hold.take_if(|h| h.key == key) else { return };
        cx.notify();
        if !h.open {
            return;
        }
        let wait = tail(self.store.get(&h.chat).map_or("", |c| &c.agent));
        cx.spawn(async move |this, cx| {
            smol::Timer::after(wait).await;
            let _ = this.update(cx, |me, _| {
                // já está falando com ele de novo
                if me.room.hold.as_ref().is_some_and(|n| n.open && n.chat == h.chat) {
                    return;
                }
                me.release_mic(&h.chat);
            });
        })
        .detach();
    }

    /// Com dois ou mais agentes em ligação, um fala de cada vez (`floor`).
    pub fn mind_floor(&mut self, cx: &mut Context<Self>) {
        if self.floor_on || self.voices.len() < 2 {
            return;
        }
        self.floor_on = true;
        let clock = std::time::Instant::now();
        cx.spawn(async move |this, cx| {
            loop {
                smol::Timer::after(Duration::from_millis(50)).await;
                let more = this.update(cx, |me, cx| {
                    let agent = |id: &str| me.store.get(id).map_or("", |c| &c.agent);
                    // todos os Codex falam pelo mesmo programa: parar um pararia o outro
                    let codex = me.voices.iter().filter(|id| agent(id) == "codex").count();
                    let mut calls: Vec<_> = me
                        .voices
                        .iter()
                        .filter(|id| codex < 2 || agent(id) != "codex")
                        .map(|id| (id.clone(), me.calls.get(id).is_some_and(|c| c.speaking || c.waiting)))
                        .collect();
                    calls.sort();
                    let user = me.room.hold.as_ref().filter(|h| h.open).map(|h| h.chat.clone());
                    for (id, on) in me.floor.step(clock.elapsed().as_secs_f32(), &calls, user.as_deref()) {
                        if let Some(term) = me.terms.get(&id) {
                            term.send(crate::term::Cmd::Hold(on));
                        }
                        cx.notify();
                    }
                    me.floor_on = me.voices.len() > 1;
                    me.floor_on
                });
                if !more.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn talk_key_up(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.room.hold.as_ref().is_some_and(|h| h.key && key == (h.pet + 1).to_string()) {
            self.talk_stop(true, cx);
        }
    }

    /// Lê a situação de cada agente e avança o movimento. `None`: a sala não está à vista.
    fn room_step(&mut self, dt: f32, cx: &App) -> Option<(Scene, Duration)> {
        let sel = self.in_room()?;
        let t = self.room.clock.elapsed().as_secs_f32();
        let typing = !self.input.read(cx).value().trim().is_empty();
        let n = self.room.pets.len();
        let mut all = vec![];
        for i in 0..n {
            let chat = self.pet_chat(i);
            let id = chat.map(|c| c.id.clone()).unwrap_or_default();
            let run = self.running.get(&id);
            let writing = run.is_some_and(|r| r.status == "Writing");
            let words = chat.and_then(last_words).map_or(0, |(_, t)| t.chars().take(200).count());
            let ended = match chat.and_then(|c| c.items.last()) {
                Some(Item::Turn { at, .. }) => *at,
                _ => 0.,
            };
            all.push((run.is_some(), writing, self.menus.contains_key(&id), self.calls.get(&id).copied().unwrap_or_default(), words, ended));
        }
        let room = &mut self.room;
        // quem fala em voz alta fica na vez, mesmo que você já esteja olhando outro
        let aloud = all.iter().position(|a| a.3.speaking);
        for (i, (running, writing, asking, call, words, ended)) in all.into_iter().enumerate() {
            let b = &mut room.bodies[i];
            if running {
                b.called = false;
                b.talk_until = 0.;
            } else if words > 0 && b.seen.is_some_and(|seen| ended > seen) {
                if i == sel {
                    b.talk_until = t + (words as f32 * 0.03).clamp(1.5, 6.);
                } else {
                    b.called = true;
                }
            }
            if !running {
                b.seen = Some(ended.max(b.seen.unwrap_or(0.)));
            }
            if call.speaking {
                b.called = false;
            }
            let held = room.hold.as_ref().is_some_and(|h| h.pet == i && h.open);
            // o microfone pode ficar aberto enquanto ele responde: a voz dele vem antes
            let doing = if held {
                Doing::Listen
            } else if call.waiting {
                // quer falar, mas outro está com a palavra
                Doing::Hand
            } else if call.speaking {
                Doing::Talk
            } else if call.mic {
                Doing::Listen
            } else if call.thinking {
                Doing::Work
            } else if asking || b.called {
                Doing::Hand
            } else if i == sel && (writing || t < b.talk_until) {
                Doing::Talk
            } else if running {
                Doing::Work
            } else if i == sel && typing {
                Doing::Listen
            } else {
                Doing::Quiet
            };
            b.set(doing, t);
        }
        let held = room.hold.as_ref().filter(|h| h.open).map(|h| h.pet);
        let live = held.or(aloud).or(Some(sel)).filter(|i| matches!(room.bodies[*i].doing, Doing::Talk | Doing::Listen));
        let place = room.place.get();
        let (width, height) = (f32::from(place.size.width), f32::from(place.size.height) - LOW);
        if width < 60. || height < 60. {
            return Some((Scene::default(), Duration::from_millis(50)));
        }
        let mic = self.wave.read(cx).volume();
        Some((self.room_scene(t, dt, live, mic, (width, height)), Duration::ZERO))
    }

    fn room_scene(&mut self, t: f32, dt: f32, live: Option<usize>, mic: Option<f32>, (width, height): (f32, f32)) -> Scene {
        let room = &mut self.room;
        let n = room.pets.len();
        let s = seats(width, height, n);
        // a cena vai só até onde o maior deles alcança
        let tall = (s.w * 3.).min(height).ceil();
        // a conversa termina logo acima deles; a linha anda macia quando isso muda
        match room.aim {
            Some(aim) if room.cut > 0. => near(&mut room.cut, aim, dt * 12.),
            Some(aim) => room.cut = aim,
            None => room.cut = 0.,
        }
        // a cena cresce até cobrir a faixa em que o texto some; a luz fica do mesmo tamanho
        let roof = if room.cut > 0. { (room.cut + RAMP + 8.).min(height).ceil() - tall } else { 0. }.max(0.);
        let tall = tall + roof;
        let mut pets = vec![];
        for i in 0..n {
            let b = &mut room.bodies[i];
            let mid = s.x0 + s.step * i as f32 + s.w / 2.;
            let mouse = room_mouse().map(|(x, y)| {
                (((x - mid) / 300.).clamp(-1., 1.), (-(y - (height - s.w / 2.)) / 300. * 0.8).clamp(-0.8, 0.8))
            });
            let mut p = b.step(&Now { t, dt, i, n, live, mouse, mic });
            let z = p.z;
            let shift = (n as f32 / 2. - 0.5 - i as f32) * s.w * 0.32 * (z - 1.).max(0.);
            p.x = mid + shift;
            p.y = tall - s.w * 0.09 + b.y.0 * 0.6;
            p.z = s.w / 2.28 * z;
            pets.push((i, p, b.glow, room.pets[i].color.clone()));
        }
        // as ondas saem do meio do corpo de quem fala
        let reach = (width * 0.6).min(620.);
        let mut waves = vec![];
        for (i, p, ..) in &pets {
            let talks = &mut room.bodies[*i].talks;
            talks.retain(|(_, end)| end.is_none_or(|e| !Wave::gone(t - e, reach)));
            waves.extend(talks.iter().map(|(from, end)| Wave { x: p.x, y: p.y - p.z * 0.95, begun: t - from, ended: end.map(|e| t - e), reach }));
        }
        // quem está na vez fica na frente; quem chama, logo atrás
        let front = |i: usize| match room.bodies[i].doing {
            _ if live == Some(i) => 2,
            Doing::Hand => 1,
            _ => 0,
        };
        pets.sort_by_key(|(i, ..)| (front(*i), (n as i32 / 2 - (*i as i32 - n as i32 / 2).abs())));
        // a sala mudando de tamanho também pede todos os quadros
        let resizing = room.frame.as_ref().is_some_and(|(_, w, _)| (w - width).abs() > 0.5);
        let busy = resizing || !waves.is_empty() || room.bodies.iter().any(|b| b.moving);
        Scene { w: width, h: tall + LOW, feet: tall - s.w * 0.09, roof, cut: room.cut, waves, z: s.w / 2.28 * BIG, pets, busy, ..Default::default() }
    }

    /// Mantém a animação andando enquanto a sala aparece.
    fn keep_room_alive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.room.alive {
            return;
        }
        self.room.alive = true;
        let app = cx.weak_entity();
        self.room.layer = Some(cx.new(|_| RoomLayer(app, true)));
        cx.spawn_in(window, async move |this, cx| {
            let mut before = Instant::now();
            let mut quality = crate::frames::Quality::default();
            let mut native = 1.;
            loop {
                let begun = Instant::now();
                let dt = (begun - before).as_secs_f32().min(0.05);
                before = begun;
                let next = this.update_in(cx, |me, window, cx| {
                    me.in_room()?;
                    if !me.scene_visible(window) {
                        return Some((None, Duration::from_millis(150)));
                    }
                    // Sem foco, aguarda o compositor. Em primeiro plano prepara o próximo em paralelo.
                    if !window.is_window_active() && me.room.layer.as_ref().is_some_and(|layer| !layer.read(cx).1) {
                        return Some((None, Duration::from_millis(50)));
                    }
                    let old_cut = me.room.cut;
                    let status: [_; MOST] = std::array::from_fn(|i| me.room.bodies.get(i).map(|b| b.doing));
                    let (mut scene, wait) = me.room_step(dt, cx)?;
                    if (old_cut - me.room.cut).abs() > 0.01
                        || status.iter().enumerate().any(|(i, old)| *old != me.room.bodies.get(i).map(|b| b.doing))
                    {
                        cx.notify();
                    }
                    native = window.scale_factor();
                    scene.scale = quality.scale(native);
                    scene.back = back_color(&ds(cx));
                    scene.looks = me.wear(scene.z * scene.scale, window, cx);
                    // parados respiram a 30 quadros; com a janela atrás de outra, a 15
                    let fps = if !window.is_window_active() { 15. } else if scene.busy { 60. } else { 30. };
                    Some((Some(scene), wait.max(Duration::from_secs_f32(1. / fps))))
                });
                let Ok(Some((scene, wait))) = next else { break };
                if let Some(scene) = scene.filter(|s| s.w > 0.) {
                    let (w, h) = (scene.w, scene.h);
                    let image = cx.background_executor().spawn(async move { scene.draw() }).await;
                    quality.sample(native, begun.elapsed(), wait);
                    let ok = this.update_in(cx, |me, window, cx| {
                        // cada quadro ocupa a placa de vídeo até ser solto
                        if let Some((old, ..)) = me.room.frame.replace((image, w, h)) {
                            cx.drop_image(old, Some(window));
                        }
                        if let Some(layer) = &me.room.layer {
                            layer.update(cx, |layer, cx| { layer.1 = false; cx.notify(); });
                        }
                    });
                    if ok.is_err() {
                        break;
                    }
                }
                smol::Timer::after(wait.saturating_sub(begun.elapsed()).max(Duration::from_millis(1))).await;
            }
            let _ = this.update_in(cx, |me, window, cx| {
                me.room.alive = false;
                me.room.layer = None;
                if let Some((old, ..)) = me.room.frame.take() {
                    cx.drop_image(old, Some(window));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Os desenhos de cada bichinho neste tamanho; os que faltam são montados fora da tela.
    fn wear(&mut self, z: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<Option<Arc<Cast>>> {
        // de 12 em 12: arrastar a divisória não monta tudo de novo a cada ponto
        let size = (z / 12.).ceil() as u32 * 12;
        let dark = ds(cx).dark;
        let mut used = vec![];
        for i in 0..self.room.pets.len() {
            let p = &mut self.room.pets[i];
            if p.slime.is_empty() {
                // cada um começa com um formato diferente
                p.slime = slimes::SHAPES[i % slimes::SHAPES.len()].0.into();
            }
            let key = p.look(size, dark);
            used.push(key.clone());
            if let Some(look) = self.room.looks.get(&key) {
                self.room.worn[i] = Some(look.clone());
                continue;
            }
            if !self.room.sewing.insert(key.clone()) {
                continue;
            }
            cx.spawn_in(window, async move |this, cx| {
                let k = key.clone();
                let look = cx.background_executor().spawn(async move { pets::cast(&k) }).await;
                let _ = this.update(cx, |me, _| {
                    me.room.sewing.remove(&key);
                    me.room.looks.insert(key, Arc::new(look));
                });
            })
            .detach();
        }
        self.room.looks.retain(|k, _| used.contains(k));
        self.room.worn.clone()
    }

    pub fn render_room(&mut self, sel: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.keep_room_alive(window, cx);
        let d = ds(cx);
        let n = self.room.pets.len();
        let place = self.room.place.get();
        let (width, height) = (f32::from(place.size.width), f32::from(place.size.height) - LOW);
        let s = seats(width, height, n);
        let ready = width > 60.;
        let (cell, me) = (self.room.place.clone(), cx.entity_id());
        let corner = place.origin;
        let stage = div()
            .id("room-stage")
            .relative()
            .flex_1()
            .min_h_0()
            // o contorno da sidebar é uma sombra de 1 px para fora dela: a cena não pode cobrir
            .mx(px(1.))
            // passa por baixo dos cartões, que vêm depois
            .mb(px(-LOW))
            .overflow_hidden()
            .on_mouse_move(move |e: &MouseMoveEvent, _, _| {
                MOUSE.set(Some((f32::from(e.position.x - corner.x), f32::from(e.position.y - corner.y))));
            })
            .child(
                canvas(
                    move |bounds, window, _| {
                        if cell.replace(bounds).size != bounds.size {
                            window.on_next_frame(move |_, cx| cx.notify(me));
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        // Tudo fica preso ao centro da sala: enquanto um painel desliza, a medida e a cena são as
        // de um ou dois quadros atrás, e é o layout que põe os bichinhos no lugar certo.
        let group = div().relative().flex_none().w(px(width)).h_full().children(self.room.layer.clone().map(|view| {
            AnyView::from(view).cached(StyleRefinement::default().absolute().size_full())
        }));
        let mut crowd = div().absolute().top_0().left_0().right_0().bottom(px(LOW));
        if ready {
            for i in 0..n {
                crowd = crowd.child(
                    div()
                        .id(("pet", i))
                        .absolute()
                        .bottom_0()
                        .left(px(s.x0 + s.step * i as f32 + (s.w - s.step.max(s.w * 0.7)) / 2.))
                        .w(px(s.step.max(s.w * 0.7)))
                        .h(px(s.w * 1.05))
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                            // o foco vai para o campo de mensagem
                            window.prevent_default();
                            this.talk_start(i, false, window, cx);
                        }))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            this.pet_menu(i, e.position, cx)
                        }))
                        .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                            if e.click_count() == 2 {
                                this.edit_pet(i, window, cx);
                            }
                        })),
                );
            }
            crowd = crowd.children(self.render_bubbles(sel, s, width, cx));
            // no fim da fila: o aviso de quem saiu ou um lugar vazio, se couber
            let end = s.x0 + s.step * (n as f32 - 1.) + s.w / 2. + s.label() / 2.;
            let high = s.w * 0.52;
            if self.room.gone.is_some() {
                let left = (end + 8.).min(width - 186. - 12.).max(0.);
                crowd = crowd.child(div().absolute().left(px(left)).bottom(px(high - 22.)).child(self.render_gone(cx)));
            } else if n < MOST && end + 56. + 12. < width {
                let hover = d.hover;
                let empty = div()
                    .id("pet-add")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(48.))
                    .rounded_full()
                    .border_1()
                    .border_dashed()
                    .border_color(d.icon_default.opacity(0.5))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(icon("plus", 16., d.icon_default))
                    .on_click(cx.listener(|this, e: &ClickEvent, _, cx| this.open_room_add(e.position(), cx)));
                let empty = self.tip(empty, "pet-add", "Add chat", ds::Side::Top, cx);
                crowd = crowd.child(div().absolute().left(px(end + 8.)).bottom(px(high - 24.)).child(empty));
            }
        }
        let history = self.room_history(sel, s, height, cx);
        let den = self.room.open().cloned().unwrap_or_default();
        let place = self.pet_chat(sel).map(|c| self.chat_place(c, &den.project));
        let stage = stage.children(history).child(div().absolute().size_full().flex().justify_center().child(group.child(crowd)));
        // presos ao centro como os bichinhos: cada nome fica embaixo do seu
        let mut names = div().relative().flex_none().w(px(width)).h(px(44.));
        if ready {
            // sala estreita: só o nome de quem está na vez, inteiro; dos outros, a bolinha
            let tight = s.label() < 96.;
            // o escolhido primeiro: as bolinhas dos vizinhos ficam por cima da área dele
            for i in std::iter::once(sel).chain((0..n).filter(|i| *i != sel)) {
                let mid = s.x0 + s.step * i as f32 + s.w / 2.;
                let wide = if tight && i == sel { (mid.min(width - mid) * 2. - 16.).min(220.) } else { s.label() };
                names = names.child(self.render_pet_name(i, i == sel, wide, tight, cx).absolute().top_0().left(px(mid - wide / 2.)));
            }
        }
        let names = div().flex().flex_none().justify_center().pt(px(2.)).pb(px(18.)).child(names);
        // sidebar recolhida e sala estreita: o botão de abrir a sidebar fica no canto
        let shut = 1. - self.fx.show("side", !self.side_shut, 260).unwrap_or(0.);
        let corner = (48. - (width - 688.)).clamp(0., 24.) * shut;
        let area = div()
            .v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(stage)
            .child(names)
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .max_w(px(688.))
                    .mx_auto()
                    .px(px(24.))
                    .pb(px(24.))
                    .children(self.current.as_deref().and_then(|id| self.render_services(id, cx)))
                    .child(self.render_composer(cx)),
            )
            .child(
                div()
                    .absolute()
                    .top(px(10.))
                    .left(px(corner))
                    .right_0()
                    .mx_auto()
                    .w_full()
                    .max_w(px(688.))
                    .pl(px(24. + INDENT))
                    // sala estreita: o botão do painel de arquivos fica no canto
                    .pr(px(if width < 780. { 48. } else { 24. }))
                    .h_flex()
                    .items_center()
                    .gap(px(2.))
                    .child(div().absolute().left(px(24.)).top_0().bottom_0().flex().items_center().child(icon("pets", 16., d.icon_default)))
                    // o nome da sala e, mais claro, com quem se fala
                    .child(
                        div()
                            .h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(8.))
                            .mr(px(8.))
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .child(div().flex_none().max_w(relative(0.6)).truncate().text_color(d.text_primary).child(den.name.clone()))
                            .child(div().min_w_0().truncate().text_size(px(12.)).text_color(d.text_secondary).children(place)),
                    )
                    .when(n < MOST, |s| {
                        s.child(
                            button("room-add", "Add chat", Some("plus"), Variant::Ghost, &d)
                                .on_click(cx.listener(|this, e: &ClickEvent, _, cx| this.open_room_add(e.position(), cx))),
                        )
                    })
                    .child(
                        button("room-edit", "Customize", Some("sliders"), Variant::Ghost, &d)
                            .on_click(cx.listener(move |this, _, window, cx| this.edit_pet(sel, window, cx))),
                    ),
            );
        self.takes_files(area, cx).into_any_element()
    }

    fn history_key(&self, chat: &Chat) -> crate::history::Key {
        let size = |i: &Item| match i {
            Item::User { t, .. } => t.len(),
            Item::Turn { parts, .. } => parts.iter().map(|(_, t)| t.len() + 1).sum(),
        };
        let mut open: Vec<usize> = self.steps_open.iter().filter(|(c, _)| *c == chat.id).map(|(_, i)| *i).collect();
        open.sort_unstable();
        crate::history::Key {
            chat: chat.id.clone(),
            size: (chat.items.len(), chat.items.iter().rev().take(4).map(size).sum()),
            busy: self.running.contains_key(&chat.id),
            doing: self.running.get(&chat.id).map(|r| (r.status.clone(), r.started.elapsed().as_secs())),
            open,
            copied: self.copied,
            tip: self.tip_over.clone().filter(|t| t.starts_with("copy-")),
            pictures: crate::media::READY.load(std::sync::atomic::Ordering::Relaxed),
        }
    }

    /// A conversa de quem está escolhido, do alto da sala até logo acima das cabeças.
    fn room_history(&mut self, sel: usize, s: Seats, height: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let me = cx.weak_entity();
        let view = self.room.history.get_or_insert_with(|| cx.new(|_| History::new(me))).clone();
        let key = self.pet_chat(sel).map(|c| self.history_key(c)).unwrap_or_default();
        view.update(cx, |v, cx| v.show(key, cx));
        let heads = (0..self.room.pets.len()).map(|i| self.room.head(i, s.w * BIG)).fold(0., f32::max);
        let aim = heads + 12.;
        // numa janela baixa, sem lugar para ler nada, ela não aparece
        self.room.aim = Some(aim).filter(|aim| height - aim > 72. + RAMP && !view.read(cx).is_empty());
        let cut = Some(self.room.cut).filter(|c| *c > 0. && self.room.aim.is_some())?;
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom(px(LOW + cut))
                .flex()
                .justify_center()
                .child(div().w_full().max_w(px(688.)).h_full().child(AnyView::from(view).cached(StyleRefinement::default().size_full())))
                .into_any_element(),
        )
    }

    /// O aviso de quem chama. A resposta de quem está na vez vai na conversa.
    fn render_bubbles(&self, sel: usize, s: Seats, width: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let d = ds(cx);
        let mut all = vec![];
        let head = |i: usize, z: f32| self.room.head(i, s.w * z);
        // encosta o balão na borda quando o bichinho está num canto
        let hold = |mid: f32, w: f32| {
            let left = (mid - w / 2.).clamp(12., (width - w - 12.).max(12.));
            let lean = mid - (left + w / 2.);
            div().absolute().left(px(left)).w(px(w)).flex().map(|el| {
                if lean < -20. {
                    el.justify_start()
                } else if lean > 20. {
                    el.justify_end()
                } else {
                    el.justify_center()
                }
            })
        };
        for i in 0..self.room.pets.len() {
            let mid = s.x0 + s.step * i as f32 + s.w / 2.;
            let b = &self.room.bodies[i];
            if i != sel && b.doing == Doing::Hand {
                let asking = self.pet_chat(i).is_some_and(|c| self.menus.contains_key(&c.id));
                let note = div()
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(12.))
                    .bg(d.surface_raised)
                    .shadow(d.shadow_surface())
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .whitespace_nowrap()
                    .child(if asking { "Needs you" } else if self.pet_chat(i).and_then(|c| self.calls.get(&c.id)).is_some_and(|c| c.waiting) { "Waiting" } else { "Done" });
                all.push(hold(mid, 120.).bottom(px(head(i, 1.) + 4.)).child(note).into_any_element());
            }
        }
        all
    }

    /// O nome e o que está fazendo, no meio, embaixo de cada um. O escolhido fica aceso.
    fn render_pet_name(&self, i: usize, on: bool, width: f32, tight: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let d = ds(cx);
        let pet = &self.room.pets[i];
        let chat = self.pet_chat(i);
        let body = &self.room.bodies[i];
        let status = match body.doing {
            Doing::Hand if chat.is_some_and(|c| self.menus.contains_key(&c.id)) => "Needs you".to_string(),
            Doing::Hand if chat.is_some_and(|c| self.calls.get(&c.id).is_some_and(|c| c.waiting)) => "Waiting".into(),
            Doing::Hand => "Done".into(),
            Doing::Talk => "Talking".into(),
            Doing::Work => chat.and_then(|c| self.running.get(&c.id)).map_or("Working".into(), |r| r.status.clone()),
            // a ligação ainda está abrindo: não adianta falar
            Doing::Listen if self.room.hold.as_ref().is_some_and(|h| h.pet == i && h.open)
                && !chat.and_then(|c| self.calls.get(&c.id)).is_some_and(|c| c.mic) => "Connecting…".into(),
            Doing::Listen => "Listening".into(),
            Doing::Quiet => "Idle".into(),
        };
        let title = chat.map_or("New chat".to_string(), store::Chat::name);
        // só quem chama ganha cor
        let (dot, ink) = match body.doing {
            Doing::Hand if status == "Done" => (d.text_primary, d.text_secondary),
            // no claro, letra amarela não se lê
            Doing::Hand => (d.warning, if d.dark { d.warning } else { d.text_primary }),
            Doing::Quiet => (d.icon_default.opacity(0.5), d.text_secondary),
            _ => (d.text_primary, d.text_secondary),
        };
        // de outro projeto: diz qual, antes do que está fazendo
        let status = match chat.filter(|c| self.room.open().is_some_and(|r| r.project != c.cwd)).and_then(|c| self.store.project(&c.cwd)) {
            Some(p) => format!("{} · {status}", cut(&p.name, 18)),
            None => status,
        };
        let t = self.fx.smooth(&format!("pet-name-{i}"), on, 200).unwrap_or(0.);
        let lit = d.text_primary;
        let group: SharedString = format!("pet-name-{i}").into();
        let el = div()
            .id(("pet-name", i))
            .group(group.clone())
            .relative()
            .v_flex()
            .w(px(width))
            .h(px(44.))
            .items_center()
            .justify_center()
            .px(px(4.))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| this.pet_menu(i, e.position, cx)))
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                if e.click_count() == 2 { this.edit_pet(i, window, cx) } else { this.select_pet(i, window, cx) }
            }));
        let el = if self.popup == Popup::None {
            let act = if ["ollama", "opencode"].contains(&pet.agent.as_str()) { "" } else { ", hold to talk" };
            let how = format!("{}\n{} · Ctrl+{}{act}", cut(&title, 34), agent_name(&pet.agent), i + 1);
            self.tip(el, &format!("pet-name-{i}"), how, ds::Side::Top, cx)
        } else {
            el
        };
        el.child(
            div()
                .max_w_full()
                .truncate()
                .text_size(px(14.))
                .line_height(px(20.))
                .font_weight(if on { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                .text_color(d.text_primary.opacity(0.62 + 0.38 * t))
                .group_hover(group.clone(), move |s| s.text_color(lit))
                .child(if tight && !on { String::new() } else { title }),
        )
        .child(
            div()
                .h_flex()
                .max_w(relative(if tight { 0.6 } else { 1. }))
                .h(px(16.))
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(ink)
                .child(div().flex_none().size(px(6.)).rounded_full().bg(dot))
                .when(!tight || on, |s| s.child(div().min_w_0().truncate().child(status))),
        )
        .when(!tight || on, |s| s.children(self.pet_close(i, group, cx)))
    }

    pub fn edit_pet(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pet) = self.room.pets.get(i) else { return };
        let (value, hint) = (pet.name.clone(), agent_name(&pet.agent).to_string());
        let name = cx.new(|cx| InputState::new(window, cx).default_value(value).placeholder(hint));
        let sub = cx.subscribe_in(&name, window, |this, name, e: &InputEvent, _, cx| match e {
            InputEvent::Change => {
                let i = this.room.editing;
                if let Some(p) = this.room.pets.get_mut(i) {
                    p.name = name.read(cx).value().chars().take(40).collect();
                    this.room.save();
                    cx.notify();
                }
            }
            InputEvent::PressEnter { .. } => {
                this.popup = Popup::None;
                cx.notify();
            }
            _ => {}
        });
        self.room.editing = i;
        self.room.name = Some((name, sub));
        self.popup = Popup::Pet;
        self.selects.close();
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn change_pet(&mut self, cx: &mut Context<Self>, how: impl FnOnce(&mut Pet)) {
        let i = self.room.editing;
        let Some(p) = self.room.pets.get_mut(i) else { return };
        how(p);
        // um pulinho para mostrar a roupa nova
        self.room.bodies[i].y.1 = -126.;
        self.room.save();
        cx.notify();
    }

    /// Uma miniatura; `None` enquanto ela é desenhada.
    fn portrait(&mut self, pet: &Pet, side: f32, window: &Window, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        let key = pet.look((side * window.scale_factor()).round() as u32, ds(cx).dark);
        if let Some(done) = self.room.portraits.get(&key) {
            return done.clone();
        }
        self.room.portraits.insert(key.clone(), None);
        cx.spawn_in(window, async move |this, cx| {
            let k = key.clone();
            let image = cx.background_executor().spawn(async move { pets::picture(&k) }).await;
            let _ = this.update_in(cx, |me, window, cx| {
                if matches!(me.popup, Popup::Pet | Popup::RoomNew | Popup::RoomBring) {
                    me.room.portraits.insert(key, Some(image));
                } else {
                    // a janela fechou antes
                    me.room.portraits.remove(&key);
                    cx.drop_image(image, Some(window));
                }
                cx.notify();
            });
        })
        .detach();
        None
    }

    /// Nenhum diálogo com miniaturas está aberto.
    pub fn clear_portraits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.room.portraits.is_empty() {
            self.drop_portraits(window, cx, |_| false);
        }
    }

    /// Solta as miniaturas que não estão mais à vista.
    fn drop_portraits(&mut self, window: &mut Window, cx: &mut Context<Self>, keep: impl Fn(&LookKey) -> bool) {
        let gone: Vec<_> = self.room.portraits.keys().filter(|k| !keep(k)).cloned().collect();
        for k in gone {
            if let Some(Some(image)) = self.room.portraits.remove(&k) {
                cx.drop_image(image, Some(window));
            }
        }
    }

    pub fn render_pet_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.popup == Popup::Pet;
        let t = self.fx.show("pet-editor", open, 130)?;
        let lift = self.fx.show("pet-editor-card", open, 200).unwrap_or(0.);
        let pet = self.room.pets.get(self.room.editing)?.clone();
        let name = self.room.name.as_ref()?.0.clone();
        let color = pet.color.clone();
        self.drop_portraits(window, cx, |k| k.1 == color);
        let _shade = ds::faded(t);
        let d = ds(cx);
        let main = self.portrait(&pet, 132., window, cx);
        // um orbe é só ele e a cor; a forma e o acessório do bichinho ficam guardados
        // o slime também só tem o formato e a cor
        let kind = pets::kind();
        let forms: &[(&'static str, &'static str)] = match kind {
            Kind::Pets => &pets::SHAPES,
            Kind::Orbs => &[],
            Kind::Slimes => &slimes::SHAPES,
        };
        let shapes: Vec<_> = forms
            .iter()
            .map(|(k, label)| {
                let p = if kind == Kind::Slimes {
                    Pet { slime: k.to_string(), ..pet.clone() }
                } else {
                    Pet { shape: k.to_string(), item: "none".into(), ..pet.clone() }
                };
                (*k, *label, if kind == Kind::Slimes { pet.slime == *k } else { pet.shape == *k }, self.portrait(&p, 60., window, cx))
            })
            .collect();
        let items: Vec<_> = pets::ITEMS
            .iter()
            .filter(|_| kind == Kind::Pets)
            .map(|(k, label)| {
                let p = Pet { item: k.to_string(), ..pet.clone() };
                (*k, *label, pet.item == *k, self.portrait(&p, 60., window, cx))
            })
            .collect();
        let title = |text: &str| {
            div().mt(px(18.)).mb(px(6.)).text_size(px(14.)).line_height(px(20.)).text_color(d.icon_active).child(text.to_string())
        };
        let ring = |on: bool| {
            let mut all = d.shadow_surface();
            if on {
                all.insert(0, BoxShadow::new(px(0.), px(0.), d.action.opacity(ds::shade_k())).spread_radius(px(1.5)));
            }
            all
        };
        let hover = d.hover;
        let choice = |id: ElementId, on: bool| {
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(12.))
                .cursor_pointer()
                .when(on, |s| s.bg(d.surface).shadow(ring(true)))
                .when(!on, |s| s.hover(move |s| s.bg(hover)))
        };
        let mut forms = div().h_flex().flex_wrap().gap(px(8.));
        for (k, label, on, image) in shapes {
            let key = format!("shape-{k}");
            let el = choice(SharedString::from(key.clone()).into(), on).size(px(64.)).child(shown(image, 60.));
            forms = forms.child(
                self.tip(el, &key, label, ds::Side::Top, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.change_pet(cx, |p| {
                        *(if kind == Kind::Slimes { &mut p.slime } else { &mut p.shape }) = k.into();
                    }))),
            );
        }
        let mut colors = div().h_flex().flex_wrap().gap(px(8.));
        for (k, label) in pets::COLORS {
            let key = format!("color-{k}");
            let el = choice(SharedString::from(key.clone()).into(), pet.color == k)
                .size(px(36.))
                .rounded(px(18.))
                .child(div().size(px(26.)).rounded(px(13.)).bg(rgb(u32::from_str_radix(k, 16).unwrap_or(0))).shadow(d.shadow_surface()));
            colors = colors.child(
                self.tip(el, &key, label, ds::Side::Top, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.change_pet(cx, |p| p.color = k.into()))),
            );
        }
        let mut extras = div().h_flex().flex_wrap().gap(px(8.));
        for (k, label, on, image) in items {
            let key = format!("item-{k}");
            let el = choice(SharedString::from(key.clone()).into(), on).size(px(64.)).child(shown(image, 60.));
            extras = extras.child(
                self.tip(el, &key, label, ds::Side::Top, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.change_pet(cx, |p| p.item = k.into()))),
            );
        }
        let i = self.room.editing;
        let chat = self.pet_chat(i).map(|c| {
            let name = div().min_w_0().truncate().text_size(px(13.)).line_height(px(20.)).text_color(d.text_secondary).child(c.name());
            div().h_flex().min_w_0().items_center().gap(px(8.)).child(agent_logo(&c.agent, true, &d)).child(name)
        });
        let close = |this: &mut Self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>| this.close_pet_editor(window, cx);
        let top = ds::dotted(&d)
            .rounded_t(px(16.))
            .h_flex()
            .items_center()
            .gap(px(20.))
            .h(px(156.))
            .pl(px(24.))
            .pr(px(56.))
            .child(div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(d.divider))
            .child(div().relative().child(shown(main, 132.)))
            .child(
                div()
                    .relative()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .child(div().font_weight(FontWeight::MEDIUM).child(Self::bare_input(&name, 20., 28., d.text_primary)))
                    .children(chat),
            )
            .child(div().absolute().right(px(16.)).top(px(16.)).child(ds::icon_button("dialog-close", "close", false, &d).on_click(cx.listener(close))));
        let body = div()
            .v_flex()
            .px(px(24.))
            .pb(px(20.))
            .when(kind != Kind::Orbs, |s| s.child(title("Shape")).child(forms))
            .child(title("Color"))
            .child(colors)
            .when(kind == Kind::Pets, |s| s.child(title("Accessory")).child(extras))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(6.))
                    .mt(px(24.))
                    .map(|s| {
                        s.child(
                            ds::icon_button_tone("pet-remove", "trash", false, true, &d)
                                .map(|el| self.tip(el, "pet-remove", "Take out of the room", ds::Side::Top, cx))
                                .on_click(cx.listener(move |this, _, window, cx| this.ask_remove_pet(i, window, cx))),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        button("pet-shuffle", "Shuffle", None, Variant::Secondary, &d)
                            .on_click(cx.listener(|this, _, _, cx| this.change_pet(cx, shuffle))),
                    )
                    .child(button("pet-done", "Done", None, Variant::Primary, &d).on_click(cx.listener(|this, _, window, cx| {
                        this.close_pet_editor(window, cx)
                    }))),
            );
        Some(crate::dialog_bare(560., div().v_flex().flex_none().child(top).child(body), cx.listener(close), (t, lift), &d))
    }

    fn close_pet_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = Popup::None;
        self.input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }
}

thread_local! {
    /// onde está o mouse, a partir do canto da sala: os bichinhos o seguem com os olhos
    static MOUSE: Cell<Option<(f32, f32)>> = const { Cell::new(None) };
}

fn room_mouse() -> Option<(f32, f32)> {
    MOUSE.get()
}

/// Uma miniatura; o lugar dela já fica guardado enquanto é desenhada.
fn shown(image: Option<Arc<RenderImage>>, side: f32) -> Div {
    div().size(px(side)).flex_none().children(image.map(|i| img(ImageSource::Render(i)).size(px(side))))
}

/// Forma, cor e acessório ao acaso.
fn shuffle(pet: &mut Pet) {
    let mut n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
    let mut pick = |list: &[(&str, &str)]| {
        n = n.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        list[(n >> 33) as usize % list.len()].0.to_string()
    };
    if pets::kind() != Kind::Pets {
        pet.color = pick(&pets::COLORS);
        if pets::kind() == Kind::Slimes {
            pet.slime = pick(&slimes::SHAPES);
        }
        return;
    }
    (pet.shape, pet.color, pet.item) = (pick(&pets::SHAPES), pick(&pets::COLORS), pick(&pets::ITEMS));
}

/// O fundo do app, na ordem da imagem (azul, verde, vermelho).
pub(crate) fn back_color(d: &Ds) -> [u8; 3] {
    let c: Rgba = d.surface.into();
    [c.b, c.g, c.r].map(|v| (v * 255.).round() as u8)
}

/// Tudo o que um quadro precisa, para ser desenhado fora da tela.
#[derive(Default)]
struct Scene {
    w: f32,
    h: f32,
    /// a linha do chão
    feet: f32,
    /// altura a mais no alto, sem luz
    roof: f32,
    /// onde a conversa termina, a partir do chão da sala (0: sem conversa)
    cut: f32,
    scale: f32,
    back: [u8; 3],
    /// pontos por unidade do maior bichinho
    z: f32,
    pets: Vec<(usize, Pose, f32, String)>,
    waves: Vec<Wave>,
    looks: Vec<Option<Arc<Cast>>>,
    busy: bool,
}

impl Scene {
    fn draw(self) -> Arc<RenderImage> {
        let k = self.scale;
        let mut c = Canvas::new((self.w * k).round() as u32, (self.h * k).round() as u32, Some(self.back));
        c.roof = self.roof * k;
        let light = |(i, p, glow, hex): &'_ (usize, Pose, f32, String)| {
            // respira devagar, cada uma no seu tempo
            let r = p.z * (2.5 + 0.9 * glow.min(1.)) * (1. + 0.04 * (p.t * 0.9 + *i as f32 * 1.7).sin());
            (p.x * k, (p.y - p.z * 1.25) * k, r * k, *glow, hex.clone())
        };
        let all: Vec<_> = self.pets.iter().map(light).collect();
        c.lights(&all.iter().map(|(x, y, r, strength, hex)| Light { x: *x, y: *y, r: *r, hex, strength: *strength }).collect::<Vec<_>>());
        // ancorado no centro, como os bichinhos: não anda quando a sala muda de largura
        let waves: Vec<_> = self.waves.iter().map(|w| Wave { x: w.x * k, y: w.y * k, ..*w }).collect();
        let up = ((self.feet - self.roof) * 0.92).max(1.);
        c.dots((self.w / 2. * k, self.feet * k), (self.w * 0.54 * k, up * k, (self.h - self.feet) * k), &waves, k);
        for (i, p, ..) in &self.pets {
            if let Some(Some(look)) = self.looks.get(*i) {
                c.show(look, &Pose { x: p.x * k, y: p.y * k, z: p.z * k, ..*p });
            }
        }
        if self.cut > 0. {
            let end = self.h - LOW - self.cut;
            c.veil((end - RAMP) * k, end * k);
        }
        c.image()
    }
}

#[cfg(test)]
mod tests {
    use super::{BIG, Body, Chat, Doing, Item, MOST, Now, Old, Saved, last_words, newcomer, read, seats};

    #[test]
    fn everyone_fits_on_the_stage() {
        for n in 1..=MOST {
            for (w, h) in [(400., 300.), (920., 560.), (2400., 1200.)] {
                let s = seats(w, h, n);
                assert!(s.x0 >= -0.1 && s.x0 + s.step * (n - 1) as f32 + s.w <= w + 0.1, "{n} {w} {s:?}");
            }
        }
    }

    #[test]
    fn a_strange_file_still_opens() {
        let s: Old = serde_json::from_str(r#"{"on":true,"pets":[{"agent":"x","shape":"y","color":"z","item":"w"}]}"#).unwrap();
        let mut p = s.pets[0].clone();
        p.check();
        assert_eq!((p.agent.as_str(), p.shape.as_str(), p.color.as_str(), p.item.as_str()), ("claude", "cloud", "ff6a13", "none"));
        assert_eq!(p.title(), "Claude");
    }

    #[test]
    fn the_motion_settles() {
        // mesmo com poucos quadros por segundo
        let mut b = Body::new(0);
        b.set(Doing::Talk, 0.);
        let mut now = Now { t: 0., dt: 0.05, i: 0, n: 5, live: Some(0), mouse: None, mic: None };
        for _ in 0..200 {
            now.t += now.dt;
            let p = b.step(&now);
            assert!((0.5..1.6).contains(&p.z) && (0.8..1.3).contains(&p.tall), "{p:?}");
        }
        assert!((b.z.0 - BIG).abs() < 0.01 && b.y.0.abs() < 0.5);
    }

    #[test]
    fn whoever_joins_looks_different() {
        let mut pets = vec![];
        for i in 0..MOST {
            let p = newcomer(&pets, "claude", &i.to_string());
            assert!(!pets.iter().any(|q: &super::Pet| q.color == p.color) && p.agent == "claude");
            pets.push(p);
        }
    }

    #[test]
    fn old_rooms_keep_only_who_had_a_chat() {
        let old = r#"{"last":"/a","rooms":{
            "/a":{"on":true,"pets":[
                {"agent":"claude","shape":"cloud","color":"ff6a13","item":"none","name":"Zé","chats":{"/a":"1"}},
                {"agent":"codex","shape":"square","color":"1a80ff","item":"none","chats":{}}]},
            "/b":{"on":false,"pets":[{"agent":"codex","shape":"square","color":"1a80ff","item":"none","chats":{"/b":"3"}}]},
            "/c":{"on":false,"pets":[]}}}"#;
        let dens = read(old.as_bytes());
        let seats = |d: &super::Den| (d.project.clone(), d.pets.iter().map(|p| p.chat.clone()).collect::<Vec<_>>());
        assert_eq!(dens.iter().map(seats).collect::<Vec<_>>(), [("/a".into(), vec!["1".into()]), ("/b".into(), vec!["3".into()])]);
        assert!(dens[0].id != dens[1].id && dens[0].pets[0].title() == "Zé");
        // o arquivo novo volta igual, e uma conversa repetida fica só na primeira sala
        let mut dens = dens;
        let twin = dens[0].pets[0].clone();
        dens[1].pets.push(twin);
        let again = read(&serde_json::to_vec(&Saved { rooms: dens.clone() }).unwrap());
        assert_eq!((again[0].id.as_str(), again[0].pets.len(), again[1].pets.len()), (dens[0].id.as_str(), 1, 1));
        // da 0.33 para trás, uma sala só para todas as pastas
        let one = r#"{"on":true,"last":"/a","pets":[{"agent":"claude","shape":"cloud","color":"ff6a13","item":"none","chats":{"/a":"1","/b":"2"}}]}"#;
        assert_eq!(read(one.as_bytes()).iter().map(seats).collect::<Vec<_>>(), [("/a".into(), vec!["1".into()]), ("/b".into(), vec!["2".into()])]);
    }

    #[test]
    fn says_the_last_thing_of_the_newest_answer() {
        let part = |k: &str, t: &str| (k.to_string(), t.to_string());
        let mut c = Chat::default();
        assert!(last_words(&c).is_none());
        c.items.push(Item::Turn { label: "".into(), parts: vec![part("md", "um"), part("tool", "x"), part("md", "dois"), part("tool", "y")], at: 0., took: 0. });
        assert_eq!(last_words(&c), Some((0, "dois")));
        c.items.push(Item::User { t: "oi".into(), at: 0., voice: false, files: vec![] });
        assert!(last_words(&c).is_none());
    }
}
