//! Chats e workspaces em ~/.local/share/melven, no mesmo formato da versão Python.
mod archive;
use std::sync::Arc;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "k")]
pub enum Item {
    #[serde(rename = "user")]
    User {
        t: String,
        /// quando foi enviada (0 nos chats antigos)
        #[serde(default)]
        at: f64,
        /// dita numa ligação, não escrita
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        voice: bool,
        /// imagens e arquivos anexados
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        files: Vec<String>,
    },
    #[serde(rename = "turn")]
    Turn {
        label: String,
        parts: Vec<(String, String)>,
        #[serde(default)]
        at: f64,
        /// quantos segundos levou (0 nos chats antigos)
        #[serde(default)]
        took: f64,
    },
}

/// O escritor compartilha a versão que recebeu até a próxima edição.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(transparent)]
pub struct Items(Arc<Vec<Item>>);

impl From<Vec<Item>> for Items {
    fn from(items: Vec<Item>) -> Self { Self(Arc::new(items)) }
}

impl std::ops::Deref for Items {
    type Target = Vec<Item>;
    fn deref(&self) -> &Self::Target { &self.0 }
}

impl std::ops::DerefMut for Items {
    fn deref_mut(&mut self) -> &mut Self::Target { Arc::make_mut(&mut self.0) }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Chat {
    pub id: String,
    pub agent: String,
    pub cwd: String,
    pub model: Option<String>,
    pub title: String,
    pub session: Option<String>,
    pub history: Arc<Vec<serde_json::Value>>,
    pub items: Items,
    #[serde(skip)]
    pub(crate) source: Option<Arc<archive::Source>>,
    pub updated: f64,
    pub real_model: Option<String>,
    pub titled: bool,
    pub picked: bool,
    /// tokens no contexto na última resposta
    pub context: u64,
    /// Ollama: o modelo pensa antes de responder
    pub think: bool,
}

impl Chat {
    pub fn empty(&self) -> bool {
        self.source.as_ref().map_or_else(|| self.items.is_empty(), |s| s.empty)
    }

    fn full(&self) -> Option<&Chat> {
        match &self.source {
            Some(source) => source.get(&self.id),
            None => Some(self),
        }
    }

    /// O título, ou "New chat" enquanto não há um.
    pub fn name(&self) -> String {
        let title = self.title.trim();
        if title.is_empty() { "New chat".into() } else { title.into() }
    }
}

pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Cópias pequenas das imagens escolhidas para os workspaces.
pub fn images_dir() -> PathBuf {
    data_dir().join("images")
}

/// Nome da pasta de dados até a 0.47, a mesma da versão Python.
const OLD: &str = "tagents";

fn data_base() -> PathBuf {
    std::env::var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/share"))
}

pub fn data_dir() -> PathBuf {
    pick_dir(&data_base())
}

/// As conversas são só da pessoa: nenhum outro usuário da máquina entra nesta pasta.
pub fn keep_private() -> io::Result<()> {
    // a pasta antiga é da versão Python; e criar a nova aqui esconderia as conversas que ficaram nela
    let dir = data_dir();
    if dir.ends_with(OLD) { Ok(()) } else { private(&dir) }
}

fn private(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

/// Só publica o arquivo depois de descarregar o buffer sem erro.
pub fn write_json(file: &Path, data: &impl Serialize) -> io::Result<()> {
    use io::Write;
    let dir = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    {
        let mut writer = io::BufWriter::with_capacity(64 * 1024, &mut tmp);
        serde_json::to_writer(&mut writer, data)?;
        writer.flush()?;
    }
    tmp.persist(file)?;
    Ok(())
}

/// Troca um arquivo da pasta de dados de uma vez: uma falha no meio não o corta.
pub fn replace(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = file.parent().unwrap_or(Path::new("/"));
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    io::Write::write_all(&mut tmp, bytes)?;
    tmp.persist(file)?;
    Ok(())
}

/// Se a cópia da pasta antiga não deu certo, o app segue nela, em vez de abrir vazio.
fn pick_dir(base: &Path) -> PathBuf {
    let (new, old) = (base.join("melven"), base.join(OLD));
    if !new.exists() && old.join("chats.json").exists() { old } else { new }
}

/// Na primeira vez com o nome novo, copia os dados da pasta antiga, que fica como estava.
pub fn adopt_old() {
    if let Err(e) = adopt(&data_base()) {
        eprintln!("could not copy the old data folder: {e}");
    }
}

fn adopt(base: &Path) -> std::io::Result<()> {
    let (new, old) = (base.join("melven"), base.join(OLD));
    if new.exists() || !old.join("chats.json").exists() {
        return Ok(());
    }
    // só ganha o nome final depois de completa
    let tmp = tempfile::Builder::new().prefix(".melven-").tempdir_in(base)?;
    let copy = tmp.path().join("data");
    copy_dir(&old, &copy)?;
    // os anexos e as imagens são citados pelo caminho inteiro
    for name in ["chats.json", "workspaces.json", "projects.json", "room.json", "groups.json"] {
        let file = copy.join(name);
        let Ok(mut text) = std::fs::read_to_string(&file) else { continue };
        for sub in ["attachments", "images"] {
            let path = |dir: &Path| format!("\"{}/", dir.join(sub).display());
            text = text.replace(&path(&old), &path(&new));
        }
        std::fs::write(&file, text)?;
    }
    std::fs::rename(&copy, &new)
}

/// Copia arquivos e pastas com as permissões; soquetes e atalhos (travas do Chrome) ficam.
fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (kind, dest) = (entry.file_type()?, to.join(entry.file_name()));
        if kind.is_dir() {
            copy_dir(&entry.path(), &dest)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &dest)?;
        }
    }
    std::fs::set_permissions(to, std::fs::metadata(from)?.permissions())
}

/// Só agrupa projetos: quem tem a pasta é o projeto.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Workspace {
    /// até a 0.52 o workspace era a pasta, e o caminho dela segue como identidade dos antigos
    #[serde(alias = "path")]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub added: f64,
    /// até a 0.55 a imagem era do workspace; ao abrir o app, passa para o projeto dele
    #[serde(default, skip_serializing_if = "Option::is_none")]
    image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    art: Option<u32>,
}

impl Workspace {
    fn new(name: &str) -> Self {
        Self { id: fresh_id("w"), name: name.into(), added: now(), image: None, art: None }
    }
}

/// Uma pasta com as conversas e as salas dela. Uma pasta é de um projeto só.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Project {
    pub path: String,
    pub name: String,
    /// o workspace em que está
    pub workspace: String,
    #[serde(default)]
    pub added: f64,
    /// arquivo em `images/`; sem ele, vale a arte sorteada
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// número de que sai a arte (`workspaces/cover.rs`); os antigos ganham um ao abrir o app
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub art: Option<u32>,
}

impl Project {
    pub fn new(path: &str, name: &str, workspace: &str, added: f64) -> Self {
        Self { path: path.into(), name: name.into(), workspace: workspace.into(), added, image: None, art: None }
    }

    pub fn art(&self) -> u32 {
        self.art.unwrap_or_default()
    }
}

pub struct Store {
    writer: archive::Writer,
    dir: PathBuf,
    pub chats: Vec<Chat>,
    pub workspaces: Vec<Workspace>,
    pub projects: Vec<Project>,
}

/// Uma identidade que não se repete nem quando duas são pedidas no mesmo instante.
pub fn fresh_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    format!("{prefix}{:x}-{:x}", (now() * 1e6) as u64, N.fetch_add(1, Ordering::Relaxed))
}

fn folder_name(path: &str) -> String {
    Path::new(path).file_name().and_then(|s| s.to_str()).unwrap_or(path).into()
}

fn read_list<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<Vec<T>> {
    match std::fs::read(path) {
        Ok(data) => serde_json::from_slice(&data)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{}: {e}", path.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e),
    }
}

/// Cópia do que havia antes de os projetos existirem (0.53), feita uma vez só.
const BACKUP: &str = "before-projects";
/// E do que havia antes de a imagem passar do workspace para o projeto (0.56).
const BACKUP_ART: &str = "before-project-images";

fn keep_copy(dir: &Path, name: &str) -> io::Result<()> {
    let to = dir.join(name);
    if to.exists() {
        return Ok(());
    }
    // só ganha o nome final depois de completa
    let tmp = tempfile::Builder::new().prefix(".before-").tempdir_in(dir)?;
    for name in ["chats.json", "workspaces.json", "projects.json", "room.json", "groups.json"] {
        match std::fs::copy(dir.join(name), tmp.path().join(name)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    std::fs::rename(tmp.path(), to)
}

impl Store {
    pub fn load(dir: PathBuf) -> io::Result<Self> {
        let first = !dir.join("projects.json").exists();
        let (writer, chats) = archive::Writer::open(&dir)?;
        let mut store = Self {
            writer, chats,
            workspaces: read_list(&dir.join("workspaces.json"))?,
            projects: read_list(&dir.join("projects.json"))?,
            dir,
        };
        let mut changed = false;
        if first {
            // cada workspace de antes fica com um projeto: a pasta que ele era
            for ws in store.workspaces.iter().filter(|w| w.id.starts_with('/')) {
                store.projects.push(Project::new(&ws.id, &ws.name, &ws.id, ws.added));
            }
        }
        // Conversas sem projeto: de antes do cadastro de workspaces, ou um arquivo escrito pela metade.
        let mut paths: std::collections::HashSet<_> = store.projects.iter().map(|p| p.path.clone()).collect();
        for chat in store.chats.iter().filter(|c| !c.empty() && !c.cwd.is_empty()) {
            if !paths.contains(&chat.cwd) {
                paths.insert(chat.cwd.clone());
                let ws = Workspace::new(&folder_name(&chat.cwd));
                store.projects.push(Project::new(&chat.cwd, &ws.name, &ws.id, now()));
                store.workspaces.push(ws);
                changed = true;
            }
        }
        // Projeto de um workspace que não existe mais: volta a aparecer num com o nome dele.
        let ids: std::collections::HashSet<_> = store.workspaces.iter().map(|w| w.id.clone()).collect();
        for p in &mut store.projects {
            if !ids.contains(&p.workspace) {
                let ws = Workspace::new(&p.name);
                p.workspace = ws.id.clone();
                store.workspaces.push(ws);
                changed = true;
            }
        }
        let bare = store.give_art();
        if changed || bare || (first && !store.projects.is_empty()) {
            if first {
                keep_copy(&store.dir, BACKUP)?;
            } else if bare {
                keep_copy(&store.dir, BACKUP_ART)?;
            }
            store.write("projects.json", &store.projects)?;
            store.write("workspaces.json", &store.workspaces)?;
        }
        Ok(store)
    }

    /// Cada projeto sem arte ganha uma: o mais antigo do workspace fica com a imagem que era dele, e
    /// os outros, com uma cor que ainda não apareça ali. Diz se mudou algo.
    fn give_art(&mut self) -> bool {
        let mut changed = false;
        for i in 0..self.projects.len() {
            if self.projects[i].art.is_some() {
                continue;
            }
            let home = self.projects[i].workspace.clone();
            let old = self.workspaces.iter_mut().find(|w| w.id == home).and_then(|w| Some((w.art.take()?, w.image.take())));
            let (art, image) = old.unwrap_or_else(|| (self.fresh_art(&home), None));
            let p = &mut self.projects[i];
            (p.art, p.image, changed) = (Some(art), image, true);
        }
        changed
    }

    /// Uma arte de cor diferente das dos projetos deste workspace.
    pub fn fresh_art(&self, workspace: &str) -> u32 {
        let used: Vec<u32> = self.projects.iter().filter(|p| p.workspace == workspace).filter_map(|p| p.art).collect();
        crate::workspaces::cover::fresh(&used)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn write(&self, file: &str, data: &impl Serialize) -> io::Result<()> {
        write_json(&self.dir.join(file), data)
    }

    pub fn save(&mut self) -> io::Result<()> {
        self.writer.save(&self.chats, |_| true, false)
    }

    pub fn finish(&mut self) -> io::Result<()> {
        if !self.writer.dirty.is_empty() {
            self.save()?;
        }
        self.writer.finish()
    }

    pub fn restore(&mut self, at: usize, chat: Chat) {
        if chat.source.is_none() {
            self.writer.dirty.insert(chat.id.clone());
        }
        self.chats.insert(at.min(self.chats.len()), chat);
    }

    pub fn workspace(&self, id: &str) -> Option<&Workspace> {
        self.workspaces.iter().find(|w| w.id == id)
    }

    pub fn project(&self, path: &str) -> Option<&Project> {
        self.projects.iter().find(|p| p.path == path)
    }

    /// Os projetos de um workspace, na ordem em que foram criados.
    pub fn projects_in(&self, id: &str) -> Vec<&Project> {
        self.projects.iter().filter(|p| p.workspace == id).collect()
    }

    /// O workspace em que uma conversa está.
    pub fn home_of(&self, chat: &str) -> Option<&str> {
        Some(self.project(&self.head(chat)?.cwd)?.workspace.as_str())
    }

    fn put_workspaces(&mut self, list: Vec<Workspace>) -> io::Result<()> {
        self.write("workspaces.json", &list)?;
        self.workspaces = list;
        Ok(())
    }

    fn put_projects(&mut self, list: Vec<Project>) -> io::Result<()> {
        self.write("projects.json", &list)?;
        self.projects = list;
        Ok(())
    }

    pub fn add_workspace(&mut self, name: &str) -> io::Result<String> {
        let ws = Workspace::new(name.trim());
        let id = ws.id.clone();
        let mut list = self.workspaces.clone();
        list.push(ws);
        self.put_workspaces(list)?;
        Ok(id)
    }

    pub fn rename_workspace(&mut self, id: &str, name: &str) -> io::Result<()> {
        let (mut list, name) = (self.workspaces.clone(), name.trim());
        match list.iter_mut().find(|w| w.id == id) {
            Some(ws) if !name.is_empty() && ws.name != name => ws.name = name.into(),
            _ => return Ok(()),
        }
        self.put_workspaces(list)
    }

    /// Uma pasta nova num workspace; sem nome, vale o da pasta.
    pub fn add_project(&mut self, workspace: &str, path: &str, name: &str, art: u32) -> io::Result<()> {
        let name = Some(name.trim()).filter(|n| !n.is_empty()).map_or_else(|| folder_name(path), String::from);
        let mut list = self.projects.clone();
        list.push(Project { art: Some(art), ..Project::new(path, &name, workspace, now()) });
        self.put_projects(list)
    }

    /// Abrir uma pasta pela linha de comando: a que ainda não é projeto ganha um workspace com o nome dela.
    pub fn register(&mut self, path: &str) -> io::Result<()> {
        if self.project(path).is_some() {
            return Ok(());
        }
        let id = self.add_workspace(&folder_name(path))?;
        let art = self.fresh_art(&id);
        self.add_project(&id, path, "", art)
    }

    fn edit_project(&mut self, path: &str, how: impl FnOnce(&mut Project)) -> io::Result<()> {
        let mut list = self.projects.clone();
        let Some(p) = list.iter_mut().find(|p| p.path == path) else { return Ok(()) };
        how(p);
        self.put_projects(list)
    }

    pub fn rename_project(&mut self, path: &str, name: &str) -> io::Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(());
        }
        self.edit_project(path, |p| p.name = name.into())
    }

    pub fn move_project(&mut self, path: &str, workspace: &str) -> io::Result<()> {
        self.edit_project(path, |p| p.workspace = workspace.into())
    }

    pub fn set_art(&mut self, path: &str, art: u32) -> io::Result<()> {
        if self.project(path).is_none_or(|p| p.art == Some(art)) {
            return Ok(());
        }
        self.edit_project(path, |p| p.art = Some(art))
    }

    /// Guarda a cópia da imagem do projeto, ou volta para a arte sorteada com `None`.
    pub fn set_image(&mut self, path: &str, png: Option<&[u8]>) -> io::Result<()> {
        let Some(old) = self.project(path).map(|p| p.image.clone()) else { return Ok(()) };
        // nome novo a cada troca: a tela guarda a imagem pelo nome do arquivo
        let file = png.map(|_| format!("{:x}.png", (now() * 1e6) as u64));
        if let (Some(file), Some(png)) = (&file, png) {
            let dir = self.dir.join("images");
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join(file), png)?;
        }
        if let Err(e) = self.edit_project(path, |p| p.image = file.clone()) {
            self.drop_image(file);
            return Err(e);
        }
        self.drop_image(old);
        Ok(())
    }

    /// Apaga uma cópia que nenhum projeto usa mais (o arquivo original nunca é tocado).
    fn drop_image(&self, file: Option<String>) {
        if let Some(file) = file {
            let _ = std::fs::remove_file(self.dir.join("images").join(file));
        }
    }

    /// Tira projetos do app, com as conversas deles. As pastas ficam no computador.
    fn drop_projects(&mut self, gone: impl Fn(&Project) -> bool) -> io::Result<()> {
        let (out, keep): (Vec<_>, Vec<_>) = self.projects.iter().cloned().partition(|p| gone(p));
        let lost = |c: &Chat| out.iter().any(|p| p.path == c.cwd);
        self.write("projects.json", &keep)?;
        if self.chats.iter().any(|c| lost(c) && !c.empty())
            && let Err(e) = self.writer.save(&self.chats, |c| !lost(c), true)
        {
            // Se o segundo arquivo falhar, mantenha os projetos como estavam.
            self.write("projects.json", &self.projects)?;
            return Err(e);
        }
        for c in self.chats.iter().filter(|c| lost(c)) {
            let _ = std::fs::remove_dir_all(self.dir.join("attachments").join(&c.id));
        }
        self.chats.retain(|c| !out.iter().any(|p| p.path == c.cwd));
        self.projects = keep;
        for p in out {
            self.drop_image(p.image);
        }
        Ok(())
    }

    pub fn remove_project(&mut self, path: &str) -> io::Result<()> {
        self.drop_projects(|p| p.path == path)
    }

    pub fn remove_workspace(&mut self, id: &str) -> io::Result<()> {
        self.drop_projects(|p| p.workspace == id)?;
        self.put_workspaces(self.workspaces.iter().filter(|w| w.id != id).cloned().collect())
    }

    pub fn new_chat(&mut self, agent: &str, cwd: &str) -> String {
        let id = format!("{:x}", (now() * 1e6) as u64);
        let id = id[id.len().saturating_sub(10)..].to_string();
        self.writer.dirty.insert(id.clone());
        self.chats.push(Chat {
            id: id.clone(),
            agent: agent.into(),
            cwd: cwd.into(),
            updated: now(),
            picked: false,
            ..Default::default()
        });
        id
    }

    /// Os editados não têm mais source e permanecem até a confirmação do escritor.
    pub fn unload(&mut self, id: &str) {
        if let Some(source) = self.chats.iter_mut().find(|c| c.id == id)
            .and_then(|c| c.source.as_mut()).and_then(Arc::get_mut)
        {
            source.unload();
        }
    }

    pub fn head(&self, id: &str) -> Option<&Chat> {
        self.chats.iter().find(|c| c.id == id)
    }

    pub fn get(&self, id: &str) -> Option<&Chat> {
        self.head(id)?.full()
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Chat> {
        let chat = self.chats.iter_mut().find(|c| c.id == id)?;
        if chat.source.is_some() {
            *chat = chat.full()?.clone();
        }
        if !self.writer.dirty.contains(id) {
            self.writer.dirty.insert(id.to_owned());
        }
        Some(chat)
    }

    /// Quantidade e última atividade dos chats com mensagens, por pasta.
    pub fn chat_stats(&self) -> std::collections::HashMap<&str, (usize, f64)> {
        let mut stats = std::collections::HashMap::new();
        for chat in self.chats.iter().filter(|c| !c.empty()) {
            let entry = stats.entry(chat.cwd.as_str()).or_insert((0, chat.updated));
            entry.0 += 1;
            entry.1 = entry.1.max(chat.updated);
        }
        stats
    }

    /// Chats de um projeto: vazio primeiro, depois do mais recente ao mais antigo.
    pub fn in_project(&self, cwd: &str) -> Vec<&Chat> {
        let mut v: Vec<&Chat> = self.chats.iter().filter(|c| c.cwd == cwd).collect();
        v.sort_by(|a, b| {
            (!a.empty()).cmp(&!b.empty()).then(
                b.updated
                    .partial_cmp(&a.updated)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
        });
        v
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn stats_ignore_drafts_and_keep_latest_activity_per_folder() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(dir.path().into()).unwrap();
        for (cwd, updated) in [("a", 3.), ("b", 2.), ("a", 1.)] {
            let items = vec![super::Item::User { t: "ok".into(), at: updated, voice: false, files: vec![] }];
            store.chats.push(super::Chat { cwd: cwd.into(), items: items.into(), updated, ..Default::default() });
        }
        store.chats.push(super::Chat { cwd: "a".into(), updated: 9., ..Default::default() });
        assert_eq!(store.chat_stats(), std::collections::HashMap::from([("a", (2, 3.)), ("b", (1, 2.))]));
    }

    #[test]
    fn buffered_write_preserves_previous_file_on_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.json");
        let data = vec!["á".repeat(70000)];
        super::write_json(&path, &data).unwrap();
        let invalid = std::collections::HashMap::from([((1, 2), 3)]);
        assert!(super::write_json(&path, &invalid).is_err());
        assert_eq!(fs::read(&path).unwrap(), serde_json::to_vec(&data).unwrap());
    }

    use super::{BACKUP, BACKUP_ART, Store, adopt, pick_dir};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn old_data_is_copied_once_and_kept() {
        let base = tempfile::tempdir().unwrap();
        let (old, new) = (base.path().join("tagents"), base.path().join("melven"));
        // sem nada antigo, começa na pasta nova
        adopt(base.path()).unwrap();
        assert_eq!(pick_dir(base.path()), new);
        assert!(!new.exists());

        fs::create_dir_all(old.join("attachments/a")).unwrap();
        fs::create_dir(old.join("browser")).unwrap();
        fs::set_permissions(old.join("browser"), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(old.join("attachments/a/1.png"), "x").unwrap();
        std::os::unix::fs::symlink("nada", old.join("browser/SingletonLock")).unwrap();
        let file = old.join("attachments/a/1.png").display().to_string();
        let text = format!(r#"[{{"files":["{file}"],"t":"veja {file}"}}]"#);
        fs::write(old.join("chats.json"), &text).unwrap();
        assert_eq!(pick_dir(base.path()), old);

        adopt(base.path()).unwrap();
        assert_eq!(pick_dir(base.path()), new);
        let moved = new.join("attachments/a/1.png");
        assert!(moved.exists() && !new.join("browser/SingletonLock").is_symlink());
        assert_eq!(fs::metadata(new.join("browser")).unwrap().permissions().mode() & 0o777, 0o700);
        // troca o caminho do anexo, não o que foi escrito na conversa
        let want = format!(r#"[{{"files":["{}"],"t":"veja {file}"}}]"#, moved.display());
        assert_eq!(fs::read_to_string(new.join("chats.json")).unwrap(), want);
        assert_eq!(fs::read_to_string(old.join("chats.json")).unwrap(), text);

        // a segunda vez não mexe em nada, e não sobra pasta pela metade
        fs::write(new.join("chats.json"), "[]").unwrap();
        adopt(base.path()).unwrap();
        assert_eq!(fs::read_to_string(new.join("chats.json")).unwrap(), "[]");
        assert_eq!(fs::read_dir(base.path()).unwrap().count(), 2);
    }

    #[test]
    fn only_the_person_reads_the_data() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("a/melven");
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        super::private(&dir).unwrap();
        assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        super::replace(&dir.join("x.json"), b"1").unwrap();
        super::replace(&dir.join("x.json"), b"2").unwrap();
        assert_eq!(fs::read(dir.join("x.json")).unwrap(), b"2");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    }

    const CHATS: &str = r#"[{"id":"1","cwd":"/a","items":[{"k":"user","t":"x"}]},{"id":"2","cwd":"/b","items":[{"k":"user","t":"y"}]}]"#;

    #[test]
    fn every_old_workspace_keeps_its_folder_as_a_project() {
        let tmp = tempfile::tempdir().unwrap();
        let old = r#"[{"path":"/a","name":"Meu app","added":12.5,"art":30,"image":"i.png"},{"path":"/b","name":"b","art":31}]"#;
        fs::write(tmp.path().join("workspaces.json"), old).unwrap();
        fs::write(tmp.path().join("chats.json"), CHATS).unwrap();
        let store = Store::load(tmp.path().into()).unwrap();
        assert_eq!((store.workspaces.len(), store.projects.len(), store.chats.len()), (2, 2, 2));
        assert_eq!(store.workspace("/a").unwrap().name, "Meu app");
        // a imagem que era do workspace vai para o projeto
        assert_eq!((store.projects[0].art, store.projects[0].image.as_deref(), store.projects[1].art), (Some(30), Some("i.png"), Some(31)));
        assert_eq!((store.projects[0].path.as_str(), store.projects[0].name.as_str(), store.home_of("1")), ("/a", "Meu app", Some("/a")));
        // o que havia antes fica guardado, sem tirar nada do lugar
        assert_eq!(fs::read_to_string(tmp.path().join(BACKUP).join("workspaces.json")).unwrap(), old);
        assert_eq!(fs::read_to_string(tmp.path().join("chats.json")).unwrap(), CHATS);
        // a segunda vez lê igual
        let again = Store::load(tmp.path().into()).unwrap();
        assert_eq!((again.workspaces.len(), again.projects), (2, store.projects));
    }

    #[test]
    fn the_picture_goes_from_the_workspace_to_its_oldest_project() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = r#"[{"id":"w","name":"Loja","added":1.0,"image":"i.png","art":43}]"#;
        fs::write(tmp.path().join("workspaces.json"), ws).unwrap();
        fs::write(tmp.path().join("projects.json"), r#"[{"path":"/a","name":"a","workspace":"w"},{"path":"/b","name":"b","workspace":"w"}]"#).unwrap();
        let store = Store::load(tmp.path().into()).unwrap();
        let [a, b] = &store.projects[..] else { panic!() };
        assert_eq!((a.art, a.image.as_deref(), b.image.as_deref()), (Some(43), Some("i.png"), None));
        // outra cor, e não a mesma arte
        assert!(b.art() % 10 != 3);
        assert_eq!(fs::read_to_string(tmp.path().join(BACKUP_ART).join("workspaces.json")).unwrap(), ws);
        assert!(!fs::read_to_string(tmp.path().join("workspaces.json")).unwrap().contains("art"));
        assert_eq!(Store::load(tmp.path().into()).unwrap().projects, store.projects);
    }

    #[test]
    fn projects_move_and_leave_with_only_their_chats() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("chats.json"), CHATS).unwrap();
        let mut store = Store::load(tmp.path().into()).unwrap();
        let (a, b) = (store.projects[0].workspace.clone(), store.projects[1].workspace.clone());
        assert!(a != b);
        store.move_project("/b", &a).unwrap();
        let mut store = Store::load(tmp.path().into()).unwrap();
        assert_eq!((store.projects_in(&a).len(), store.projects_in(&b).len(), store.home_of("2")), (2, 0, Some(a.as_str())));
        // o workspace vazio sai sem levar conversa
        store.remove_workspace(&b).unwrap();
        assert_eq!((store.workspaces.len(), store.chats.len()), (1, 2));
        store.remove_project("/a").unwrap();
        let mut store = Store::load(tmp.path().into()).unwrap();
        assert_eq!((store.projects.len(), store.chats.len(), store.chats[0].id.as_str()), (1, 1, "2"));
        store.remove_workspace(&a).unwrap();
        let store = Store::load(tmp.path().into()).unwrap();
        assert!(store.workspaces.is_empty() && store.projects.is_empty() && store.chats.is_empty());
    }
}
