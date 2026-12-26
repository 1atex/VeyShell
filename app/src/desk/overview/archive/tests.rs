use super::*;
use std::thread;

const T: u64 = 1_800_000_000_000;

fn account(dir: &Path) -> Archive {
    Archive::new(dir, "Project_User", "Example.Invalid", 2222)
}

fn values(x: f32) -> [Option<f32>; METRICS] {
    [Some(x); METRICS]
}

#[test]
fn persists_only_numeric_buckets_and_scopes_accounts() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().join("archive");
    let a = account(&dir);
    assert!(a.read(T, RETENTION_MS)?.is_empty());
    a.clear()?;
    a.record(T, [None; METRICS])?;
    assert!(!dir.exists());
    a.record(T + 900, values(20.))?;
    let path = a.path.clone();
    drop(a);
    let bytes = fs::read(&path)?;
    assert_eq!(bytes.len() as u64, HEADER + SIZE as u64);
    for private in ["project_user", "example.invalid"] {
        assert!(
            !path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains(private)
        );
        assert!(
            !String::from_utf8_lossy(&bytes)
                .to_ascii_lowercase()
                .contains(private)
        );
    }
    let a = Archive::new(&dir, "Project_User", "example.invalid", 2222);
    assert_eq!(a, account(&dir));
    assert_eq!(a.read(T + 900, STEP_MS)?.len(), 1);
    for other in [
        Archive::new(&dir, "project_user", "example.invalid", 2222),
        Archive::new(&dir, "Project_User", "example.invalid", 22),
        Archive::new(&dir, "Project_User", "other.invalid", 2222),
    ] {
        assert_ne!(other, a);
        assert!(other.read(T + 900, STEP_MS)?.is_empty());
        other.record(T, values(3.))?;
        other.clear()?;
    }
    assert_eq!(a.read(T + 900, STEP_MS)?[0].metrics[0].mean, 20.);
    Ok(())
}

#[test]
fn aggregates_each_counter_independently_across_sessions_and_handles_late_samples() -> io::Result<()>
{
    let temp = tempfile::tempdir()?;
    let a = account(temp.path());
    a.record(
        T + 200,
        [Some(10.), None, None, Some(0.), Some(-1.), None, Some(9.)],
    )?;
    drop(a);
    let b = account(temp.path());
    b.record(
        T + 50,
        [
            Some(30.),
            Some(101.),
            Some(0.),
            Some(500.),
            Some(f32::NAN),
            None,
            Some(f32::INFINITY),
        ],
    )?;
    b.record(T + STEP_MS, values(1.))?;
    b.record(T + 300, [Some(80.), None, None, None, None, None, None])?;
    assert!(b.read(T + 299, STEP_MS)?.is_empty());
    let rows = b.read(T + STEP_MS, RETENTION_MS)?;
    assert_eq!(rows.len(), 2);
    assert_eq!(
        (rows[0].ms, rows[0].first_ms, rows[0].last_ms),
        (T, T + 50, T + 300)
    );
    let stats = rows[0].metrics;
    assert_eq!(stats.map(|m| m.count), [3, 0, 1, 2, 0, 0, 1]);
    assert_eq!(
        stats[0],
        Metric {
            min: 10.,
            max: 80.,
            mean: 40.,
            count: 3
        }
    );
    assert_eq!(stats[3].mean, 250.);
    assert_eq!(stats[6].mean, 9.);
    assert_eq!(rows[1].ms, T + STEP_MS);
    assert_eq!(rows[1].metrics[0].count, 1);
    Ok(())
}

#[test]
fn wraps_after_thirty_days_and_erases_skipped_slots() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let a = account(temp.path());
    for i in [0, 1, 2, 4, SLOTS - 1, SLOTS, SLOTS + 3] {
        a.record(T + i * STEP_MS, values(10.))?;
    }
    let now = T + RETENTION_MS + 3 * STEP_MS;
    a.record(T + STEP_MS, values(99.))?;
    assert_eq!(fs::metadata(&a.path)?.len(), LIMIT);
    let rows = a.read(now, u64::MAX)?;
    assert_eq!(
        rows.iter()
            .map(|b| (b.ms - T) / STEP_MS)
            .collect::<Vec<_>>(),
        [4, SLOTS - 1, SLOTS, SLOTS + 3]
    );
    assert!(rows.iter().all(|b| b.metrics[0].count == 1));
    let bytes = fs::read(&a.path)?;
    assert!(
        bytes[HEADER as usize + SIZE..HEADER as usize + 3 * SIZE]
            .iter()
            .all(|&b| b == 0)
    );
    assert_eq!(a.read(now, 4 * STEP_MS)?.len(), 2);
    assert_eq!(a.read(now, 3 * STEP_MS)?.len(), 1);
    assert_eq!(a.read(now, 1)?.len(), 1);
    assert!(a.read(now, 0)?.is_empty());
    assert!(a.read(now + RETENTION_MS, u64::MAX)?.is_empty());
    a.record(now + RETENTION_MS, values(2.))?;
    assert_eq!(fs::metadata(&a.path)?.len(), HEADER + SIZE as u64);
    assert_eq!(a.read(now + RETENTION_MS, RETENTION_MS)?.len(), 1);
    Ok(())
}

#[test]
fn skips_damaged_slots_and_torn_tail_and_recovers_on_write() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let a = account(temp.path());
    for i in 0..3 {
        a.record(T + i * STEP_MS, values(4.))?;
    }
    let now = T + 2 * STEP_MS;
    let mut bytes = fs::read(&a.path)?;
    bytes[HEADER as usize + SIZE + 16] ^= 1;
    bytes.truncate(bytes.len() - 3);
    fs::write(&a.path, &bytes)?;
    let rows = a.read(now, RETENTION_MS)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].ms, T);
    a.record(now, values(8.))?;
    assert_eq!(a.read(now, RETENTION_MS)?.len(), 2);
    let f = File::options().write(true).open(&a.path)?;
    f.set_len(LIMIT * 2)?;
    a.record(now, values(6.))?;
    assert_eq!(f.metadata()?.len(), LIMIT);
    assert_eq!(a.read(now, STEP_MS)?[0].metrics[0].mean, 7.);
    for invalid in [&[0; 9][..], &[255; 64][..]] {
        fs::write(&a.path, invalid)?;
        assert!(a.read(u64::MAX, u64::MAX)?.is_empty());
        a.record(u64::MAX, values(13.))?;
        assert_eq!(a.read(u64::MAX, u64::MAX)?[0].metrics[0].mean, 13.);
    }
    Ok(())
}

#[test]
fn recovers_rotation_from_intact_slots_when_header_is_torn() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let a = account(temp.path());
    for i in [0, SLOTS - 1, SLOTS, SLOTS + 1] {
        a.record(T + i * STEP_MS, values(4.))?;
    }
    let now = T + RETENTION_MS + STEP_MS;
    let rows = a.read(now, RETENTION_MS)?;
    assert_eq!(rows.len(), 3);
    let mut broken = File::options().write(true).open(&a.path)?;
    broken.write_all(&[255; HEADER as usize])?;
    assert_eq!(a.read(now, RETENTION_MS)?, rows);
    a.record(now, values(6.))?;
    let bytes = fs::read(&a.path)?;
    assert_eq!(bytes[16..24], checksum(&bytes[..16]));
    let recovered = a.read(now, RETENTION_MS)?;
    assert_eq!(recovered[..2], rows[..2]);
    assert_eq!(recovered[2].metrics[0].mean, 5.);
    Ok(())
}

#[test]
fn fails_cleanly_on_contention_and_retries_with_a_fresh_handle() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let a = account(temp.path());
    a.record(T, values(1.))?;
    let busy = File::options().write(true).open(&a.path)?;
    busy.lock()?;
    assert_eq!(
        a.record(T, values(100.)).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    assert_eq!(
        a.read(T, STEP_MS).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    assert_eq!(a.clear().unwrap_err().kind(), io::ErrorKind::WouldBlock);
    drop(busy);
    a.record(T, values(9.))?;
    let rows = a.read(T, STEP_MS)?;
    assert_eq!(rows[0].metrics[0].count, 2);
    assert_eq!(rows[0].metrics[0].mean, 5.);
    Ok(())
}

#[test]
fn concurrent_tabs_merge_and_clear_without_resurrecting_old_samples() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let a = account(temp.path());
    let b = account(temp.path());
    thread::scope(|s| -> io::Result<()> {
        fn write(archive: &Archive, v: f32) -> io::Result<()> {
            for i in 0..100 {
                archive.record(T + i, values(v))?;
            }
            Ok(())
        }
        let one = s.spawn(|| write(&a, 10.));
        let two = s.spawn(|| write(&b, 30.));
        for _ in 0..10 {
            let rows = a.read(T + 100, STEP_MS)?;
            if let Some(row) = rows.first() {
                let count = row.metrics[0].count;
                assert!(count > 0 && row.metrics.iter().all(|m| m.count == count));
            }
        }
        one.join().unwrap()?;
        two.join().unwrap()?;
        Ok(())
    })?;
    let metric = a.read(T + 100, STEP_MS)?[0].metrics[0];
    assert_eq!(metric.count, 200);
    assert!((metric.mean - 20.).abs() < 0.0001);
    thread::scope(|s| -> io::Result<()> {
        let writer = s.spawn(|| -> io::Result<()> {
            for i in 0..50 {
                b.record(T + STEP_MS + i, values(5.))?;
            }
            Ok(())
        });
        a.clear()?;
        writer.join().unwrap()?;
        Ok(())
    })?;
    let now = T + STEP_MS + 100;
    assert!(a.read(now, RETENTION_MS)?.iter().all(|row| row.ms > T));
    b.clear()?;
    assert_eq!(fs::metadata(&a.path)?.len(), 0);
    a.record(now, values(80.))?;
    let rows = b.read(now, RETENTION_MS)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].metrics[0].count, 1);
    assert_eq!(rows[0].metrics[0].mean, 80.);
    Ok(())
}

#[test]
fn import_fills_only_missing_metrics_and_replays_safely() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let a = account(dir.path());
    assert_eq!(a.cursor(), None);
    let at = T + STEP_MS;
    let mut live = values(22.);
    live[3] = None;
    a.record(at, live)?;
    let records = [
        (T - RETENTION_MS, values(3.)),
        (T, values(11.)),
        (at, values(60.)),
        (at + 1, values(4.)),
    ];
    assert_eq!(a.backfill(&records, at)?, 2);
    assert_eq!(a.backfill(&records, at)?, 0);
    let rows = a.read(at, RETENTION_MS)?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].metrics[0].mean, 22.);
    assert_eq!(rows[1].metrics[3].mean, 60.);
    assert!(rows.iter().flat_map(|b| b.metrics).all(|m| m.count == 1));
    a.set_cursor(Some(at))?;
    assert_eq!(account(dir.path()).cursor(), Some(at));
    a.set_cursor(None)?;
    assert_eq!(a.cursor(), None);
    Ok(())
}
