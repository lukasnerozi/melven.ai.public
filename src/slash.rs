//! Comandos com "/" no composer, como no terminal dos agentes.
//! Os do app rodam aqui; os do agente (comandos e skills do Claude) vão como prompt.
use crate::ds::{ds, icon};
use crate::{Popup, MelvenApp};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone)]
pub struct Cmd {
    pub name: String,
    pub desc: String,
    /// `true`: o app executa; `false`: vai para o agente como prompt
    pub local: bool,
}

const APP: &[(&str, &str)] = &[
    ("new", "Start a new chat"),
    ("model", "Choose the model"),
    ("agent", "Choose another agent (before the first message)"),
    ("usage", "Show context and plan usage"),
    ("stop", "Stop the answer"),
    ("settings", "Open settings"),
    ("workspaces", "Go to all workspaces"),
];

/// Os do app primeiro, depois a voz e a lista do próprio agente.
fn commands(agent: &str, own: &[(String, String)]) -> Vec<Cmd> {
    let mut list: Vec<Cmd> =
        APP.iter().map(|(n, d)| Cmd { name: n.to_string(), desc: d.to_string(), local: true }).collect();
    let voice = match agent {
        "claude" => "voice call",
        "gemini" => "voice live",
        _ => "voice",
    };
    if !["ollama", "opencode"].contains(&agent) {
        list.push(Cmd { name: voice.into(), desc: format!("Talk to {}", crate::ds::agent_name(agent)), local: false });
    }
    // sair e limpar são do app: fechar o chat ou abrir outro
    let skip = |n: &str| matches!(n, "clear" | "exit" | "quit" | "voice") || APP.iter().any(|(a, _)| *a == n);
    let mut own: Vec<Cmd> = own
        .iter()
        .filter(|(n, _)| !skip(n))
        .map(|(n, d)| Cmd { name: n.clone(), desc: d.clone(), local: false })
        .collect();
    own.sort_by(|a, b| a.name.cmp(&b.name));
    list.extend(own);
    list
}

fn cache() -> PathBuf {
    crate::store::data_dir().join("commands.json")
}

/// Listas lidas da última vez, por "agente pasta".
pub fn saved() -> HashMap<String, Vec<(String, String)>> {
    std::fs::read(cache()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

impl MelvenApp {
    /// Lê em segundo plano a lista "/" do agente nesta pasta, uma vez por abertura do app.
    pub fn load_commands(&mut self, agent: &str, cwd: &str, cx: &mut Context<Self>) {
        let key = format!("{agent} {cwd}");
        if !self.commands_read.insert(key.clone()) {
            return;
        }
        let (agent, cwd) = (agent.to_string(), cwd.to_string());
        let task = cx.background_spawn(async move { crate::term::commands(&agent, &cwd) });
        cx.spawn(async move |this, cx| {
            let list = task.await;
            let _ = this.update(cx, |me, cx| match list {
                Some(list) => {
                    me.commands.insert(key, list);
                    if let Ok(data) = serde_json::to_vec(&me.commands) {
                        let _ = crate::store::replace(&cache(), &data);
                    }
                    cx.notify();
                }
                // tenta de novo no próximo terminal
                None => {
                    me.commands_read.remove(&key);
                }
            });
        })
        .detach();
    }

    /// O que está digitado é um "/comando" sendo escrito (sem espaço ainda)?
    pub fn slash_query(&self, cx: &App) -> Option<String> {
        let v = self.input.read(cx).value().to_string();
        let q = v.strip_prefix('/')?;
        (!q.contains(char::is_whitespace)).then(|| q.to_lowercase())
    }

    /// A lista do agente do chat; numa pasta nova, usa a de outra pasta até a dela chegar.
    fn own_commands(&self, chat: &crate::store::Chat) -> &[(String, String)] {
        let start = format!("{} ", chat.agent);
        self.commands
            .get(&format!("{start}{}", chat.cwd))
            .or_else(|| self.commands.iter().find(|(k, _)| k.starts_with(&start)).map(|(_, l)| l))
            .map_or(&[], |l| l)
    }

    /// Digitando um "/" e a lista do agente ainda não chegou.
    pub fn slash_loading(&self, cx: &App) -> bool {
        self.slash_query(cx).is_some()
            && self
                .current
                .as_deref()
                .and_then(|id| self.store.get(id))
                .is_some_and(|c| c.agent != "ollama" && self.own_commands(c).is_empty())
    }

    /// Comandos que combinam com o que foi digitado.
    pub fn slash_matches(&self, cx: &App) -> Vec<Cmd> {
        let Some(q) = self.slash_query(cx) else { return vec![] };
        let Some(chat) = self.current.as_deref().and_then(|id| self.store.get(id)) else {
            return vec![];
        };
        let own = self.own_commands(chat);
        let mut list: Vec<Cmd> = commands(&chat.agent, own)
            .into_iter()
            .filter(|c| c.name.contains(&q))
            .collect();
        // quem começa com o texto vem primeiro
        list.sort_by_key(|c| !c.name.starts_with(&q));
        list
    }

    /// Roda um comando do app. Devolve `false` se não for do app.
    pub fn run_slash(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !APP.iter().any(|(n, _)| *n == name) && !matches!(name, "clear" | "workspace" | "ws") {
            return false;
        }
        self.input.update(cx, |s, cx| s.set_value("", window, cx));
        self.slash_sel = 0;
        let chat = self.current.as_deref().and_then(|id| self.store.get(id)).cloned();
        match name {
            "new" | "clear" => {
                if let Some(c) = chat {
                    self.new_chat(&c.cwd, window, cx);
                }
            }
            "model" => {
                if let Some(c) = chat {
                    self.open_models(c.agent, cx);
                }
            }
            "agent" => {
                if let Some(id) = self.current.clone()
                    && let Some(c) = self.store.get_mut(&id)
                    && c.empty()
                {
                    c.picked = false;
                }
            }
            "usage" => self.popup = Popup::Usage,
            "stop" => self.stop(cx),
            "settings" => self.open_settings(0, cx),
            _ => self.show_projects(window, cx),
        }
        cx.notify();
        true
    }

    /// Escolhe o comando destacado: os do app rodam, os do agente completam o texto.
    pub fn pick_slash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.slash_matches(cx);
        let Some(cmd) = list.get(self.slash_sel.min(list.len().saturating_sub(1))).cloned() else {
            return;
        };
        if cmd.local {
            self.run_slash(&cmd.name, window, cx);
        } else {
            let text = format!("/{} ", cmd.name);
            self.input.update(cx, |s, cx| {
                s.set_value(text, window, cx);
                s.focus(window, cx);
            });
            self.slash_sel = 0;
            cx.notify();
        }
    }

    /// Setas, Tab, Enter e Esc enquanto a lista de comandos está aberta.
    pub fn slash_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let n = self.slash_matches(cx).len();
        if n == 0 {
            return false;
        }
        match key {
            "up" => self.slash_sel = (self.slash_sel + n - 1) % n,
            "down" => self.slash_sel = (self.slash_sel + 1) % n,
            "tab" | "enter" => self.pick_slash(window, cx),
            "escape" => self.input.update(cx, |s, cx| s.set_value("", window, cx)),
            _ => return false,
        }
        cx.notify();
        true
    }

    /// A lista acima do composer.
    pub fn render_slash(&self, t: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = self.slash_matches(cx);
        let loading = self.slash_loading(cx);
        if list.is_empty() && !loading {
            return None;
        }
        let d = ds(cx);
        let sel = self.slash_sel.min(list.len().saturating_sub(1));
        let hover = d.hover;
        let mut items = div().id("slash-list").v_flex().max_h(px(288.)).overflow_y_scroll();
        for (i, c) in list.into_iter().enumerate() {
            items = items.child(
                div()
                    .id(("slash", i))
                    .h_flex()
                    .items_center()
                    .gap(px(12.))
                    .h(px(32.))
                    .px(px(8.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(i == sel, |s| s.bg(hover))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.slash_sel = i;
                        this.pick_slash(window, cx);
                    }))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(14.))
                            .text_color(d.text_primary)
                            .child(format!("/{}", c.name)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(d.text_secondary)
                            .child(c.desc),
                    )
                    .when(!c.local, |s| s.child(icon("terminal", 14., d.icon_default))),
            );
        }
        if loading {
            items = items.child(
                div().px(px(8.)).py(px(8.)).text_size(px(12.)).text_color(d.text_secondary).child("Loading the agent's commands…"),
            );
        }
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(relative(1.))
                .pb(px(8. - 4. * (1. - t)))
                .opacity(t)
                .child(
                    div()
                        .p(px(6.))
                        .rounded(px(14.))
                        .bg(d.surface_raised)
                        .shadow(d.shadow_menu())
                        .occlude()
                        .child(items),
                )
                .into_any_element(),
        )
    }
}
