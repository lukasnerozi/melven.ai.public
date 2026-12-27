//! As telas sem nada ainda: um bichinho cinza, cada vez numa situação, o título e uma frase.
//! Os desenhos são gerados fora deste repositório.
use crate::ds::Ds;
use gpui_kit::component::StyledExt;
use gpui_kit::*;
use std::sync::{Arc, LazyLock};

#[derive(Clone, Copy)]
pub enum Art {
    /// dormindo na linha dos commits: não há nada para enviar
    Nap,
    /// olhando uma linha de commits que ainda não existe
    Git,
    /// numa caixa aberta
    Workspaces,
    /// dentro de uma pasta
    Projects,
    /// três lugares vagos
    Room,
    /// com uma lupa
    Files,
    /// em cima do globo
    Web,
}

macro_rules! art {
    ($($name:literal),*) => {
        // claro e escuro; a mesma imagem sempre, para ser desenhada uma vez só
        LazyLock::new(|| [$([
            Arc::new(Image::from_bytes(ImageFormat::Svg, include_bytes!(concat!("../assets/empty/", $name, "-light.svg")).to_vec())),
            Arc::new(Image::from_bytes(ImageFormat::Svg, include_bytes!(concat!("../assets/empty/", $name, "-dark.svg")).to_vec())),
        ]),*])
    };
}

/// Na ordem de `Art`.
static MADE: LazyLock<[[Arc<Image>; 2]; 7]> = art!("nap", "git", "workspaces", "projects", "room", "files", "web");

/// Só o desenho, desta largura.
pub fn drawing(art: Art, width: f32, d: &Ds) -> Img {
    img(MADE[art as usize][d.dark as usize].clone()).w(px(width)).h(px(width * 0.75)).flex_none()
}

/// Ocupa o espaço livre; quem usa põe o botão embaixo. `page` é a tela inteira, e não um painel.
pub fn empty(art: Art, title: &'static str, text: &'static str, page: bool, d: &Ds) -> Div {
    let (big, tall, small, line) = if page { (20., 28., 14., 20.) } else { (16., 24., 13., 20.) };
    div()
        .v_flex()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .items_center()
        .justify_center()
        .px(px(24.))
        .pb(px(32.))
        .child(drawing(art, 200., d).mb(px(20.)))
        .child(div().flex_none().text_size(px(big)).line_height(px(tall)).text_color(d.text_strong).child(title))
        .child(
            div()
                .flex_none()
                .mt(px(4.))
                .max_w(px(if page { 300. } else { 260. }))
                .text_center()
                .text_size(px(small))
                .line_height(px(line))
                .text_color(d.text_secondary)
                .child(text),
        )
}

