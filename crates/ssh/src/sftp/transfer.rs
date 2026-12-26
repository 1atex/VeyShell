use super::{
    store::Offsets,
    tree::{Entry, Paths},
    *,
};
use futures_util::{StreamExt, stream};
use russh_sftp::{
    client::rawsession::PendingWrite,
    protocol::{OpenFlags, SftpHandle},
};
use std::{collections::VecDeque, io::SeekFrom, sync::Mutex, time::Instant};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
    sync::watch,
};
use veyra_i18n::tr;

const PIPE: usize = 4 * 1024 * 1024;
const MAX_PENDING: usize = 128;
type Writes = VecDeque<(PendingWrite, usize)>;
const SMALL: u64 = 512 * 1024;
const CHECKPOINT: u64 = 512 * 1024;
fn budget(latency: Duration) -> usize {
    match latency.as_millis() {
        0..=3 => 768 * 1024,
        4..=12 => 2 * 1024 * 1024,
        _ => PIPE,
    }
}
fn read_parallel(largest: usize, block: usize, handles: usize) -> usize {
    let size = largest.max(1);
    let requests = size.div_ceil(block);
    handles.min(PIPE / size).min(MAX_PENDING / requests).max(1)
}
fn window(block: usize, latency: Duration) -> usize {
    (budget(latency) / block).clamp(1, MAX_PENDING)
}

struct Reads {
    next: u64,
    end: u64,
    block: usize,
    free: usize,
}
impl Reads {
    fn issue(&mut self) -> Option<(u64, usize)> {
        let len = (self.end - self.next).min(self.block as u64) as usize;
        if len == 0 || len > self.free {
            return None;
        }
        let offset = self.next;
        self.next += len as u64;
        self.free -= len;
        Some((offset, len))
    }
    fn complete(&mut self, len: usize, first: usize) {
        self.free += len;
        if first < len {
            self.block = self.block.min(first.max(8192));
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Run,
    Pause,
    Cancel,
}
pub struct Control(watch::Sender<State>);
impl Control {
    pub fn pause(&self, yes: bool) {
        let _ = self.0.send(if yes { State::Pause } else { State::Run });
    }
    pub fn cancel(&self) {
        let _ = self.0.send(State::Cancel);
    }
}
pub struct Transfer {
    pub(super) id: u64,
    job: Arc<Record>,
    state: watch::Receiver<State>,
}
struct Stats {
    last: Instant,
    bytes: u64,
    fresh: u64,
    files: usize,
}
struct Batch<'a> {
    task: &'a Transfer,
    s: &'a Remote,
    out: &'a Events,
    offsets: Offsets,
    stats: Mutex<Stats>,
    total: u64,
    resume: bool,
}
impl Transfer {
    pub fn new(id: u64, job: Arc<Record>) -> (Control, Self) {
        let (tx, state) = watch::channel(State::Run);
        (Control(tx), Self { id, job, state })
    }
    fn check(&self) -> Result<()> {
        tr!(ensure!(
            *self.state.borrow() != State::Cancel && self.state.has_changed().is_ok(),
            "Передача прервана"
        ));
        Ok(())
    }
    pub(super) async fn ready(&self) -> Result<()> {
        if *self.state.borrow() == State::Pause {
            self.state.clone().wait_for(|v| *v != State::Pause).await?;
        }
        self.check()
    }
    pub(super) async fn run(self, s: &Remote, out: &Events) -> Update {
        let result = self.execute(s, out).await;
        if result.is_err() && *self.state.borrow() == State::Cancel {
            Update::Discarded(
                self.id,
                tree::discard(s, &self.job)
                    .await
                    .map_err(|e| format!("{e:#}")),
            )
        } else {
            Update::Finished(self.id, result.map_err(|e| format!("{e:#}")))
        }
    }
    async fn execute(&self, s: &Remote, out: &Events) -> Result<()> {
        let job = &self.job;
        let upload = job.spec.upload;
        let dest = job.paths("", false)?;
        self.ready().await?;
        let (existing, tree) = tokio::try_join!(
            tree::destination(s, &dest, upload),
            tree::scan(s, job, self)
        )?;
        self.ready().await?;
        let plan = merge::Plan::prepare(s, job, &tree, existing, self).await?;
        let mut files = 0;
        let mut largest_small = 0;
        let mut total = 0u64;
        let mut skipped = 0;
        for (i, e) in tree.iter().enumerate() {
            if plan.skip(i) {
                skipped += 1;
                continue;
            }
            if let Some(size) = e.size {
                files += 1;
                if size <= SMALL {
                    largest_small = largest_small.max(size as usize);
                }
                total = total
                    .checked_add(size)
                    .context(tr!("Слишком большой объём данных"))?;
            }
        }
        out.post(Event::Files(Update::Planning(
            self.id,
            files,
            tree.len() - files - skipped,
            total,
            skipped,
        )))
        .await?;
        self.ready().await?;
        let record = job.clone();
        let (tree, resume, offsets) = tokio::task::spawn_blocking(move || {
            let resume = record.prepare_snapshot(&tree)?;
            Ok::<_, anyhow::Error>((tree, resume, record.offsets()?))
        })
        .await??;
        let batch = Batch {
            task: self,
            s,
            out,
            total,
            resume,
            offsets,
            stats: Mutex::new(Stats {
                last: Instant::now(),
                bytes: 0,
                fresh: 0,
                files: 0,
            }),
        };
        let mut dirs = stream::FuturesUnordered::new();
        let mut level = 0;
        for (i, e) in tree.iter().enumerate() {
            if !e.is_dir() || plan.skip(i) {
                continue;
            }
            let depth = e.path.split_terminator('/').count();
            if level != depth {
                while let Some(result) = dirs.next().await {
                    result?;
                }
                level = depth;
            }
            self.ready().await?;
            dirs.push(tree::mkdir(s, job.paths(&e.path, true)?, upload, resume));
            if dirs.len() == s.parallel
                && let Some(result) = dirs.next().await
            {
                result?;
            }
        }
        while let Some(result) = dirs.next().await {
            result?;
        }
        // Large files own the whole request window. Small files share it.
        for small in [false, true] {
            let concurrency = if !small {
                1
            } else if upload {
                s.parallel
            } else {
                read_parallel(largest_small, s.read, s.read_handles)
            };
            let mut work = stream::FuturesUnordered::new();
            let mut error = None;
            for (i, e) in tree.iter().enumerate() {
                if !plan.skip(i)
                    && e.link.is_none()
                    && e.size.is_some_and(|size| (size <= SMALL) == small)
                {
                    work.push(batch.file(i, e));
                    if work.len() == concurrency
                        && let Some(Err(e)) = work.next().await
                    {
                        error = Some(e);
                        break;
                    }
                }
            }
            while let Some(result) = work.next().await {
                if let Err(e) = result {
                    error.get_or_insert(e);
                }
            }
            if let Some(err) = error {
                return Err(err);
            }
        }
        self.ready().await?;
        if tree.iter().any(|e| e.link.is_some()) {
            let targets = tree
                .iter()
                .enumerate()
                .filter(|(i, e)| plan.new_node(*i) && e.link.is_none())
                .map(|(_, e)| (e.path.as_str(), e.is_dir()))
                .collect();
            for (i, e) in tree.iter().enumerate() {
                if e.link.is_some() && plan.new_node(i) {
                    self.ready().await?;
                    metadata::copy_link(s, job, e, &targets, resume).await?;
                    batch.report(0, false, true)?;
                }
            }
        }
        for (i, e) in tree.iter().enumerate().rev() {
            if e.is_dir()
                && plan.new_node(i)
                && let Some(mode) = e.mode
            {
                self.ready().await?;
                metadata::apply(s, job.paths(&e.path, true)?, upload, mode).await?;
            }
        }
        self.ready().await?;
        plan.publish(s, job, &tree, resume, self).await
    }
}
impl Batch<'_> {
    fn report(&self, added: u64, resumed: bool, finished: bool) -> Result<()> {
        let mut stats = self.stats.lock().unwrap();
        stats.bytes += added;
        stats.files += usize::from(finished);
        if !resumed {
            stats.fresh += added;
        }
        let dt = stats.last.elapsed();
        if dt.as_millis() >= 125 {
            let rate = (stats.fresh as f64 / dt.as_secs_f64()) as u64;
            let event = Event::Files(Update::Progress {
                id: self.task.id,
                bytes: stats.bytes,
                total: self.total,
                rate,
                files: stats.files,
            });
            match self.out.tx.try_send(event) {
                Ok(()) => self.out.notify(),
                Err(std::sync::mpsc::TrySendError::Full(_)) => {}
                Err(std::sync::mpsc::TrySendError::Disconnected(_)) => tr!(bail!("Клиент закрыт")),
            }
            stats.fresh = 0;
            stats.last = Instant::now();
        }
        Ok(())
    }
    async fn file(&self, i: usize, entry: &Entry) -> Result<()> {
        self.task.ready().await?;
        let job = &self.task.job;
        let paths = job.paths(&entry.path, true)?;
        let upload = job.spec.upload;
        let total = entry.size.unwrap();
        let existing = if self.resume {
            tree::destination(self.s, &paths, upload).await?
        } else {
            None
        };
        let available = match &existing {
            None => 0,
            Some(dst) => {
                tr!(ensure!(
                    dst.link.is_none(),
                    "Временная копия заменена ссылкой"
                ));
                let size = dst
                    .size
                    .context(tr!("Временная копия заменена каталогом"))?;
                tr!(ensure!(size <= total, "Изменён размер временной копии"));
                size
            }
        };
        let start = if self.resume {
            self.offsets.resume_at(i, available)?
        } else {
            0
        };
        if start > 0 && (upload || start == total) {
            verify_staged_prefix(self.s, &paths, start).await?;
            self.report(start, true, false)?;
        }
        if existing.is_none() || start < total {
            let mut copy = Copy {
                batch: self,
                i,
                done: start,
                saved: start,
                total,
            };
            if upload {
                copy.upload(&paths, entry, existing.is_some()).await?;
            } else {
                copy.download(&paths, entry, existing.is_some()).await?;
            }
        }
        if let Some(mode) = entry.mode {
            metadata::apply(self.s, paths, upload, mode).await?;
        }
        self.report(0, false, true)
    }
}
struct Copy<'a> {
    batch: &'a Batch<'a>,
    i: usize,
    done: u64,
    saved: u64,
    total: u64,
}
impl Copy<'_> {
    fn checkpoint(&self, end: u64) -> bool {
        self.saved == 0 || end == self.total || end - self.saved >= CHECKPOINT
    }
    fn advance(&mut self, n: usize) -> Result<()> {
        self.done += n as u64;
        if self.checkpoint(self.done) {
            self.batch.offsets.save(self.i, self.done)?;
            self.saved = self.done;
        }
        self.batch.report(n as u64, false, false)
    }
    async fn upload(&mut self, p: &Paths, entry: &Entry, exists: bool) -> Result<()> {
        let s = self.batch.s;
        let mut file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(0x00200000)
            .open(&p.local)
            .await?;
        entry.matches_local(&file.metadata().await?)?;
        if self.done > 0 {
            file.seek(SeekFrom::Start(self.done)).await?;
        }
        let flags = if exists {
            OpenFlags::WRITE
        } else {
            OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE
        };
        let attrs = FileAttributes {
            permissions: Some(0o600),
            ..FileAttributes::empty()
        };
        let start = Instant::now();
        let h = s.open(p.remote.clone(), flags, attrs).await?.handle;
        let pending = self
            .send(&h, &mut file, window(s.write, start.elapsed()))
            .await;
        // All WRITE packets have been queued. CLOSE follows them on the wire,
        // while checkpoints still await successful replies in offset order.
        let (result, close) = tokio::join!(
            async {
                for (reply, n) in pending? {
                    reply.await?;
                    self.advance(n)?;
                }
                Ok::<_, anyhow::Error>(())
            },
            s.close(h)
        );
        result?;
        close?;
        entry.matches_local(&file.metadata().await?)?;
        tr!(ensure!(
            s.stat(p.remote.clone()).await?.attrs.size == Some(self.total),
            "Размер копии не совпал"
        ));
        Ok(())
    }
    async fn send(&mut self, h: &SftpHandle, file: &mut fs::File, limit: usize) -> Result<Writes> {
        let s = self.batch.s;
        let block = s.write;
        let mut pending = VecDeque::with_capacity(
            limit.min((self.total - self.done).div_ceil(block as u64) as usize),
        );
        let chunk = block * (128 * 1024 / block).clamp(1, 4);
        let mut buf = vec![0; (self.total - self.done).min(chunk as u64) as usize];
        let mut sent = self.done;
        while sent < self.total {
            self.batch.task.ready().await?;
            let n = (self.total - sent).min(buf.len() as u64) as usize;
            file.read_exact(&mut buf[..n]).await?;
            for chunk in buf[..n].chunks(block) {
                self.batch.task.ready().await?;
                pending.push_back((s.write_nowait(h, sent, chunk)?, chunk.len()));
                sent += chunk.len() as u64;
                if pending.len() == limit {
                    let (reply, n) = pending.pop_front().unwrap();
                    reply.await?;
                    self.advance(n)?;
                }
            }
        }
        Ok(pending)
    }
    async fn download(&mut self, p: &Paths, entry: &Entry, exists: bool) -> Result<()> {
        let s = self.batch.s;
        let mut file = fs::OpenOptions::new()
            .read(self.done > 0)
            .write(true)
            .create_new(!exists)
            .custom_flags(0x00200000)
            .open(&p.local)
            .await?;
        let m = file.metadata().await?;
        tr!(ensure!(
            m.is_file() && Entry::local(String::new(), &m)?.link.is_none(),
            "Неверный тип файла"
        ));
        let start = Instant::now();
        let h = s
            .open(p.remote.clone(), OpenFlags::READ, FileAttributes::empty())
            .await?
            .handle;
        let latency = start.elapsed();
        let result = async {
            if self.done > 0 {
                verify_prefix(s, &h, &mut file, self.done).await?;
                self.batch.report(self.done, true, false)?;
                file.seek(SeekFrom::Start(self.done)).await?;
            }
            self.receive(&h, &mut file, latency).await
        }
        .await;
        if let Err(e) = result {
            let _ = s.close(h).await;
            return Err(e);
        }
        // Poll in wire order so FSTAT is submitted before CLOSE on the same handle.
        let (attrs, close, local) = tokio::join!(biased; s.fstat(&h), s.close(&h), file.metadata());
        entry.matches_remote(&attrs?.attrs)?;
        close?;
        tr!(ensure!(
            local?.len() == self.total,
            "Размер копии не совпал"
        ));
        Ok(())
    }
    async fn receive(
        &mut self,
        h: &SftpHandle,
        file: &mut fs::File,
        latency: Duration,
    ) -> Result<()> {
        let s = self.batch.s;
        let mut block = s.read;
        if s.probe_read && latency.as_millis() <= 10 && self.total - self.done >= 1024 * 1024 {
            let data = match s.read(h, self.done, 128 * 1024).await {
                Ok(response) => response.data,
                Err(Error::Status(_)) => s.read(h, self.done, s.read as u32).await?.data,
                Err(e) => return Err(e.into()),
            };
            tr!(ensure!(
                !data.is_empty() && data.len() <= 128 * 1024,
                "Недопустимый размер ответа"
            ));
            block = data.len().max(8192);
            file.write_all(&data).await?;
            file.flush().await?;
            self.advance(data.len())?;
        }
        let mut reads = Reads {
            next: self.done,
            end: self.total,
            block,
            free: budget(latency),
        };
        let mut pending = stream::FuturesOrdered::new();
        while self.done < self.total {
            self.batch.task.ready().await?;
            while pending.len() < MAX_PENDING
                && let Some((offset, len)) = reads.issue()
            {
                pending.push_back(read_block(s, h, offset, len));
            }
            let (data, first) = pending.next().await.context(tr!("Нет запросов SFTP"))??;
            reads.complete(data.len(), first);
            file.write_all(&data).await?;
            if self.checkpoint(self.done + data.len() as u64) {
                file.flush().await?;
            }
            self.advance(data.len())?;
        }
        Ok(())
    }
}
pub(super) async fn read_block(
    s: &Remote,
    h: &SftpHandle,
    offset: u64,
    len: usize,
) -> Result<(Vec<u8>, usize)> {
    let mut data = s.read(h, offset, len as u32).await?.data;
    tr!(ensure!(
        !data.is_empty() && data.len() <= len,
        "Некорректная длина блока"
    ));
    let first = data.len();
    data.reserve_exact(len - first);
    while data.len() < len {
        let n = (len - data.len()).min(s.read);
        let rest = s.read(h, offset + data.len() as u64, n as u32).await?.data;
        tr!(ensure!(
            !rest.is_empty() && rest.len() <= n,
            "Неполный блок SFTP"
        ));
        data.extend_from_slice(&rest);
    }
    Ok((data, first))
}
async fn verify_staged_prefix(s: &Remote, p: &Paths, bytes: u64) -> Result<()> {
    let mut f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(0x00200000)
        .open(&p.local)
        .await?;
    let h = s
        .open(p.remote.clone(), OpenFlags::READ, FileAttributes::empty())
        .await?
        .handle;
    let result = verify_prefix(s, &h, &mut f, bytes).await;
    let close = s.close(h).await;
    result?;
    close?;
    Ok(())
}
async fn verify_prefix(s: &Remote, h: &SftpHandle, f: &mut fs::File, bytes: u64) -> Result<()> {
    let n = bytes.min(s.read.min(8192) as u64);
    let mut buf = vec![0; n as usize];
    let mut offsets = vec![0, (bytes - n) / 2, bytes - n];
    offsets.dedup();
    let mut samples = stream::iter(offsets.iter().copied())
        .map(|offset| read_block(s, h, offset, n as usize))
        .buffered(3);
    for &offset in &offsets {
        f.seek(SeekFrom::Start(offset)).await?;
        f.read_exact(&mut buf).await?;
        tr!(ensure!(
            buf == samples.next().await.unwrap()?.0,
            "Фрагменты не совпадают. Отмените задание и начните заново."
        ));
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_full_response_does_not_undo_short_read_adaptation() {
        let block = 128 * 1024;
        let mut reads = Reads {
            next: 0,
            end: 1048576,
            block,
            free: 2 * block,
        };
        assert_eq!(reads.issue(), Some((0, block)));
        assert_eq!(reads.issue(), Some((block as u64, block)));
        reads.complete(block, 32768);
        reads.complete(block, block);
        assert_eq!(reads.issue(), Some((2 * block as u64, 32768)));
        reads.complete(32768, 1);
        assert_eq!(reads.issue(), Some((2 * block as u64 + 32768, 8192)));
    }

    #[test]
    fn shorter_blocks_keep_outstanding_bytes_within_budget_after_resume() {
        let mut reads = Reads {
            next: 391,
            end: 391 + 65536 + 18001 + 3,
            block: 32768,
            free: 65536,
        };
        assert_eq!(reads.issue(), Some((391, 32768)));
        assert_eq!(reads.issue(), Some((391 + 32768, 32768)));
        assert_eq!(reads.issue(), None);
        reads.complete(32768, 18001);
        assert_eq!(reads.issue(), Some((391 + 65536, 18001)));
        assert_eq!(reads.issue(), Some((391 + 65536 + 18001, 3)));
        assert_eq!(reads.issue(), None);
        assert_eq!(reads.free, 32768 - 18001 - 3);
        reads.complete(32768, 32768);
        reads.complete(18001, 18001);
        reads.complete(3, 3);
        assert_eq!(reads.free, 65536);
    }

    async fn short_server(end: u64, cap: u32) -> Result<Remote> {
        use russh_sftp::{protocol::Data, server};
        struct ShortReads(u64, u32);
        impl server::Handler for ShortReads {
            type Error = StatusCode;
            fn unimplemented(&self) -> StatusCode {
                StatusCode::Failure
            }
            async fn read(
                &mut self,
                id: u32,
                _: SftpHandle,
                offset: u64,
                len: u32,
            ) -> Result<Data, StatusCode> {
                let data = (offset..offset + u64::from(len.min(self.1)))
                    .take_while(|&n| n < self.0)
                    .map(|n| n as u8)
                    .collect();
                Ok(Data { id, data })
            }
        }
        let (client, peer) = tokio::io::duplex(1024);
        server::run(peer, ShortReads(end, cap)).await;
        let s = Remote {
            raw: RawSftpSession::new(client),
            stale: AtomicBool::new(false),
            read: 32768,
            write: 32768,
            parallel: 1,
            read_handles: 1,
            probe_read: false,
            atomic_replace: false,
            fsync: false,
        };
        s.set_timeout(2);
        s.init().await?;
        Ok(s)
    }

    #[tokio::test]
    async fn repairs_short_reads_in_order_and_rejects_empty_data() -> Result<()> {
        let s = short_server(20, 3).await?;
        let h = SftpHandle::from("sample");
        let (data, first) = read_block(&s, &h, 5, 15).await?;
        assert_eq!(data, (5..20).collect::<Vec<_>>());
        assert_eq!(first, 3);
        assert!(read_block(&s, &h, 19, 2).await.is_err());
        assert!(read_block(&s, &h, 20, 1).await.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn resumed_download_checks_flushed_prefix_and_rejects_changes() -> Result<()> {
        const TOTAL: u64 = 1024 * 1024 + 19;
        let dir = tempfile::tempdir()?;
        let store = Store::new(dir.path().into(), "[host]:22", "user", "pin");
        let job = store.save(Spec {
            local: PathBuf::from("C:\\work"),
            remote: "/tmp".into(),
            name: "sample".into(),
            folder: false,
            merge: false,
            upload: false,
        })?;
        let (_control, task) = Transfer::new(1, job);
        let (tx, _rx) = std::sync::mpsc::sync_channel(4);
        let events = Events {
            tx,
            wake: Arc::new(|| {}),
            pending: Arc::new(AtomicBool::new(false)),
        };
        let mut file = fs::File::from_std(tempfile::tempfile()?);
        for end in [90_000, TOTAL] {
            let s = short_server(end, 18001).await?;
            let offsets = task.job.offsets()?;
            let start = offsets.read(0)?;
            let h = SftpHandle::from("sample");
            if start != 0 {
                verify_prefix(&s, &h, &mut file, start).await?;
            }
            file.seek(SeekFrom::Start(start)).await?;
            let batch = Batch {
                task: &task,
                s: &s,
                out: &events,
                offsets,
                stats: Mutex::new(Stats {
                    last: Instant::now(),
                    bytes: start,
                    fresh: 0,
                    files: 0,
                }),
                total: TOTAL,
                resume: start != 0,
            };
            let mut copy = Copy {
                batch: &batch,
                i: 0,
                done: start,
                saved: start,
                total: TOTAL,
            };
            let result = copy.receive(&h, &mut file, Duration::ZERO).await;
            if end < TOTAL {
                assert!(result.is_err());
                assert_eq!(batch.offsets.read(0)?, 32768);
            } else {
                result?;
                assert_eq!(batch.offsets.read(0)?, TOTAL);
            }
            assert!(batch.offsets.read(0)? <= file.metadata().await?.len());
        }
        file.rewind().await?;
        let mut data = vec![];
        file.read_to_end(&mut data).await?;
        assert!(data.into_iter().eq((0..TOTAL).map(|i| i as u8)));
        file.rewind().await?;
        file.write_all(&[1]).await?;
        let s = short_server(TOTAL, 18001).await?;
        let h = SftpHandle::from("sample");
        assert!(verify_prefix(&s, &h, &mut file, TOTAL).await.is_err());
        Ok(())
    }
    #[test]
    fn download_concurrency_respects_memory_handles_and_request_limits() {
        assert_eq!(read_parallel(0, 32768, 32), 32);
        assert_eq!(read_parallel(4096, 32768, 32), 32);
        assert_eq!(read_parallel(4096, 32768, 5), 5);
        assert_eq!(read_parallel(128 * 1024, 32768, 32), 32);
        assert_eq!(read_parallel(SMALL as usize, 131072, 32), 8);
        assert_eq!(read_parallel(128 * 1024, 8192, 32), 8);
        assert_eq!(read_parallel(65536, 1, 32), 1);
    }
    #[test]
    fn request_budget_respects_server_limits_and_latency() {
        assert_eq!(block_len(0, 0), 32768);
        assert!(block_len(131072, 32768) < 32768);
        assert_eq!(block_len(16384, 1024 * 1024), 16384);
        assert_eq!(block_len(u64::MAX, u64::MAX), 128 * 1024);
        for block in [1, 8192, 32768, 128 * 1024] {
            for ms in [0, 5, 50, 1000] {
                let w = window(block, Duration::from_millis(ms));
                assert!((1..=128).contains(&w));
                assert!(w * block <= PIPE);
            }
        }
        assert!(window(32768, Duration::ZERO) < window(32768, Duration::from_millis(40)));
    }
}
