//! Imagem do projeto: a arte sorteada ou uma cópia pequena de um arquivo do usuário.
use crate::store::Project;
use gpui_kit::{Image, ImageSource, Img, Styled, img};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, imageops::FilterType};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};

/// Lado da cópia guardada, em pixels (a maior exibição é de 72, com folga para telas densas).
const SIDE: u32 = 192;

/// Lê a imagem e endireita fotos de celular.
pub fn open(path: &Path) -> image::ImageResult<DynamicImage> {
    decode(std::io::BufReader::new(std::fs::File::open(path)?))
}

pub fn decode(data: impl std::io::BufRead + std::io::Seek) -> image::ImageResult<DynamicImage> {
    let mut decoder = ImageReader::new(data).with_guessed_format()?.into_decoder()?;
    let turn = decoder.orientation()?;
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(turn);
    Ok(picture)
}

pub fn png(picture: &DynamicImage) -> image::ImageResult<Vec<u8>> {
    let mut out = std::io::Cursor::new(vec![]);
    picture.to_rgba8().write_to(&mut out, ImageFormat::Png)?;
    Ok(out.into_inner())
}

/// Corta o centro em quadrado e devolve um PNG pequeno.
pub fn thumbnail(path: &Path) -> Result<Vec<u8>, String> {
    thumbnail_at(path, SIDE)
}

pub fn thumbnail_at(path: &Path, side: u32) -> Result<Vec<u8>, String> {
    open(path)
        .and_then(|p| png(&p.resize_to_fill(side, side, FilterType::Triangle)))
        .map_err(|_| "Couldn't open this file as an image. Try PNG, JPG or WebP.".into())
}

/// Imagem redonda do projeto; sem imagem própria (ou se a cópia sumiu), a arte sorteada dele.
pub fn project(p: &Project, size: f32) -> Img {
    saved(p.image.as_deref(), p.art(), size)
}

pub fn saved(file: Option<&str>, art: u32, size: f32) -> Img {
    match file.and_then(picture) {
        Some(own) => round(img(own), size),
        None => round(img(ImageSource::Render(crate::workspaces::cover::round(art))), size),
    }
}

/// Lida uma vez por arquivo. Vai da memória, como as do app: pelo caminho do arquivo,
/// a primeira tela ficava sem nenhuma imagem.
fn picture(file: &str) -> Option<Arc<Image>> {
    static READY: LazyLock<Mutex<HashMap<String, Option<Arc<Image>>>>> = LazyLock::new(Default::default);
    let mut ready = READY.lock().unwrap_or_else(|e| e.into_inner());
    ready
        .entry(file.into())
        .or_insert_with(|| {
            let bytes = std::fs::read(crate::store::images_dir().join(file)).ok()?;
            Some(Arc::new(Image::from_bytes(gpui_kit::ImageFormat::Png, bytes)))
        })
        .clone()
}

pub fn round(el: Img, size: f32) -> Img {
    el.flex_none().size(gpui_kit::px(size)).rounded_full()
}

#[cfg(test)]
mod tests {
    use super::{SIDE, thumbnail};

    #[test]
    fn crops_the_middle_and_refuses_other_files() {
        let tmp = tempfile::tempdir().unwrap();
        // vermelho nas pontas, azul no meio
        let wide = image::RgbImage::from_fn(900, 300, |x, _| {
            image::Rgb(if (300..600).contains(&x) { [0, 0, 255] } else { [255, 0, 0] })
        });
        for name in ["a.png", "a.jpg", "a.webp"] {
            let file = tmp.path().join(name);
            wide.save(&file).unwrap();
            let small = image::load_from_memory(&thumbnail(&file).unwrap()).unwrap().to_rgb8();
            assert_eq!(small.dimensions(), (SIDE, SIDE));
            for x in [8, SIDE / 2, SIDE - 8] {
                let p = small.get_pixel(x, SIDE / 2);
                assert!(p[2] > 200 && p[0] < 50, "{name} {x} {p:?}");
            }
        }
        let text = tmp.path().join("b.png");
        std::fs::write(&text, "não é imagem").unwrap();
        assert!(thumbnail(&text).is_err());
        assert!(thumbnail(&tmp.path().join("sumiu.png")).is_err());
    }
}
