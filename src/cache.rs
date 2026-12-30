//! Cache de arquivos com limite por bytes e por quantidade, inclusive para falhas.
use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Ajustes da glibc, lidos só quando o programa começa. Não passam para os agentes (`pty::foreign`).
pub const GIVE_BACK: [&str; 2] = ["MALLOC_MMAP_THRESHOLD_", "MALLOC_TRIM_THRESHOLD_"];

/// Sem isto, a glibc guarda para o app a memória de cada imagem que ele já soltou (centenas de MB). Ela
/// só aceita o ajuste na partida, então o programa recomeça uma vez, no mesmo processo.
#[cfg(target_os = "linux")]
pub fn give_memory_back() {
    use std::os::unix::process::CommandExt;
    // já recomeçou, ou a pessoa escolheu os valores dela
    if GIVE_BACK.iter().any(|k| std::env::var_os(k).is_some()) {
        return;
    }
    let Ok(me) = std::env::current_exe() else { return };
    let e = std::process::Command::new(me).args(std::env::args_os().skip(1)).envs(GIVE_BACK.map(|k| (k, "1048576"))).exec();
    // só chega aqui se não deu: segue como antes
    eprintln!("could not set how memory is given back: {e}");
}

#[derive(Clone, Copy, PartialEq)]
pub struct Stamp(u64, u64, u64, i64, i64);

pub fn stamp(path: &Path) -> Option<Stamp> {
    let m = path.metadata().ok()?;
    Some(Stamp(m.dev(), m.ino(), m.len(), m.ctime(), m.ctime_nsec()))
}

struct Entry<T> {
    value: T,
    bytes: usize,
    used: u64,
}

pub struct Cache<T> {
    map: HashMap<PathBuf, Entry<T>>,
    bytes: usize,
    budget: usize,
    clock: u64,
}

impl<T> Cache<T> {
    pub fn new(budget: usize) -> Self {
        Self {
            map: HashMap::new(),
            bytes: 0,
            budget,
            clock: 0,
        }
    }

    pub fn get(&mut self, path: &Path) -> Option<&mut T> {
        let entry = self.map.get_mut(path)?;
        self.clock += 1;
        entry.used = self.clock;
        Some(&mut entry.value)
    }

    pub fn retain(&mut self, keep: impl Fn(&Path) -> bool) {
        self.map.retain(|path, entry| {
            let alive = keep(path);
            if !alive {
                self.bytes -= entry.bytes;
            }
            alive
        });
    }

    pub fn put(&mut self, path: PathBuf, value: T, bytes: usize) {
        if let Some(old) = self.map.remove(&path) {
            self.bytes -= old.bytes;
        }
        if bytes > self.budget {
            return;
        }
        while self.bytes + bytes > self.budget || self.map.len() >= 2048 {
            let Some(key) = self
                .map
                .iter()
                .min_by_key(|(_, v)| v.used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.bytes -= self.map.remove(&key).unwrap().bytes;
        }
        self.clock += 1;
        self.bytes += bytes;
        self.map.insert(
            path,
            Entry {
                value,
                bytes,
                used: self.clock,
            },
        );
    }
}

#[cfg(test)]
pub(crate) fn memory() -> String {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .filter(|l| l.starts_with("VmRSS:") || l.starts_with("VmHWM:"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn budget_evicts_the_coldest_entry_and_releases_closed_drafts() {
        let mut cache = Cache::new(32 * 1024 * 1024);
        for i in 0..1000 {
            let file = PathBuf::from(i.to_string());
            cache.put(file, vec![42u8; 64 * 1024], 64 * 1024);
            if i >= 5 {
                assert!(cache.get(Path::new("5")).is_some());
            }
            assert!(cache.bytes <= cache.budget);
        }
        assert_eq!(cache.bytes, cache.budget);
        assert!(cache.get(Path::new("6")).is_none());
        cache.retain(|_| false);
        assert_eq!(cache.bytes, 0);
    }

    #[test]
    #[ignore = "mil miniaturas em disco"]
    fn measure_thumbnails() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = crate::picture::png(&image::DynamicImage::new_rgba8(192, 192)).unwrap();
        let mut cache = Cache::new(32 * 1024 * 1024);
        eprintln!("before {}", super::memory());
        for i in 0..1000 {
            let path = dir.path().join(format!("{i}.png"));
            std::fs::write(&path, &bytes).unwrap();
            let png = crate::picture::thumbnail_at(&path, 192).unwrap();
            let cost = png.len() + 4 * 192 * 192;
            cache.put(
                path,
                gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, png),
                cost,
            );
            assert!(cache.bytes <= cache.budget);
        }
        eprintln!(
            "{} images, {} bytes, {}",
            cache.map.len(),
            cache.bytes,
            super::memory()
        );
        cache.retain(|_| false);
        assert_eq!(cache.bytes, 0);
        eprintln!("after {}", super::memory());
    }
}
