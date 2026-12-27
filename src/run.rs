//! Espera um programa que não tem terminal: responde aos canos dele e o encerra se demorar demais.
use std::io::{Read, Write};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// Quem o programa deixou para trás pode segurar o cano: não se espera por ele para sempre.
const REST: Duration = Duration::from_secs(2);

fn drain(mut from: impl Read + Send + 'static) -> Receiver<Vec<u8>> {
    let (send, all) = channel();
    std::thread::spawn(move || {
        let mut bytes = vec![];
        let _ = from.read_to_end(&mut bytes);
        let _ = send.send(bytes);
    });
    all
}

/// Roda `c` com `input` na entrada; `Err` se não abriu ou passou de `limit`.
pub fn finish(c: &mut Command, input: &str, limit: Duration) -> Result<Output, String> {
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let (Some(mut to), Some(out), Some(err)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
        return Err("it did not start".into());
    };
    // cada cano na sua linha de execução: cheios, travariam um ao outro
    let given = input.to_string();
    std::thread::spawn(move || to.write_all(given.as_bytes()));
    let (out, err) = (drain(out), drain(err));
    let begun = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if begun.elapsed() < limit => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("it took too long".into());
            }
        }
    };
    // um ssh que fica aberto segura este cano, e não é falha
    let stderr = err.recv_timeout(REST).unwrap_or_default();
    let stdout = out.recv_timeout(REST).map_err(|_| "its answer could not be read".to_string())?;
    Ok(Output { status, stdout, stderr })
}
