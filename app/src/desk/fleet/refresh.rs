use super::{Profile, Workspace, data::period};
use crate::desk::{
    access_route, journal,
    overview::{archive::Archive, sample_values},
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::UNIX_EPOCH,
};
use veyra_i18n::tr;
use veyra_ssh::monitor::fleet::{Link, Snapshot, Target};

const PARALLEL: usize = 4;
pub(super) type ResultMap = HashMap<usize, Result<Measurement, &'static str>>;

#[derive(Clone, Copy)]
pub(super) struct Measurement {
    pub ms: u64,
    pub values: [Option<f32>; 7],
    pub saved: bool,
    pub note: &'static str,
}

#[derive(Default)]
pub(super) struct Progress {
    pub done: AtomicUsize,
    pub stop: AtomicBool,
}

struct Job {
    profile: Profile,
    ids: Vec<usize>,
    link: Option<Link>,
}

pub(super) struct Batch {
    jobs: Vec<Job>,
    book: Vec<Profile>,
    recording: bool,
}

impl Batch {
    pub fn new(app: &Workspace, input: &[(usize, Profile)]) -> Self {
        let mut jobs: Vec<Job> = Vec::new();
        let mut accounts = HashMap::new();
        for (id, p) in input {
            let key = (&p.user, p.host.to_ascii_lowercase(), p.port);
            let index = *accounts.entry(key).or_insert_with(|| {
                let link = app
                    .tabs
                    .iter()
                    .filter(|t| t.is_online())
                    .filter(|t| {
                        t.monitor
                            .history
                            .as_ref()
                            .is_some_and(|s| crate::access::matches_account(&s.profile, p))
                    })
                    .filter_map(|t| {
                        t.session
                            .as_ref()
                            .filter(|s| !s.ended())
                            .map(|s| (t.files_only, s))
                    })
                    .min_by_key(|(files, _)| *files)
                    .map(|(_, session)| session.monitor.fleet.clone());
                jobs.push(Job {
                    profile: p.clone(),
                    ids: vec![],
                    link,
                });
                jobs.len() - 1
            });
            jobs[index].ids.push(*id);
        }
        Self {
            jobs,
            book: app.book.entries.clone(),
            recording: app.desk.notifications.recording,
        }
    }

    pub fn run(self, hours: u32, progress: &Progress, wake: impl Fn() + Sync) -> ResultMap {
        let book = &self.book;
        let recording = self.recording;
        let results = Mutex::new(HashMap::new());
        parallel(self.jobs, &progress.stop, |job| {
            let value = probe(
                job.link,
                &job.profile,
                book,
                hours,
                recording,
                &progress.stop,
            );
            let count = job.ids.len();
            results
                .lock()
                .unwrap()
                .extend(job.ids.into_iter().map(|id| (id, value)));
            progress.done.fetch_add(count, Ordering::Relaxed);
            wake();
        });
        results.into_inner().unwrap()
    }
}

fn parallel<T: Send>(items: Vec<T>, stop: &AtomicBool, process: impl Fn(T) + Sync) {
    let count = items.len().min(PARALLEL);
    let queue = Mutex::new(items.into_iter());
    std::thread::scope(|scope| {
        let worker = || {
            while !stop.load(Ordering::Relaxed) {
                let item = queue.lock().unwrap().next();
                let Some(item) = item else { break };
                process(item);
            }
        };
        for _ in 1..count {
            // The coordinator also drains the queue if a worker cannot start.
            let _ = std::thread::Builder::new()
                .name("fleet-ssh".into())
                .spawn_scoped(scope, worker);
        }
        worker();
    });
}

fn probe(
    link: Option<Link>,
    p: &Profile,
    book: &[Profile],
    hours: u32,
    recording: bool,
    stop: &AtomicBool,
) -> Result<Measurement, &'static str> {
    let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(tr!("Нет папки настроек"))?)
        .join("Veyra");
    let target = if let Some(link) = link {
        Target::Open(link)
    } else {
        let pins = root.join("known_hosts");
        let options = access_route::Options::read(p).map_err(|_| tr!("Проверьте параметры SSH"))?;
        let mut login = access_route::saved_login(p, options.method, pins.clone())
            .map_err(|_| tr!("Нужен вход в SSH"))?;
        login.proxy = options
            .connection_proxy(p)
            .map_err(|_| tr!("Проверьте параметры SSH"))?;
        login.jump = options
            .jump(book, &pins)
            .map_err(|_| tr!("Проверьте вход на шлюз"))?;
        Target::Temporary(Box::new(login))
    };
    let since = recording.then(|| journal::now().saturating_sub(period(hours)));
    let snapshot = target.collect(since, stop)?;
    if stop.load(Ordering::Relaxed) {
        return Err(tr!("Сбор остановлен"));
    }
    let archive = Archive::new(&root.join("history"), &p.user, &p.host, p.port);
    Ok(store(&archive, snapshot, recording))
}

fn store(archive: &Archive, snapshot: Snapshot, recording: bool) -> Measurement {
    let ms = snapshot
        .taken
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let values = sample_values(snapshot.current, Some(snapshot.previous));
    let mut note = "";
    let saved = recording && archive.record(ms, values).is_ok();
    if recording {
        match snapshot.history {
            Some(Ok(rows)) => {
                if archive.backfill(&rows, ms).is_err() {
                    note = tr!("Историю 24/7 не удалось сохранить.")
                }
            }
            Some(Err(())) => note = tr!("История 24/7 недоступна."),
            None => (),
        }
        if !saved {
            note = tr!("Не удалось записать замер в архив.")
        }
    }
    Measurement {
        ms,
        values,
        saved,
        note,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Barrier, time::Duration};
    use veyra_ssh::monitor::metrics::Sample;

    #[test]
    fn parallel_jobs_overlap_limit_workers_and_skip_cancelled_queue() {
        let stop = AtomicBool::new(false);
        let running = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let count = AtomicUsize::new(0);
        let barrier = Barrier::new(PARALLEL);
        parallel((0..17).collect(), &stop, |n| {
            let active = running.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(active, Ordering::SeqCst);
            if n < PARALLEL {
                barrier.wait();
            }
            running.fetch_sub(1, Ordering::SeqCst);
            count.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(peak.into_inner(), PARALLEL);
        assert_eq!(count.into_inner(), 17);
        stop.store(true, Ordering::Relaxed);
        parallel(vec![1, 2], &stop, |_| panic!("cancelled job started"));
    }

    #[test]
    fn snapshot_backfills_only_missing_history_and_obeys_recording() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let file = Archive::new(dir.path(), "test", "localhost", 22);
        let ms = 1_800_000_000_000;
        let snapshot = || Snapshot {
            previous: Sample {
                uptime: 1.,
                cores: 2,
                cpu_busy: 20,
                cpu_total: 90,
                ..Default::default()
            },
            current: Sample {
                uptime: 2.,
                cores: 2,
                cpu_busy: 45,
                cpu_total: 190,
                mem_total: 100,
                mem_available: 40,
                disk_total: 500,
                disk_used: 100,
                ..Default::default()
            },
            taken: UNIX_EPOCH + Duration::from_millis(ms),
            history: Some(Ok(vec![
                (ms - 600_000, [Some(50.); 7]),
                (ms - 300_000, [Some(90.); 7]),
            ])),
        };
        let single = store(&file, snapshot(), false);
        assert_eq!(&single.values[..3], &[Some(25.), Some(60.), Some(20.)]);
        assert!(!single.saved && file.read(ms, period(1))?.is_empty());
        file.record(ms - 300_000, [Some(42.); 7])?;
        assert!(store(&file, snapshot(), true).saved);
        let rows = file.read(ms, period(1))?;
        assert_eq!(
            rows.iter().map(|r| r.metrics[0].mean).collect::<Vec<_>>(),
            vec![50., 42., 25.]
        );
        Ok(())
    }
}
