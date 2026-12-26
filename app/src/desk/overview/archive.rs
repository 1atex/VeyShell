use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub const STEP_MS: u64 = 300_000;
pub const RETENTION_MS: u64 = 30 * 86_400_000;
const SLOTS: u64 = RETENTION_MS / STEP_MS;
const METRICS: usize = 7;

#[derive(Clone, Debug)]
pub struct Archive {
    path: PathBuf,
    writer: Arc<Mutex<Option<File>>>,
}

impl PartialEq for Archive {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
    }
}
impl Eq for Archive {}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Metric {
    pub mean: f32,
    pub min: f32,
    pub max: f32,
    pub count: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bucket {
    pub ms: u64,
    pub first_ms: u64,
    pub last_ms: u64,
    pub metrics: [Metric; METRICS],
}

fn valid(i: usize, v: f32) -> bool {
    v.is_finite() && v >= 0. && (i >= 3 || v <= 100.)
}

impl Metric {
    fn add(&mut self, v: f32) {
        if self.count == 0 {
            self.min = v;
        }
        self.count += 1;
        self.min = self.min.min(v);
        self.max = self.max.max(v);
        let mean = self.mean as f64;
        self.mean = (mean + (v as f64 - mean) / self.count as f64) as f32;
    }
}

// v1: little-endian first and last sample times, seven (mean, min, max, count)
// tuples and a checksum. The aligned time is implicit in the slot address.
const SIZE: usize = 16 + 16 * METRICS + 8;
const HEADER: u64 = 24;
const LIMIT: u64 = HEADER + SLOTS * SIZE as u64;

fn checksum(bytes: &[u8]) -> [u8; 8] {
    Sha256::digest(bytes)[..8].try_into().unwrap()
}

impl Bucket {
    pub fn include(&mut self, ms: u64, values: [Option<f32>; METRICS]) {
        self.first_ms = self.first_ms.min(ms);
        self.last_ms = self.last_ms.max(ms);
        for (m, v) in self.metrics.iter_mut().zip(values) {
            if let Some(v) = v {
                m.add(v);
            }
        }
    }

    fn encode(&self) -> [u8; SIZE] {
        let mut bytes = [0; SIZE];
        bytes[..8].copy_from_slice(&self.first_ms.to_le_bytes());
        bytes[8..16].copy_from_slice(&self.last_ms.to_le_bytes());
        for (m, out) in self.metrics.iter().zip(bytes[16..].chunks_exact_mut(16)) {
            out[..4].copy_from_slice(&m.mean.to_le_bytes());
            out[4..8].copy_from_slice(&m.min.to_le_bytes());
            out[8..12].copy_from_slice(&m.max.to_le_bytes());
            out[12..].copy_from_slice(&m.count.to_le_bytes());
        }
        let check = checksum(&bytes[..SIZE - 8]);
        bytes[SIZE - 8..].copy_from_slice(&check);
        bytes
    }

    fn decode(bytes: &[u8], slot: u64) -> Option<Self> {
        let first_ms = u64::from_le_bytes(bytes[..8].try_into().ok()?);
        let last_ms = u64::from_le_bytes(bytes[8..16].try_into().ok()?);
        if first_ms > last_ms
            || first_ms / STEP_MS != slot
            || last_ms / STEP_MS != slot
            || bytes[SIZE - 8..] != checksum(&bytes[..SIZE - 8])
        {
            return None;
        }
        let mut metrics = [Metric::default(); METRICS];
        for (i, data) in bytes[16..].chunks_exact(16).enumerate() {
            let m = Metric {
                mean: f32::from_le_bytes(data[..4].try_into().ok()?),
                min: f32::from_le_bytes(data[4..8].try_into().ok()?),
                max: f32::from_le_bytes(data[8..12].try_into().ok()?),
                count: u32::from_le_bytes(data[12..].try_into().ok()?),
            };
            if !valid(i, m.min)
                || !valid(i, m.max)
                || !(m.min..=m.max).contains(&m.mean)
                || m.count == u32::MAX
                || (m.count == 0 && m.max != 0.)
            {
                return None;
            }
            metrics[i] = m;
        }
        Some(Self {
            ms: slot * STEP_MS,
            first_ms,
            last_ms,
            metrics,
        })
    }
}

// Start at offset zero for a fresh account, even late in a month. The newest
// slot identifies expired ranges to erase after a gap in monitoring.
struct Ring {
    base: u64,
    newest: u64,
}

impl Ring {
    fn load(file: &mut File, repair: bool) -> io::Result<Option<Self>> {
        let mut header = [0; HEADER as usize];
        if let Err(e) = file.read_exact(&mut header) {
            return if e.kind() == io::ErrorKind::UnexpectedEof {
                Ok(None)
            } else {
                Err(e)
            };
        }
        let base = u64::from_le_bytes(header[..8].try_into().unwrap());
        let newest = u64::from_le_bytes(header[8..16].try_into().unwrap());
        if base <= newest && newest <= u64::MAX / STEP_MS && header[16..] == checksum(&header[..16])
        {
            return Ok(Some(Self { base, newest }));
        }

        // A torn header need not discard the entire month. The newest valid
        // record's time and physical position determine the rotation.
        let mut recovered: Option<Self> = None;
        {
            let mut reader = io::BufReader::new(file.take(LIMIT - HEADER));
            let mut bytes = [0; SIZE];
            for index in 0..SLOTS {
                match reader.read_exact(&mut bytes) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
                    Err(e) => return Err(e),
                }
                let slot = u64::from_le_bytes(bytes[..8].try_into().unwrap()) / STEP_MS;
                if recovered.as_ref().is_none_or(|r| r.newest < slot)
                    && Bucket::decode(&bytes, slot).is_some()
                {
                    recovered = Some(Self {
                        base: (slot + SLOTS - index) % SLOTS,
                        newest: slot,
                    });
                }
            }
        }
        if repair && let Some(r) = &recovered {
            r.save(file)?;
        }
        Ok(recovered)
    }

    fn save(&self, file: &mut File) -> io::Result<()> {
        let mut header = [0; HEADER as usize];
        header[..8].copy_from_slice(&self.base.to_le_bytes());
        header[8..16].copy_from_slice(&self.newest.to_le_bytes());
        let check = checksum(&header[..16]);
        header[16..].copy_from_slice(&check);
        file.rewind()?;
        file.write_all(&header)
    }

    // At most two contiguous ranges, regardless of the file's actual size.
    fn ranges(&self, start: u64, count: u64, len: u64) -> [(u64, u64, u64); 2] {
        let slot = (start + SLOTS - self.base % SLOTS) % SLOTS;
        let first = count.min(SLOTS - slot);
        let range = |index: u64, n: u64, time: u64| {
            let offset = HEADER + index * SIZE as u64;
            (
                offset,
                (n * SIZE as u64).min(len.saturating_sub(offset)),
                time,
            )
        };
        [
            range(slot, first, start),
            range(0, count - first, start + first),
        ]
    }
}

// A stalled process must not block other accounts sharing the worker.
fn lock(mut acquire: impl FnMut() -> Result<(), fs::TryLockError>) -> io::Result<()> {
    let start = Instant::now();
    loop {
        match acquire() {
            Err(fs::TryLockError::WouldBlock) if start.elapsed() < Duration::from_millis(50) => {
                if start.elapsed() < Duration::from_micros(100) {
                    std::thread::yield_now()
                } else {
                    std::thread::sleep(Duration::from_millis(1))
                }
            }
            other => return other.map_err(Into::into),
        }
    }
}

impl Archive {
    pub fn new(dir: &Path, login: &str, host: &str, port: u16) -> Self {
        let digest = Sha256::new()
            .chain_update(login)
            .chain_update([0])
            .chain_update(host.to_ascii_lowercase())
            .chain_update(port.to_be_bytes())
            .finalize();
        Self {
            path: dir.join(format!("{}.vma1", hex::encode(digest))),
            writer: Arc::default(),
        }
    }

    pub fn reader(&self) -> Self {
        Self {
            path: self.path.clone(),
            writer: Arc::default(),
        }
    }

    pub fn record(&self, ms: u64, mut values: [Option<f32>; METRICS]) -> io::Result<()> {
        for (i, v) in values.iter_mut().enumerate() {
            *v = v.filter(|&x| valid(i, x));
        }
        if values.iter().all(Option::is_none) {
            return Ok(());
        }
        // Retain one handle per session. A failed operation closes the handle
        // and releases its lock, so the next sample can reopen the file.
        let mut writer = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        let mut file = match writer.take() {
            Some(file) => file,
            None => self.open_writer()?,
        };
        lock(|| file.try_lock())?;
        file.rewind()?;
        Self::update(&mut file, ms, values, false)?;
        file.unlock()?;
        *writer = Some(file);
        Ok(())
    }

    fn open_writer(&self) -> io::Result<File> {
        let open = || {
            File::options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&self.path)
        };
        match open() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                fs::create_dir_all(self.path.parent().unwrap())?;
                open()
            }
            other => other,
        }
    }

    pub fn alert_policy(&self) -> veyra_ssh::monitor::collector::Policy {
        let mut code = [0];
        File::open(self.path.with_extension("alerts1"))
            .ok()
            .and_then(|mut f| f.read_exact(&mut code).ok())
            .and_then(|_| veyra_ssh::monitor::collector::Policy::from_code(code[0]))
            .unwrap_or_default()
    }

    pub fn set_alert_policy(
        &self,
        policy: veyra_ssh::monitor::collector::Policy,
    ) -> io::Result<()> {
        fs::create_dir_all(self.path.parent().unwrap())?;
        fs::write(self.path.with_extension("alerts1"), [policy as u8])
    }

    pub fn cursor(&self) -> Option<u64> {
        let mut bytes = [0; 8];
        File::open(self.path.with_extension("sync1"))
            .ok()?
            .read_exact(&mut bytes)
            .ok()?;
        Some(u64::from_le_bytes(bytes))
    }

    pub fn set_cursor(&self, ms: Option<u64>) -> io::Result<()> {
        let path = self.path.with_extension("sync1");
        if let Some(ms) = ms {
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, ms.to_le_bytes())
        } else {
            match fs::remove_file(path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                result => result,
            }
        }
    }

    pub fn backfill(&self, rows: &[(u64, [Option<f32>; METRICS])], at: u64) -> io::Result<usize> {
        if rows.is_empty() {
            return Ok(0);
        }
        let mut file = self.open_writer()?;
        lock(|| file.try_lock())?;
        let mut count = 0;
        for &(ms, values) in rows {
            if ms > at || at / STEP_MS >= ms / STEP_MS + SLOTS {
                continue;
            }
            file.rewind()?;
            count += Self::update(&mut file, ms, values, true)? as usize;
        }
        Ok(count)
    }

    fn update(
        file: &mut File,
        ms: u64,
        mut values: [Option<f32>; METRICS],
        gaps_only: bool,
    ) -> io::Result<bool> {
        let slot = ms / STEP_MS;
        let mut len = file.metadata()?.len();
        if len > LIMIT {
            file.set_len(LIMIT)?;
            len = LIMIT;
        }
        let ring = match Ring::load(file, true)? {
            Some(r) if slot + SLOTS <= r.newest => return Ok(false),
            Some(mut r) if slot < r.newest + SLOTS => {
                if slot > r.newest {
                    for (offset, n, _) in r.ranges(r.newest + 1, slot - r.newest - 1, len) {
                        if n != 0 {
                            file.seek(SeekFrom::Start(offset))?;
                            io::copy(&mut io::repeat(0).take(n), file)?;
                        }
                    }
                    r.newest = slot;
                    r.save(file)?;
                }
                r
            }
            _ => {
                file.set_len(0)?;
                len = 0;
                let r = Ring {
                    base: slot,
                    newest: slot,
                };
                r.save(file)?;
                r
            }
        };
        let (offset, n, _) = ring.ranges(slot, 1, len)[0];
        let old = if n == SIZE as u64 {
            let mut bytes = [0; SIZE];
            file.seek(SeekFrom::Start(offset))?;
            file.read_exact(&mut bytes)?;
            Bucket::decode(&bytes, slot)
        } else {
            None
        };
        let mut bucket = old.unwrap_or(Bucket {
            ms: slot * STEP_MS,
            first_ms: ms,
            last_ms: ms,
            ..Default::default()
        });
        // Preserve the more frequent live measurements on every replay.
        if gaps_only {
            for (metric, value) in bucket.metrics.iter().zip(&mut values) {
                if metric.count > 0 {
                    *value = None;
                }
            }
            if values.iter().all(Option::is_none) {
                return Ok(false);
            }
        }
        bucket.include(ms, values);
        file.seek(SeekFrom::Start(offset))?;
        file.write_all(&bucket.encode())?;
        Ok(true)
    }

    /// Include the current UTC interval and round the window up to whole buckets.
    pub fn read(&self, now_ms: u64, span_ms: u64) -> io::Result<Vec<Bucket>> {
        let mut file = match File::open(&self.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            other => other?,
        };
        lock(|| file.try_lock_shared())?;
        let Some(ring) = Ring::load(&mut file, false)? else {
            return Ok(Vec::new());
        };
        let end = now_ms / STEP_MS + 1;
        let start = end
            .saturating_sub(span_ms.min(RETENTION_MS).div_ceil(STEP_MS))
            .max((ring.newest + 1).saturating_sub(SLOTS));
        let count = end.min(ring.newest + 1).saturating_sub(start);
        let ranges = ring.ranges(start, count, file.metadata()?.len());
        let mut bytes = Vec::with_capacity((ranges[0].1 + ranges[1].1) as usize);
        for (offset, n, _) in ranges {
            if n > 0 {
                file.seek(SeekFrom::Start(offset))?;
                let at = bytes.len();
                bytes.resize(at + n as usize, 0);
                file.read_exact(&mut bytes[at..])?;
            }
        }
        drop(file);
        let mut result = Vec::with_capacity(bytes.len() / SIZE);
        let mut at = 0;
        for (_, n, first) in ranges {
            for (slot, chunk) in (first..).zip(bytes[at..at + n as usize].chunks_exact(SIZE)) {
                if let Some(bucket) = Bucket::decode(chunk, slot)
                    && bucket.last_ms <= now_ms
                {
                    result.push(bucket);
                }
            }
            at += n as usize;
        }
        if result.len() < result.capacity() / 2 {
            result.shrink_to_fit();
        }
        Ok(result)
    }

    pub fn clear(&self) -> io::Result<()> {
        let file = match File::options().write(true).open(&self.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            other => other?,
        };
        lock(|| file.try_lock())?;
        file.set_len(0)
    }
}

#[cfg(test)]
mod tests;
