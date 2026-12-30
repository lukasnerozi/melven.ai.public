//! Durante a sessão, os textos novos vão para o fim do diário. Só a troca
//! atômica do índice os torna visíveis. O arquivo clássico é consolidado ao sair.
use super::{Chat, Store, write_json};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, mpsc};

const BASE: &str = "chats.json";
const CACHE: &str = "chats.index-v1";
const LOG: &str = "chats.log-v1";
const PENDING: &str = "chats.pending-v1";

type Stamp = (u64, u64, i64, i64);
fn stamp(f: &File) -> io::Result<Stamp> {
    let m = f.metadata()?;
    Ok((m.ino(), m.len(), m.mtime(), m.mtime_nsec()))
}

#[derive(Clone, Copy, Serialize, Deserialize, Debug)]
struct Span {
    log: bool,
    start: u64,
    len: u64,
}

#[derive(Serialize, Deserialize, Clone)]
struct Row {
    head: Chat,
    span: Span,
    empty: bool,
}

#[derive(Serialize, Deserialize)]
struct Index {
    base: Option<Stamp>,
    rows: Vec<Row>,
}

#[derive(Debug)]
pub(crate) struct Source {
    file: Arc<File>,
    span: Span,
    pub(super) empty: bool,
    loaded: OnceLock<Chat>,
    reported: OnceLock<()>,
    errors: smol::channel::Sender<String>,
}

fn read(file: &File, span: Span) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; usize::try_from(span.len).map_err(io::Error::other)?];
    file.read_exact_at(&mut bytes, span.start)?;
    Ok(bytes)
}

impl Source {
    pub(super) fn unload(&mut self) {
        self.loaded.take();
    }

    pub(super) fn get(&self, id: &str) -> Option<&Chat> {
        if let Some(c) = self.loaded.get() {
            return Some(c);
        }
        let parsed =
            read(&self.file, self.span).and_then(|b| Ok(serde_json::from_slice::<Chat>(&b)?));
        match parsed {
            Ok(mut c) if c.id == id || c.id.is_empty() => {
                c.id = id.to_owned();
                let _ = self.loaded.set(c);
                self.loaded.get()
            }
            result => {
                let reason = result
                    .err()
                    .map_or_else(|| "wrong chat ID".into(), |e| e.to_string());
                self.reported.get_or_init(|| {
                    let _ = self
                        .errors
                        .try_send(format!("Couldn't open chat {id}. {reason}"));
                });
                None
            }
        }
    }
}

fn row(mut chat: Chat, span: Span) -> Row {
    let empty = chat.items.is_empty();
    chat.items = Default::default();
    chat.history = Default::default();
    chat.source = None;
    Row {
        head: chat,
        span,
        empty,
    }
}

// Cada objeto é validado separadamente na primeira leitura do formato antigo.
// Um índice descartável evita reler o histórico nas próximas inicializações.
struct Input<'a> {
    file: &'a File,
    end: u64,
    offset: u64,
    pos: usize,
    buf: Vec<u8>,
}

impl Input<'_> {
    // Conserva apenas o objeto incompleto entre blocos. Se uma conversa for
    // maior que o bloco, dobra a janela para não repetir trabalho quadrático.
    fn more(&mut self) -> io::Result<bool> {
        let at = self.offset + self.buf.len() as u64;
        if at == self.end {
            return Ok(false);
        }
        self.buf.drain(..self.pos);
        self.offset += self.pos as u64;
        self.pos = 0;
        let old = self.buf.len();
        let count = (self.end - at).min(old.max(256 * 1024) as u64) as usize;
        self.buf.resize(old + count, 0);
        self.file.read_exact_at(&mut self.buf[old..], at)?;
        Ok(true)
    }

    fn peek(&mut self) -> io::Result<Option<u8>> {
        loop {
            match self.buf.get(self.pos).copied() {
                Some(b' ' | b'\r' | b'\n' | b'\t') => self.pos += 1,
                None if self.more()? => continue,
                next => return Ok(next),
            }
        }
    }

    fn take(&mut self, token: u8) -> io::Result<()> {
        if self.peek()? != Some(token) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid chats.json array",
            ));
        }
        self.pos += 1;
        Ok(())
    }

    fn chat(&mut self) -> io::Result<Row> {
        if self.peek()? != Some(b'{') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Expected a chat object",
            ));
        }
        loop {
            let mut stream =
                serde_json::Deserializer::from_slice(&self.buf[self.pos..]).into_iter::<Chat>();
            match stream.next().unwrap() {
                Ok(chat) => {
                    let start = self.offset + self.pos as u64;
                    let len = stream.byte_offset() as u64;
                    self.pos += len as usize;
                    return Ok(row(
                        chat,
                        Span {
                            log: false,
                            start,
                            len,
                        },
                    ));
                }
                Err(e) if e.is_eof() && self.more()? => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }
}

fn scan(file: &File) -> io::Result<Index> {
    let base = stamp(file)?;
    let mut input = Input {
        file,
        end: base.1,
        offset: 0,
        pos: 0,
        buf: Vec::new(),
    };
    let mut rows = Vec::new();
    input.take(b'[')?;
    while input.peek()? != Some(b']') {
        if !rows.is_empty() {
            input.take(b',')?;
        }
        let mut entry = input.chat()?;
        // As exportações antigas podem vir sem o campo id.
        if entry.head.id.is_empty() {
            entry.head.id = format!("legacy-{:x}", entry.span.start);
        }
        rows.push(entry);
    }
    input.take(b']')?;
    if input.peek()?.is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Trailing data in chats.json",
        ));
    }
    Ok(Index {
        base: Some(base),
        rows,
    })
}

fn optional(path: &Path) -> io::Result<Option<File>> {
    match File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        result => result.map(Some),
    }
}

struct Disk {
    dir: PathBuf,
    base: Option<Arc<File>>,
    stamp: Option<Stamp>,
    rows: HashMap<String, Row>,
    order: Vec<String>,
    pending: bool,
}

impl Disk {
    fn open(dir: &Path, errors: smol::channel::Sender<String>) -> io::Result<(Self, Vec<Chat>)> {
        let base = optional(&dir.join(BASE))?.map(Arc::new);
        let current = base.as_deref().map(stamp).transpose()?;
        let cache = fs::read(dir.join(CACHE))
            .ok()
            .and_then(|b| serde_json::from_slice::<Index>(&b).ok())
            .filter(|idx| {
                idx.base == current && current.is_some() && idx.rows.iter().all(|r| !r.span.log)
            });
        let pending = optional(&dir.join(PENDING))?
            .map(|f| serde_json::from_reader::<_, Index>(std::io::BufReader::new(f)))
            .transpose()?;
        let (index, pending) = match (pending, cache) {
            (Some(i), _) if i.base == current => (i, true),
            // A consolidação terminou e o processo parou antes de retirar o diário.
            (_, Some(i)) => (i, false),
            (Some(_), None) => {
                return Err(io::Error::other(
                    "chats.json changed with pending updates. Preserve all chats.* files for recovery.",
                ));
            }
            (None, None) => match &base {
                Some(file) => {
                    let index = scan(file)?;
                    let _ = write_json(&dir.join(CACHE), &index);
                    (index, false)
                }
                None => (
                    Index {
                        base: None,
                        rows: vec![],
                    },
                    false,
                ),
            },
        };
        let log = if pending {
            optional(&dir.join(LOG))?.map(Arc::new)
        } else {
            None
        };
        let log_len = log
            .as_ref()
            .map(|f| f.metadata().map(|m| m.len()))
            .transpose()?
            .unwrap_or(0);
        let mut disk = Disk {
            dir: dir.into(),
            base,
            stamp: current,
            rows: HashMap::new(),
            order: vec![],
            pending,
        };
        let mut chats = Vec::with_capacity(index.rows.len());
        for entry in index.rows {
            let span = entry.span;
            let (file, size) = if span.log {
                (&log, log_len)
            } else {
                (&disk.base, current.map_or(0, |s| s.1))
            };
            let file = file
                .as_ref()
                .ok_or_else(|| io::Error::other("Missing chat data"))?;
            if span.len == 0
                || span
                    .start
                    .checked_add(span.len)
                    .is_none_or(|end| end > size)
            {
                return Err(io::Error::other("Incomplete chat data"));
            }
            let mut head = entry.head.clone();
            head.source = Some(Arc::new(Source {
                file: file.clone(),
                span,
                empty: entry.empty,
                loaded: OnceLock::new(),
                reported: OnceLock::new(),
                errors: errors.clone(),
            }));
            if disk.rows.insert(head.id.clone(), entry).is_some() {
                return Err(io::Error::other("Duplicate chat ID in chats.json"));
            }
            disk.order.push(head.id.clone());
            chats.push(head);
        }
        Ok((disk, chats))
    }

    fn save(&mut self, changes: &Batch) -> io::Result<()> {
        let mut next = HashMap::new();
        if !changes.edits.is_empty() {
            let file = File::options()
                .append(true)
                .create(true)
                .mode(0o600)
                .open(self.dir.join(LOG))?;
            let mut start = file.metadata()?.len();
            let mut out = BufWriter::with_capacity(65536, file);
            for chat in changes.edits.values() {
                let bytes = serde_json::to_vec(chat)?;
                let len = bytes.len() as u64;
                out.write_all(&bytes)?;
                next.insert(
                    chat.id.clone(),
                    row(
                        chat.clone(),
                        Span {
                            log: true,
                            start,
                            len,
                        },
                    ),
                );
                start += len;
            }
            out.flush()?;
        }
        let rows = changes
            .order
            .iter()
            .map(|id| {
                next.get(id)
                    .or_else(|| self.rows.get(id))
                    .cloned()
                    .ok_or_else(|| io::Error::other("Missing chat revision"))
            })
            .collect::<io::Result<Vec<_>>>()?;
        write_json(
            &self.dir.join(PENDING),
            &Index {
                base: self.stamp,
                rows,
            },
        )?;
        self.rows.extend(next);
        self.order.clone_from(&changes.order);
        self.pending = true;
        Ok(())
    }

    fn checkpoint(&self) -> io::Result<()> {
        if !self.pending {
            return Ok(());
        }
        if optional(&self.dir.join(BASE))?
            .as_ref()
            .map(stamp)
            .transpose()?
            != self.stamp
        {
            return Err(io::Error::other("chats.json changed during this session"));
        }
        let log = optional(&self.dir.join(LOG))?;
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir)?;
        let mut rows = Vec::with_capacity(self.order.len());
        {
            let mut out = BufWriter::with_capacity(65536, &mut tmp);
            out.write_all(b"[")?;
            let mut start = 1;
            for id in &self.order {
                let mut entry = self.rows[id].clone();
                let file = if entry.span.log {
                    log.as_ref()
                } else {
                    self.base.as_deref()
                };
                let mut bytes = read(
                    file.ok_or_else(|| io::Error::other("Missing chat file"))?,
                    entry.span,
                )?;
                if entry.span.log || id.starts_with("legacy-") {
                    let mut chat: Chat = serde_json::from_slice(&bytes)?;
                    if chat.id.is_empty() && id.starts_with("legacy-") {
                        chat.id.clone_from(id);
                        bytes = serde_json::to_vec(&chat)?;
                        entry.span.len = bytes.len() as u64;
                    } else if chat.id != *id {
                        return Err(io::Error::other("Mismatched chat ID in log"));
                    }
                }
                if !rows.is_empty() {
                    out.write_all(b",")?;
                    start += 1;
                }
                out.write_all(&bytes)?;
                entry.span = Span {
                    log: false,
                    start,
                    len: entry.span.len,
                };
                start += entry.span.len;
                rows.push(entry);
            }
            out.write_all(b"]")?;
            out.flush()?;
        }
        write_json(
            &self.dir.join(CACHE),
            &Index {
                base: Some(stamp(tmp.as_file())?),
                rows,
            },
        )?;
        tmp.persist(self.dir.join(BASE))?;
        fs::remove_file(self.dir.join(PENDING))?;
        let _ = fs::remove_file(self.dir.join(LOG));
        Ok(())
    }
}

#[derive(Default)]
struct Batch {
    order: Vec<String>,
    edits: HashMap<String, Chat>,
}

enum Command {
    Save,
    Commit(Batch, mpsc::Sender<io::Result<()>>),
    Stop,
}

pub(super) struct Writer {
    tx: mpsc::Sender<Command>,
    queued: Arc<Mutex<Option<Batch>>>,
    pub(super) dirty: HashSet<String>,
    pub(super) errors: smol::channel::Receiver<String>,
    worker: Option<std::thread::JoinHandle<io::Result<()>>>,
}

impl Writer {
    pub(super) fn open(dir: &Path) -> io::Result<(Self, Vec<Chat>)> {
        let (errors, rx) = smol::channel::bounded(8);
        let (mut disk, chats) = Disk::open(dir, errors.clone())?;
        let (tx, queue) = mpsc::channel();
        let queued = Arc::new(Mutex::new(None::<Batch>));
        let waiting = queued.clone();
        let worker = std::thread::Builder::new()
            .name("chat-writer".into())
            .spawn(move || {
                let mut failed: Option<Batch> = None;
                while let Ok(command) = queue.recv() {
                    let (mut batch, ack) = match command {
                        Command::Save => (waiting.lock().unwrap().take().unwrap(), None),
                        Command::Commit(batch, ack) => (batch, Some(ack)),
                        Command::Stop => break,
                    };
                    if let Some(previous) = &failed {
                        for (id, chat) in &previous.edits {
                            batch
                                .edits
                                .entry(id.clone())
                                .or_insert_with(|| chat.clone());
                        }
                    }
                    let result = disk.save(&batch);
                    if let Err(e) = &result {
                        // Uma remoção com confirmação é revertida pelo chamador em caso de erro.
                        if ack.is_none() {
                            let _ = errors.try_send(format!("Couldn't save chats. {e}"));
                            failed = Some(batch);
                        }
                    } else {
                        failed = None;
                    }
                    if let Some(ack) = ack {
                        let _ = ack.send(result);
                    }
                }
                if let Some(batch) = failed {
                    disk.save(&batch)?;
                }
                disk.checkpoint()
            })?;
        Ok((
            Self {
                tx,
                queued,
                dirty: HashSet::new(),
                errors: rx,
                worker: Some(worker),
            },
            chats,
        ))
    }

    pub(super) fn save(
        &mut self,
        chats: &[Chat],
        keep: impl Fn(&Chat) -> bool,
        wait: bool,
    ) -> io::Result<()> {
        let mut batch = Batch::default();
        for chat in chats.iter().filter(|c| !c.empty() && keep(c)) {
            batch.order.push(chat.id.clone());
            if self.dirty.contains(&chat.id) {
                batch.edits.insert(chat.id.clone(), chat.clone());
            }
        }
        let stopped = |_| io::Error::other("Chat writer stopped");
        if wait {
            let (ack, result) = mpsc::channel();
            self.tx.send(Command::Commit(batch, ack)).map_err(stopped)?;
            result.recv().map_err(io::Error::other)??;
        } else {
            // No máximo uma versão esperando por conversa, além da que está sendo escrita.
            let mut queued = self.queued.lock().unwrap();
            if let Some(next) = queued.as_mut() {
                next.order = batch.order;
                next.edits.extend(batch.edits);
            } else {
                *queued = Some(batch);
                self.tx.send(Command::Save).map_err(stopped)?;
            }
        }
        self.dirty.clear();
        Ok(())
    }

    pub(super) fn finish(&mut self) -> io::Result<()> {
        if let Some(worker) = self.worker.take() {
            let _ = self.tx.send(Command::Stop);
            worker
                .join()
                .map_err(|_| io::Error::other("Chat writer panicked"))??;
        }
        Ok(())
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if let Err(e) = self.finish() {
            eprintln!("Couldn't finish saving chats: {e}");
        }
    }
}

impl Store {
    pub fn errors(&self) -> smol::channel::Receiver<String> {
        self.writer.errors.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Item;

    fn add(store: &mut Store, folder: &str, text: &str) -> String {
        let id = store.new_chat("ollama", folder);
        let chat = store.get_mut(&id).unwrap();
        chat.items.push(Item::User {
            t: text.into(),
            at: 0.,
            voice: false,
            files: vec![],
        });
        Arc::make_mut(&mut chat.history).push(serde_json::json!({"content": text}));
        id
    }

    #[test]
    fn quit_includes_changes_since_the_last_save() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(dir.path().into()).unwrap();
        let id = add(&mut store, "/a", "texto");
        store.save().unwrap();
        store.get_mut(&id).unwrap().title = "última edição".into();
        store.finish().unwrap();
        let read = Store::load(dir.path().into()).unwrap();
        assert_eq!(read.get(&id).unwrap().title, "última edição");
    }

    #[test]
    fn two_chats_survive_immediate_close_and_open_on_demand() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(dir.path().into()).unwrap();
        let a = add(&mut store, "/a", "olá");
        store.save().unwrap();
        let b = add(&mut store, "/b", "segunda");
        store.save().unwrap();
        for n in 0..50 {
            store.get_mut(&a).unwrap().title = n.to_string();
            store.save().unwrap();
        }
        store.finish().unwrap();
        let legacy: Vec<Chat> = super::super::read_list(&dir.path().join(BASE)).unwrap();
        assert_eq!(legacy.len(), 2);
        let mut store = Store::load(dir.path().into()).unwrap();
        let lazy = |s: &Store, id: &str| {
            s.head(id)
                .unwrap()
                .source
                .as_ref()
                .unwrap()
                .loaded
                .get()
                .is_none()
        };
        assert!(lazy(&store, &a) && lazy(&store, &b));
        assert_eq!(store.get(&a).unwrap().title, "49");
        assert_eq!(store.get(&a).unwrap().history[0]["content"], "olá");
        assert!(lazy(&store, &b));
        store.unload(&a);
        assert!(lazy(&store, &a));
        assert_eq!(store.get(&a).unwrap().title, "49");
        store.get_mut(&a).unwrap().title = "again".into();
        store.writer.save(&store.chats, |_| true, true).unwrap();
        let index: Index =
            serde_json::from_slice(&fs::read(dir.path().join(PENDING)).unwrap()).unwrap();
        assert!(index.rows[0].span.log && !index.rows[1].span.log);
        // Simula a abertura com o diário publicado, antes da consolidação.
        let copy = tempfile::tempdir().unwrap();
        // Um hard link conserva o identificador do arquivo original.
        fs::hard_link(dir.path().join(BASE), copy.path().join(BASE)).unwrap();
        for name in [PENDING, LOG] {
            fs::copy(dir.path().join(name), copy.path().join(name)).unwrap();
        }
        let recovered = Store::load(copy.path().into()).unwrap();
        assert_eq!(recovered.get(&a).unwrap().title, "again");
        assert_eq!(recovered.get(&b).unwrap().history[0]["content"], "segunda");
        drop(recovered);
        assert!(!copy.path().join(PENDING).exists());
        let restored = Store::load(copy.path().into()).unwrap();
        assert_eq!(restored.get(&a).unwrap().title, "again");
        store.finish().unwrap();
        assert!(!dir.path().join(LOG).exists());
    }

    #[test]
    fn failure_keeps_the_previous_index_and_retries_edits() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(dir.path().into()).unwrap();
        let a = add(&mut store, "/a", "um");
        let blocked = dir.path().join(PENDING);
        fs::create_dir(&blocked).unwrap();
        store.save().unwrap();
        assert!(store.errors().recv_blocking().unwrap().contains("save"));
        assert!(!dir.path().join(BASE).exists());
        fs::remove_dir(blocked).unwrap();
        let b = add(&mut store, "/b", "dois");
        store.save().unwrap();
        store.finish().unwrap();
        let store = Store::load(dir.path().into()).unwrap();
        assert!(store.get(&a).is_some() && store.get(&b).is_some());
    }

    #[test]
    fn failed_removal_is_not_retried_at_exit() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(dir.path().into()).unwrap();
        store.register("/a").unwrap();
        let id = add(&mut store, "/a", "um");
        store.save().unwrap();
        store.finish().unwrap();
        let mut store = Store::load(dir.path().into()).unwrap();
        fs::create_dir(dir.path().join(PENDING)).unwrap();
        assert!(store.remove_project("/a").is_err());
        fs::remove_dir(dir.path().join(PENDING)).unwrap();
        store.finish().unwrap();
        let store = Store::load(dir.path().into()).unwrap();
        assert!(store.get(&id).is_some() && store.project("/a").is_some());
    }

    #[test]
    fn legacy_chats_cross_chunk_boundaries_and_get_stable_ids() {
        let dir = tempfile::tempdir().unwrap();
        let big = "olá, ] { ".repeat(100_000);
        let data = serde_json::json!([{"items":[{"k":"user","t":big}]},{"items":[{"k":"user","t":"other"}]}]);
        write_json(&dir.path().join(BASE), &data).unwrap();
        let mut store = Store::load(dir.path().into()).unwrap();
        let id = store.chats[0].id.clone();
        let other = store.chats[1].id.clone();
        assert_ne!(id, other);
        store.get_mut(&other).unwrap().title = "updated".into();
        store.save().unwrap();
        store.finish().unwrap();
        fs::remove_file(dir.path().join(CACHE)).unwrap();
        let store = Store::load(dir.path().into()).unwrap();
        assert_eq!(store.get(&other).unwrap().title, "updated");
        assert!(matches!(&store.get(&id).unwrap().items[0], Item::User {t,..} if *t == big));
    }

    #[test]
    fn invalid_arrays_are_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        for data in ["[{},]", "[", "[{}{}]", "[] x", "null"] {
            fs::write(dir.path().join(BASE), data).unwrap();
            assert!(Store::load(dir.path().into()).is_err());
            assert_eq!(fs::read_to_string(dir.path().join(BASE)).unwrap(), data);
        }
    }

    #[test]
    #[ignore = "históricos sintéticos de 1, 10 e 100 MB"]
    fn measure_archive() {
        use std::time::Instant;
        for n in [10, 100, 1000] {
            let dir = tempfile::tempdir().unwrap();
            let mut file = File::create(dir.path().join(BASE)).unwrap();
            write!(file, "[").unwrap();
            let t = "x".repeat(100000);
            for i in 0..n {
                if i != 0 {
                    write!(file, ",").unwrap();
                }
                serde_json::to_writer(
                    &mut file,
                    &serde_json::json!({"id":i.to_string(),"items":[{"k":"user","t":t}]}),
                )
                .unwrap();
            }
            write!(file, "]").unwrap();
            let start = Instant::now();
            drop(Store::load(dir.path().into()).unwrap());
            let cold = start.elapsed();
            let start = Instant::now();
            let mut store = Store::load(dir.path().into()).unwrap();
            let warm = start.elapsed();
            eprintln!("{}", crate::cache::memory());
            let start = Instant::now();
            store.get_mut("0").unwrap().title = "novo".into();
            let first = start.elapsed();
            let start = Instant::now();
            store.save().unwrap();
            let enqueue = start.elapsed();
            store.finish().unwrap();
            eprintln!(
                "{} MB, first index {cold:?}, indexed {warm:?}, open {first:?}, enqueue {enqueue:?}, drain {:?}",
                n / 10,
                start.elapsed()
            );
        }
    }
}
