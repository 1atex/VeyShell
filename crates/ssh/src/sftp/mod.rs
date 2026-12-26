use veyra_i18n::tr;
pub mod direct;
mod edit;
pub use edit::{Draft, Edit, EditResult};
mod merge;
mod metadata;
mod preview;
mod relocate;
pub use preview::Snapshot;
mod project;
pub use project::Report;
pub(super) mod publish;
pub use publish::publish_site;
mod store;
mod transfer;
mod tree;
use super::{Event, Events, trust};
use anyhow::{Context, Result, bail, ensure};
use russh::{ChannelMsg, client};
use russh_sftp::{
    client::{RawSftpSession, error::Error},
    protocol::{FileAttributes, OpenFlags, StatusCode},
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
pub(crate) use store::Store;
pub use store::{Record, Spec};
use tokio::{fs, sync::mpsc, time::timeout};
pub use transfer::{Control, Transfer};

pub enum Request {
    PeerList(u64, String),
    Direct(u64, Box<direct::Plan>, Arc<AtomicBool>),
    Follow(u64, String),
    Project(u64, String),
    Restore,
    Add(Vec<Spec>),
    DropUpload(Vec<Spec>),
    Edit(Edit),
    Preview {
        remote: bool,
        dir: String,
        name: String,
    },
    Link(bool, String, String),
    Discard(u64, Arc<Record>),
    Browse {
        remote: bool,
        path: String,
        change: Change,
    },
    Copy(Transfer),
}
pub enum Change {
    List,
    Create(String),
    NewFile(String),
    Rename(String, String),
    Relocate {
        from: String,
        folder: Option<String>,
        names: Vec<String>,
        cut: bool,
    },
    Remove(String, bool),
    Permissions(String, u32),
    Link(String, String),
}
#[derive(Clone, Copy)]
pub struct Info {
    pub size: Option<u64>,
    pub link: bool,
    pub mode: Option<u32>,
}
impl Info {
    fn link() -> Self {
        Self {
            size: Some(0),
            link: true,
            mode: None,
        }
    }
}
pub struct Directory {
    pub path: String,
    pub entries: Vec<(String, Info)>,
}
pub enum Update {
    Peer(u64, direct::Notice),
    Follow(u64, Option<Directory>),
    Project(u64, Result<Report, String>),
    Jobs(Result<Vec<Arc<Record>>, String>, bool),
    Edit(Result<EditResult, String>),
    Preview(Result<Snapshot, String>),
    Target(String),
    Discarded(u64, Result<(), String>),
    Planning(u64, usize, usize, u64, usize),
    Listed(bool, Result<Directory, String>),
    Progress {
        id: u64,
        bytes: u64,
        total: u64,
        rate: u64,
        files: usize,
    },
    Finished(u64, Result<(), String>),
}
const MAX_ROWS: usize = 8192;
pub(super) struct Remote {
    raw: RawSftpSession,
    stale: AtomicBool,
    read: usize,
    write: usize,
    parallel: usize,
    read_handles: usize,
    probe_read: bool,
    atomic_replace: bool,
    fsync: bool,
}
impl std::ops::Deref for Remote {
    type Target = RawSftpSession;
    fn deref(&self) -> &Self::Target {
        &self.raw
    }
}
fn block_len(limit: u64, packet: u64) -> usize {
    let n = if limit == 0 {
        32768
    } else {
        limit.min(128 * 1024)
    };
    (if packet == 0 {
        n
    } else {
        n.min(packet.saturating_sub(512))
    }) as usize
}

pub(super) async fn subsystem(ssh: &client::Handle<trust::Verifier>) -> Result<Remote> {
    let mut channel = ssh.channel_open_session().await?;
    channel.request_subsystem(true, "sftp").await?;
    loop {
        match channel.wait().await {
            Some(ChannelMsg::Success) => break,
            Some(ChannelMsg::WindowAdjusted { .. }) => continue,
            _ => tr!(bail!("Подсистема SFTP недоступна на сервере")),
        }
    }
    let s = RawSftpSession::new(channel.into_stream());
    s.set_timeout(30);
    let version = s.init().await?;
    tr!(ensure!(version.version == 3, "Требуется SFTP v3"));
    let mut remote = Remote {
        raw: s,
        stale: AtomicBool::new(false),
        read: 32768,
        write: 32768,
        parallel: 8,
        read_handles: 8,
        probe_read: true,
        atomic_replace: version
            .extensions
            .contains_key(russh_sftp::extensions::POSIX_RENAME),
        fsync: version
            .extensions
            .contains_key(russh_sftp::extensions::FSYNC),
    };
    if version
        .extensions
        .contains_key(russh_sftp::extensions::LIMITS)
        && let Ok(limits) = remote.limits().await
    {
        remote.probe_read = false;
        remote.read = block_len(limits.max_read_len, limits.max_packet_len);
        remote.write = block_len(limits.max_write_len, limits.max_packet_len);
        tr!(ensure!(
            remote.read > 0 && remote.write > 0,
            "Слишком малый пакет SFTP"
        ));
        if limits.max_open_handles > 0 {
            remote.read_handles = limits.max_open_handles.saturating_sub(2).clamp(1, 32) as usize;
            remote.parallel = remote.read_handles.min(8);
        }
    }
    Ok(remote)
}
async fn open(
    ssh: &client::Handle<trust::Verifier>,
    cached: &mut Option<Arc<Remote>>,
) -> Result<Arc<Remote>> {
    if cached
        .as_ref()
        .is_some_and(|s| s.stale.load(Ordering::Acquire))
    {
        *cached = None;
    }
    if cached.is_none() {
        let session = timeout(Duration::from_secs(15), subsystem(ssh))
            .await
            .context(tr!("Нет ответа SFTP"))??;
        *cached = Some(Arc::new(session));
    }
    Ok(cached.as_ref().unwrap().clone())
}
pub(super) async fn serve(
    ssh: &client::Handle<trust::Verifier>,
    mut inbox: mpsc::Receiver<Request>,
    events: &Events,
    store: Store,
    mut cached: Option<Arc<Remote>>,
) {
    let store = Arc::new(store);
    let mut running: Option<tokio::task::JoinHandle<()>> = None;
    let mut sending: Option<tokio::task::JoinHandle<()>> = None;
    while let Some(req) = inbox.recv().await {
        if ssh.is_closed() {
            break;
        }
        let update = match req {
            Request::PeerList(id, path) => {
                let result = async {
                    let peer = store.1.clone().context(tr!("Нет подтверждённого ключа"))?;
                    let s = open(ssh, &mut cached).await?;
                    let dir = remote_list(&s, &path, Change::List).await?;
                    Ok::<_, anyhow::Error>((peer, dir))
                }
                .await;
                if result.is_err() {
                    cached = None;
                }
                Update::Peer(
                    id,
                    direct::Notice::Listed(result.map_err(|e| format!("{e:#}"))),
                )
            }
            Request::Direct(id, plan, stop) => {
                if sending.as_ref().is_some_and(|job| !job.is_finished()) {
                    Update::Peer(
                        id,
                        direct::Notice::Done(Err(tr!("Источник уже передаёт файлы").into())),
                    )
                } else {
                    match direct::start(ssh, events.clone(), id, *plan, stop).await {
                        Ok(handle) => {
                            sending = Some(handle);
                            continue;
                        }
                        Err(e) => Update::Peer(id, direct::Notice::Done(Err(e.to_string()))),
                    }
                }
            }
            Request::Follow(id, path) => {
                let dir = match open(ssh, &mut cached).await {
                    Ok(s) => remote_list(&s, &path, Change::List).await.ok(),
                    Err(_) => None,
                };
                Update::Follow(id, dir)
            }
            Request::Project(id, dir) => {
                let result = async {
                    let s = open(ssh, &mut cached).await?;
                    project::scan(&s, &dir).await
                }
                .await;
                if result.is_err() {
                    cached = None;
                }
                Update::Project(id, result.map_err(|e| format!("{e:#}")))
            }
            Request::Restore | Request::Add(_) | Request::DropUpload(_) => {
                let restore = matches!(req, Request::Restore);
                let store = store.clone();
                let result = tokio::task::spawn_blocking(move || match req {
                    Request::Add(specs) => store.save_batch(specs, false),
                    Request::DropUpload(specs) => store.save_batch(specs, true),
                    _ => store.load(),
                })
                .await
                .map_err(anyhow::Error::from)
                .and_then(|r| r);
                Update::Jobs(
                    result.map_err(|e| tr!(format!("Очередь SFTP · {e:#}"))),
                    restore,
                )
            }
            Request::Edit(op) => {
                let result = async {
                    let s = open(ssh, &mut cached).await?;
                    edit::execute(&s, op).await
                }
                .await;
                Update::Edit(result.map_err(|e| format!("{e:#}")))
            }
            Request::Preview { remote, dir, name } => {
                let result = async {
                    let session = if remote {
                        Some(open(ssh, &mut cached).await?)
                    } else {
                        None
                    };
                    preview::copy(session.as_deref(), &dir, &name).await
                }
                .await;
                Update::Preview(result.map_err(|e| format!("{e:#}")))
            }
            Request::Link(remote, path, name) => {
                let result = async {
                    let entry = if remote {
                        let s = open(ssh, &mut cached).await?;
                        let p = remote_child(&path, &name)?;
                        metadata::remote(&s, &p, name.clone(), &s.lstat(p.clone()).await?.attrs)
                            .await?
                    } else {
                        let p = local_child(Path::new(&path), &name)?;
                        metadata::local(&p, name.clone(), &fs::symlink_metadata(&p).await?)?
                    };
                    entry.link.context(tr!("Ссылка изменилась"))
                }
                .await;
                if remote && result.is_err() {
                    cached = None;
                }
                Update::Target(match result {
                    Ok(target) => format!("{name} → {target}"),
                    Err(e) => format!("{e:#}"),
                })
            }
            Request::Discard(id, record) => {
                let result = async {
                    let s = open(ssh, &mut cached).await?;
                    tree::discard(&s, &record).await
                }
                .await;
                if result.is_err() {
                    cached = None;
                }
                Update::Discarded(id, result.map_err(|e| format!("{e:#}")))
            }
            Request::Browse {
                remote,
                path,
                change,
            } => {
                let result = if remote {
                    match open(ssh, &mut cached).await {
                        Ok(s) => remote_list(&s, &path, change).await,
                        Err(e) => Err(e),
                    }
                } else {
                    local_list(path, change).await
                };
                if remote && result.is_err() {
                    cached = None;
                }
                Update::Listed(remote, result.map_err(|e| format!("{e:#}")))
            }
            Request::Copy(task) => {
                let id = task.id;
                if let Some(job) = running.take() {
                    let _ = job.await;
                }
                match open(ssh, &mut cached).await {
                    Ok(s) => {
                        let out = events.clone();
                        running = Some(tokio::spawn(async move {
                            let update = task.run(&s, &out).await;
                            if matches!(update, Update::Finished(_, Err(_)) | Update::Discarded(..))
                            {
                                s.stale.store(true, Ordering::Release);
                            }
                            let _ = out.post(Event::Files(update)).await;
                        }));
                        continue;
                    }
                    Err(e) => Update::Finished(id, Err(format!("{e:#}"))),
                }
            }
        };
        if events.post(Event::Files(update)).await.is_err() {
            break;
        }
    }
}
fn valid_leaf(s: &str) -> bool {
    !matches!(s, "" | "." | "..")
        && s.len() <= 1024
        && !s.contains(['/', '\\'])
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn local_child(dir: &Path, s: &str) -> Result<PathBuf> {
    let stem = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(
        stem.as_str(),
        "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix)
            .is_some_and(|n| n.chars().count() == 1 && "0123456789²³¹".contains(n))
    });
    tr!(ensure!(
        valid_leaf(s)
            && !device
            && !s.ends_with(['.', ' '])
            && !s.contains([':', '*', '?', '"', '<', '>', '|']),
        "Недопустимое имя для Windows"
    ));
    Ok(dir.join(s))
}
fn remote_child(dir: &str, s: &str) -> Result<String> {
    tr!(ensure!(valid_leaf(s), "Недопустимое имя на сервере"));
    Ok(format!("{}/{}", dir.trim_end_matches('/'), s))
}
fn sorted(path: String, mut entries: Vec<(String, Info)>) -> Directory {
    entries.sort_by(|a, b| {
        a.1.size
            .is_some()
            .cmp(&b.1.size.is_some())
            .then(a.0.cmp(&b.0))
    });
    Directory { path, entries }
}
fn check_disk(dir: &Path) -> Result<()> {
    tr!(ensure!(
        dir.is_absolute()
            && matches!(dir.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_))),
        "Укажите локальный путь с буквой диска"
    ));
    Ok(())
}
fn check_remote(dir: &str) -> Result<()> {
    tr!(ensure!(
        dir.starts_with('/') && dir.len() <= 4096 && !dir.chars().any(char::is_control),
        "Некорректный путь сервера"
    ));
    Ok(())
}
async fn local_list(path: String, change: Change) -> Result<Directory> {
    let dir = if path.is_empty() {
        let home = PathBuf::from(
            std::env::var_os("USERPROFILE").context(tr!("Папка пользователя недоступна"))?,
        );
        let downloads = home.join("Downloads");
        if fs::try_exists(&downloads).await? {
            downloads
        } else {
            home
        }
    } else {
        PathBuf::from(path)
    };
    check_disk(&dir)?;
    match change {
        Change::List => {}
        Change::Relocate { .. } | Change::Permissions(..) | Change::Link(..) => {
            tr!(bail!("Действие доступно на сервере"))
        }
        Change::Create(s) => fs::create_dir(local_child(&dir, &s)?).await?,
        Change::NewFile(s) => {
            fs::File::create_new(local_child(&dir, &s)?).await?;
        }
        Change::Rename(s, n) => {
            let from = local_child(&dir, &s)?;
            let to = local_child(&dir, &n)?;
            move_local(from, to).await?;
        }
        Change::Remove(s, folder) => {
            let file = local_child(&dir, &s)?;
            let m = fs::symlink_metadata(&file).await?;
            tr!(ensure!(folder == m.is_dir(), "Элемент изменился"));
            tokio::task::spawn_blocking(move || metadata::remove_local(&file)).await??;
        }
    }
    tokio::task::spawn_blocking(move || local_entries(dir)).await?
}
fn local_entries(dir: PathBuf) -> Result<Directory> {
    let mut rows = Vec::new();
    for row in std::fs::read_dir(&dir)? {
        let e = row?;
        let Ok(name) = e.file_name().into_string() else {
            continue;
        };
        if local_child(&dir, &name).is_err() {
            continue;
        }
        let Ok(meta) = e.metadata() else {
            continue;
        };
        if !(meta.is_dir() || meta.is_file() || meta.is_symlink()) {
            continue;
        }
        let info = metadata::local_info(&e.path(), &meta).unwrap_or(Info {
            size: meta.is_file().then_some(meta.len()),
            mode: None,
            link: false,
        });
        rows.push((name, info));
        tr!(ensure!(
            rows.len() <= MAX_ROWS,
            "В каталоге больше {MAX_ROWS} элементов"
        ));
    }
    Ok(sorted(
        dir.to_str()
            .context(tr!("Путь не представим в UTF-8"))?
            .to_owned(),
        rows,
    ))
}
async fn move_local(from: PathBuf, to: PathBuf) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        use std::os::windows::ffi::OsStrExt;
        let wide = |p: PathBuf| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        let (old, new) = (wide(from), wide(to));
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn MoveFileW(old: *const u16, new: *const u16) -> i32;
        }
        if unsafe { MoveFileW(old.as_ptr(), new.as_ptr()) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    })
    .await??;
    Ok(())
}
async fn free_name(s: &Remote, path: &str) -> Result<()> {
    match s.lstat(path).await {
        Ok(_) => tr!(bail!("Файл или папка с этим именем уже существует")),
        Err(Error::Status(status)) if status.status_code == StatusCode::NoSuchFile => Ok(()),
        Err(e) => Err(e.into()),
    }
}
async fn remote_list(s: &Remote, path: &str, change: Change) -> Result<Directory> {
    let dir = s
        .realpath(if path.is_empty() { "." } else { path })
        .await?
        .files
        .into_iter()
        .next()
        .context(tr!("Нет пути SFTP"))?
        .filename;
    check_remote(&dir)?;
    match change {
        Change::List => {}
        Change::Link(n, target) => {
            let p = remote_child(&dir, &n)?;
            free_name(s, &p).await?;
            metadata::create_link(s, p, target).await?;
        }
        Change::Permissions(n, bits) => {
            metadata::set_mode(s, &remote_child(&dir, &n)?, bits).await?
        }
        Change::Create(n) => {
            s.mkdir(remote_child(&dir, &n)?, FileAttributes::empty())
                .await?;
        }
        Change::NewFile(n) => {
            let path = remote_child(&dir, &n)?;
            free_name(s, &path).await?;
            let flags = OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE;
            let file = s.open(path, flags, FileAttributes::empty()).await?;
            s.close(file.handle).await?;
        }
        Change::Relocate {
            from,
            folder,
            names,
            cut,
        } => {
            tr!(ensure!(
                dir == path,
                "Папка изменилась или является ссылкой"
            ));
            relocate::apply(s, from, &dir, folder, names, cut).await?;
        }
        Change::Rename(a, b) => {
            let dest = remote_child(&dir, &b)?;
            free_name(s, &dest).await?;
            s.rename(remote_child(&dir, &a)?, dest).await?;
        }
        Change::Remove(n, folder) => {
            let path = remote_child(&dir, &n)?;
            if folder {
                s.rmdir(path).await?;
            } else {
                s.remove(path).await?;
            }
        }
    }
    let entries = remote_entries(s, &dir, false)
        .await?
        .into_iter()
        .map(|(name, attrs)| {
            (
                name,
                if attrs.is_symlink() {
                    Info::link()
                } else {
                    Info {
                        size: attrs.is_regular().then_some(attrs.len()),
                        link: false,
                        mode: attrs.permissions.map(|v| v & 0o7777),
                    }
                },
            )
        })
        .collect();
    Ok(sorted(dir, entries))
}
async fn remote_entries(
    s: &Remote,
    dir: &str,
    strict: bool,
) -> Result<Vec<(String, FileAttributes)>> {
    let h = s.opendir(dir).await?.handle;
    let list = async {
        let mut rows = Vec::new();
        let mut count = 0;
        loop {
            let batch = match s.readdir(&h).await {
                Err(Error::Status(status)) if status.status_code == StatusCode::Eof => break,
                other => other?.files,
            };
            if batch.is_empty() {
                break;
            }
            count += batch.len();
            tr!(ensure!(
                count <= MAX_ROWS + 2,
                "В каталоге больше {MAX_ROWS} элементов"
            ));
            for f in batch {
                if valid_leaf(&f.filename)
                    && (f.attrs.is_dir() || f.attrs.is_regular() || f.attrs.is_symlink())
                {
                    rows.push((f.filename, f.attrs));
                    tr!(ensure!(
                        rows.len() <= MAX_ROWS,
                        "В каталоге больше {MAX_ROWS} элементов"
                    ));
                } else if strict && !matches!(f.filename.as_str(), "." | "..") {
                    tr!(bail!("Неподдерживаемый элемент в {dir} · {}", f.filename));
                }
            }
        }
        Ok(rows)
    }
    .await;
    s.close(h).await?;
    list
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_ambiguous_names() {
        for n in [
            "..",
            "..\\x",
            "a/b",
            "C:x",
            "file:stream",
            "con.txt",
            "LPT1",
            "COM¹.txt",
            "x. ",
            "\u{202e}exe",
        ] {
            assert!(local_child(Path::new("C:\\Data"), n).is_err(), "{n}");
        }
        assert!(local_child(Path::new("C:\\Data"), "данные 1.bin").is_ok());
        assert_eq!(remote_child("/", "a").unwrap(), "/a");
    }
}
