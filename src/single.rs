//! Um Melven só por pasta de dados: dois gravariam as mesmas conversas, e o último apagaria as do outro.
//! Abrir de novo mostra a janela que já existe, na pasta pedida.
use std::fs::{File, TryLockError};
use std::io::{self, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::time::{Duration, Instant};

const LOCK: &str = "app.lock";
const DOOR: &str = "app.sock";
/// O primeiro pode ainda estar abrindo.
const PATIENCE: Duration = Duration::from_secs(3);

/// Quem abriu primeiro. A trava vale até o processo terminar, mesmo que ele seja derrubado.
pub struct First {
    pub lock: File,
    /// a pasta pedida por quem tentou abrir outro; vazia se não pediu nenhuma
    pub asked: smol::channel::Receiver<String>,
}

/// `None` se já há um aberto: ele recebe o pedido, e este deve terminar.
pub fn enter(dir: &Path, folder: Option<&str>) -> io::Result<Option<First>> {
    std::fs::create_dir_all(dir)?;
    let lock = File::options().create(true).truncate(false).write(true).open(dir.join(LOCK))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return knock(&dir.join(DOOR), folder.unwrap_or_default()).map(|()| None),
        Err(TryLockError::Error(e)) => return Err(e),
    }
    let (send, asked) = smol::channel::unbounded();
    let door = dir.join(DOOR);
    // com a trava na mão, um soquete que já está aqui é de um Melven que caiu
    let _ = std::fs::remove_file(&door);
    match UnixListener::bind(&door) {
        Ok(listener) => {
            std::thread::spawn(move || {
                for mut stream in listener.incoming().flatten() {
                    let mut folder = String::new();
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                    if (&mut stream).take(8192).read_to_string(&mut folder).is_ok() && send.send_blocking(folder).is_err() {
                        return;
                    }
                }
            });
        }
        // a trava já protege as conversas: sem isto, só não dá para chamar esta janela
        Err(e) => eprintln!("could not listen for other windows: {e}"),
    }
    Ok(Some(First { lock, asked }))
}

fn knock(door: &Path, folder: &str) -> io::Result<()> {
    let start = Instant::now();
    loop {
        match UnixStream::connect(door) {
            Ok(mut stream) => return stream.write_all(folder.as_bytes()),
            Err(e) if start.elapsed() > PATIENCE => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DOOR, enter};

    #[test]
    fn the_second_calls_the_first_and_leaves() {
        let tmp = tempfile::tempdir().unwrap();
        // sobrou de um que caiu
        std::fs::write(tmp.path().join(DOOR), "").unwrap();
        let first = enter(tmp.path(), None).unwrap().unwrap();
        assert!(enter(tmp.path(), Some("/a/projeto")).unwrap().is_none());
        assert!(enter(tmp.path(), None).unwrap().is_none());
        assert_eq!(first.asked.recv_blocking().unwrap(), "/a/projeto");
        assert_eq!(first.asked.recv_blocking().unwrap(), "");
        drop(first);
        // outro teste pode estar abrindo um programa, que segura uma cópia da trava por um instante
        let start = std::time::Instant::now();
        let free = || std::fs::File::open(tmp.path().join(super::LOCK)).unwrap().try_lock().is_ok();
        while !free() {
            assert!(start.elapsed().as_secs() < 5, "a trava não foi solta");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(tmp.path().join(DOOR).exists());
    }
}
