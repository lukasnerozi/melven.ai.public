//! Ícone colorido de cada tipo de arquivo e pasta: o Material Icon Theme ou o Symbols (MIT, em `assets/filetypes/`).
use gpui_kit::prelude::*;
use gpui_kit::*;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

type Names = HashMap<String, String>;

/// Os desenhos claros demais têm outro para o tema claro.
#[derive(Deserialize)]
struct Table {
    ext: Names,
    names: Names,
    folders: Names,
    open: Names,
}

#[derive(Deserialize)]
struct Icons {
    /// arquivo, pasta fechada e pasta aberta sem desenho próprio
    base: [String; 3],
    #[serde(flatten)]
    dark: Table,
    light: Table,
    svg: Names,
}

/// Os pacotes que a pessoa pode escolher em Settings > Appearance.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Pack {
    Material,
    Symbols,
}

pub const PACKS: [Pack; 2] = [Pack::Material, Pack::Symbols];

static MATERIAL: LazyLock<Icons> = LazyLock::new(|| read(include_str!("../assets/filetypes/material/icons.json")));
static SYMBOLS: LazyLock<Icons> = LazyLock::new(|| read(include_str!("../assets/filetypes/symbols/icons.json")));

fn read(text: &str) -> Icons {
    serde_json::from_str(text).expect("a tabela de ícones vai junto com o app")
}

impl Pack {
    pub fn name(self) -> &'static str {
        match self {
            Pack::Material => "Material",
            Pack::Symbols => "Symbols",
        }
    }

    fn icons(self) -> &'static Icons {
        match self {
            Pack::Material => &MATERIAL,
            Pack::Symbols => &SYMBOLS,
        }
    }
}

static CHOSEN: AtomicUsize = AtomicUsize::new(0);

pub fn pack() -> Pack {
    PACKS[CHOSEN.load(Ordering::Relaxed) % PACKS.len()]
}

pub fn choose(pack: Pack) {
    CHOSEN.store(PACKS.iter().position(|p| *p == pack).unwrap_or(0), Ordering::Relaxed);
}

/// A escolha guardada; um nome desconhecido fica com o primeiro pacote.
pub fn choose_named(name: &str) {
    choose(PACKS.into_iter().find(|p| p.name() == name).unwrap_or(PACKS[0]));
}

/// O nome do desenho, do mais específico para o mais geral.
fn find(icons: &'static Icons, path: &str, dir: bool, open: bool, dark: bool) -> &'static str {
    let path = path.trim_end_matches('/').to_lowercase();
    let name = path.rsplit('/').next().unwrap_or(&path);
    // alguns nomes só valem dentro de uma pasta, como `.github/workflows`
    let two = path.rmatch_indices('/').nth(1).map_or(path.as_str(), |(i, _)| &path[i + 1..]);
    let look = |t: &'static Table| -> Option<&'static str> {
        let whole = if !dir { &t.names } else if open { &t.open } else { &t.folders };
        whole.get(two).or_else(|| whole.get(name)).map(String::as_str)
    };
    // `a.test.ts` tenta `test.ts` e depois `ts`
    let ext = |t: &'static Table| -> Option<&'static str> {
        name.match_indices('.').find_map(|(i, _)| t.ext.get(&name[i + 1..])).map(String::as_str)
    };
    let light = || (!dark).then_some(&icons.light);
    light()
        .and_then(look)
        .or_else(|| look(&icons.dark))
        .or_else(|| light().filter(|_| !dir).and_then(ext))
        .or_else(|| ext(&icons.dark).filter(|_| !dir))
        .unwrap_or(&icons.base[if !dir { 0 } else { 1 + open as usize }])
}

pub fn icon(path: &str, dir: bool, open: bool, dark: bool) -> Img {
    icon_of(pack(), path, dir, open, dark)
}

pub fn icon_of(pack: Pack, path: &str, dir: bool, open: bool, dark: bool) -> Img {
    // a mesma imagem sempre, para ser desenhada uma vez só
    type Made = HashMap<(Pack, &'static str), Arc<Image>>;
    static MADE: LazyLock<Mutex<Made>> = LazyLock::new(Default::default);
    let name = find(pack.icons(), path, dir, open, dark);
    let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    let image = made.entry((pack, name)).or_insert_with(|| {
        let svg = pack.icons().svg.get(name).map(|s| s.as_bytes().to_vec()).unwrap_or_default();
        Arc::new(Image::from_bytes(ImageFormat::Svg, svg))
    });
    img(image.clone()).size(px(16.)).flex_none()
}

#[cfg(test)]
mod tests {
    use super::{PACKS, Pack, choose_named, find, pack};

    #[test]
    fn finds_the_icon_of_each_file() {
        let file = |p| find(Pack::Material.icons(), p, false, false, true);
        assert_eq!(file("a/index.HTML"), "html");
        assert_eq!(file("a.php"), "php");
        assert_eq!(file("a.js"), "javascript");
        assert_eq!(file("logo.min.svg"), "svg");
        assert_eq!(file("a.test.ts"), "test-ts");
        assert_eq!(file("package.json"), "nodejs");
        assert_eq!(file("sem tipo"), "file");
        assert_eq!(file("a."), "file");
        assert_eq!(find(Pack::Material.icons(), "x/src/", true, false, true), "folder-src");
        assert_eq!(find(Pack::Material.icons(), "src", true, true, true), "folder-src-open");
        assert_eq!(find(Pack::Material.icons(), "qualquer.html", true, true, true), "folder-open");
    }

    #[test]
    fn every_name_has_a_drawing() {
        for pack in PACKS {
            let i = pack.icons();
            for t in [&i.dark, &i.light] {
                for name in [&t.ext, &t.names, &t.folders, &t.open].into_iter().flat_map(|m| m.values()) {
                    assert!(i.svg.contains_key(name), "{name}");
                }
            }
            assert!(i.base.iter().all(|name| i.svg.contains_key(name)));
            // os tipos mais comuns têm desenho próprio
            for ext in "html css js ts jsx tsx php svg json rs py md png toml yml sql go java".split(' ') {
                assert_ne!(find(i, &format!("a.{ext}"), false, false, true), i.base[0], "{} {ext}", pack.name());
            }
        }
    }

    #[test]
    fn remembers_the_chosen_pack() {
        choose_named("Symbols");
        assert_eq!(pack(), Pack::Symbols);
        choose_named("outro");
        assert_eq!(pack(), Pack::Material);
    }
}
