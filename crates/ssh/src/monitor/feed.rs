use super::*;
use std::{collections::VecDeque, sync::Arc};
use tokio::sync::Semaphore;
use veyra_i18n::tr;

const MAX_LINE: usize = 4096;
const MAX_CHARS: usize = 2048;
const MAX_BATCH: usize = 64 * 1024;
const MAX_ROWS: usize = 256;
const IN_FLIGHT: usize = 2;

fn docker_timestamp(bytes: &[u8]) -> bool {
    let pattern = b"0000-00-00T00:00:00";
    bytes.len() >= pattern.len()
        && bytes.iter().zip(pattern).all(|(&b, &p)| match p {
            b'0' => b.is_ascii_digit(),
            _ => b == p,
        })
}

#[derive(Default)]
struct Lines {
    pending: [Vec<u8>; 2],
    clipped: [bool; 2],
    stderr: Vec<u8>,
    rows: VecDeque<String>,
    bytes: usize,
    skipped: usize,
}
impl Lines {
    fn append(&mut self, stream: usize, data: &[u8]) {
        for part in data.split_inclusive(|b| *b == b'\n') {
            let end = part.ends_with(b"\n");
            let input = &part[..part.len() - usize::from(end)];
            let row = &mut self.pending[stream];
            let keep = input.len().min(MAX_LINE - row.len());
            row.extend_from_slice(&input[..keep]);
            self.clipped[stream] |= keep < input.len();
            if end {
                self.finish(stream);
            }
        }
    }
    fn finish(&mut self, stream: usize) {
        let bytes = &mut self.pending[stream];
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
        if bytes.is_empty() {
            return;
        }
        if stream == 1 && !docker_timestamp(bytes) {
            self.stderr.clone_from(bytes);
        }
        let mut line = services::clean(&String::from_utf8_lossy(bytes), MAX_CHARS + 1);
        bytes.clear();
        let mut clipped = std::mem::take(&mut self.clipped[stream]);
        if line.chars().count() > MAX_CHARS {
            line.pop();
            clipped = true;
        }
        if clipped {
            line.push('…');
        }
        if line.is_empty() {
            return;
        }
        while self.bytes + line.len() > MAX_BATCH || self.rows.len() >= MAX_ROWS {
            if let Some(old) = self.rows.pop_front() {
                self.bytes -= old.len();
                self.skipped += 1;
            }
        }
        self.bytes += line.len();
        self.rows.push_back(line);
    }
    async fn flush(
        &mut self,
        id: u64,
        out: &Events,
        slots: &Arc<Semaphore>,
        last: bool,
    ) -> Result<()> {
        if self.rows.is_empty() && self.skipped == 0 {
            return Ok(());
        }
        let permit = if last {
            slots.clone().acquire_owned().await?
        } else if let Ok(permit) = slots.clone().try_acquire_owned() {
            permit
        } else {
            return Ok(());
        };
        let event = Event::Monitor(Update::Lines(
            id,
            self.rows.drain(..).collect(),
            std::mem::take(&mut self.skipped),
            permit,
        ));
        self.bytes = 0;
        out.post(event).await
    }
}

pub(super) async fn run(
    ssh: &Ssh,
    out: &Events,
    mut rx: watch::Receiver<Option<LogQuery>>,
    os: &super::Platform<'_>,
) -> Result<()> {
    loop {
        let query = rx.borrow_and_update().clone();
        if let Some(q) = query {
            let result = read(ssh, out, &mut rx, &q, os).await;
            if rx.has_changed()? {
                continue;
            }
            out.post(Event::Monitor(Update::End(
                q.id,
                result.map_err(|e| format!("{e:#}")),
            )))
            .await?;
        }
        rx.changed().await?;
    }
}

async fn read(
    ssh: &Ssh,
    out: &Events,
    rx: &mut watch::Receiver<Option<LogQuery>>,
    q: &LogQuery,
    os: &super::Platform<'_>,
) -> Result<()> {
    let source = if matches!(q.source, Source::Journal) && os.freebsd(ssh).await? {
        &Source::Messages
    } else {
        &q.source
    };
    if rx.has_changed()? {
        return Ok(());
    }
    let priority = if matches!(source, Source::Messages | Source::Auth) {
        None
    } else {
        q.priority
    };
    let cmd = services::logs(source, q.follow, priority)?;
    let mut ch = open(ssh, &cmd).await?;
    let mut cancel = rx.clone();
    let seconds = if q.follow { 615 } else { 15 };
    let result = tokio::select! {
        biased;
        _=cancel.changed()=>Err(tr!(anyhow::anyhow!("Поток остановлен"))),
        r=timeout(Duration::from_secs(seconds),consume(&mut ch,out,q))=>r.context(tr!("Истекло время чтения журнала")).and_then(|v|v)
    };
    if result.is_err() {
        stop(&ch).await;
    }
    result
}

async fn consume(ch: &mut Channel<client::Msg>, out: &Events, q: &LogQuery) -> Result<()> {
    let mut lines = Lines::default();
    let slots = Arc::new(Semaphore::new(IN_FLIGHT));
    let mut code = None;
    let docker = matches!(q.source, Source::Docker(_));
    let mut next = Instant::now();
    loop {
        let msg = tokio::select! {
            biased;
            _=tokio::time::sleep_until(next), if !lines.rows.is_empty()=>{
                lines.flush(q.id,out,&slots,false).await?;
                next=Instant::now()+Duration::from_millis(200);
                continue;
            }
            msg=ch.wait()=>msg,
        };
        match msg {
            Some(ChannelMsg::Data { data }) => lines.append(0, &data),
            Some(ChannelMsg::ExtendedData { data, .. }) => {
                if docker {
                    lines.append(1, &data);
                } else {
                    let keep = data.len().min(MAX_LINE - lines.stderr.len());
                    lines.stderr.extend_from_slice(&data[..keep]);
                }
            }
            Some(ChannelMsg::ExitStatus { exit_status }) => code = Some(exit_status),
            Some(ChannelMsg::Failure) => tr!(bail!("Запуск чтения журнала запрещён")),
            Some(ChannelMsg::Close) | None => break,
            _ => {}
        }
    }
    lines.finish(0);
    lines.finish(1);
    lines.flush(q.id, out, &slots, true).await?;
    status(code, &lines.stderr)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn splits_utf8_and_separates_streams() {
        let mut lines = Lines::default();
        let bytes = "сервис\n".as_bytes();
        lines.append(0, &bytes[..3]);
        lines.append(1, b"err\n");
        lines.append(0, &bytes[3..]);
        assert_eq!(lines.rows, ["err", "сервис"]);
    }
    #[test]
    fn marks_both_character_and_byte_truncation() {
        let mut lines = Lines::default();
        let exact = "a".repeat(MAX_CHARS);
        lines.append(0, format!("{exact}\r\n{exact}b\n").as_bytes());
        lines.append(0, "я".repeat(MAX_LINE).as_bytes());
        lines.append(0, b"\nend\n");
        assert_eq!(lines.rows[0], exact);
        assert_eq!(lines.rows[1], format!("{exact}…"));
        assert_eq!(lines.rows[2], format!("{}…", "я".repeat(MAX_LINE / 2)));
        assert_eq!(lines.rows[3], "end");
    }
    #[test]
    fn docker_stderr_preserves_records_but_reports_only_cli_diagnostics() {
        let mut lines = Lines::default();
        lines.append(1, b"2026-01-02T03");
        lines.append(1, b":04:05.123456789Z app error\n");
        assert!(lines.stderr.is_empty());
        assert!(lines.rows[0].ends_with("app error"));
        lines.append(1, b"warning\nError from daemon: ");
        lines.append(1, b"no such container");
        lines.finish(1);
        let message = status(Some(1), &lines.stderr).unwrap_err().to_string();
        assert!(message.contains("no such container"));
        assert!(!message.contains("app error"));
    }
    #[tokio::test(flavor = "current_thread")]
    async fn two_queued_batches_hold_permits_and_overflow_is_counted() -> Result<()> {
        let (tx, rx) = std::sync::mpsc::sync_channel(4);
        let out = Events {
            tx,
            wake: Arc::new(|| {}),
            pending: Arc::default(),
        };
        let slots = Arc::new(Semaphore::new(IN_FLIGHT));
        let mut lines = Lines::default();
        for _ in 0..2 {
            lines.append(0, b"first\n");
            lines.flush(1, &out, &slots, false).await?;
        }
        assert_eq!(slots.available_permits(), 0);
        lines.append(0, b"third\n");
        lines.flush(1, &out, &slots, false).await?;
        assert_eq!(lines.rows, ["third"]);
        lines.append(0, &b"row\n".repeat(MAX_ROWS));
        drop(rx.try_recv()?);
        lines.flush(1, &out, &slots, true).await?;
        drop(rx.try_recv()?);
        let Event::Monitor(Update::Lines(1, rows, skipped, _)) = rx.try_recv()? else {
            bail!("Expected a log batch");
        };
        assert_eq!(rows.len(), MAX_ROWS);
        assert_eq!(skipped, 1);
        assert_eq!(lines.skipped, 0);
        Ok(())
    }
    #[test]
    fn bounds_bursts_and_unterminated_lines() {
        let mut lines = Lines::default();
        lines.append(0, &vec![b'a'; 200_000]);
        assert_eq!(lines.pending[0].len(), MAX_LINE);
        lines.append(0, b"\n");
        lines.append(0, &b"row\n".repeat(3000));
        assert_eq!(lines.rows.len(), MAX_ROWS);
        assert!(lines.bytes <= MAX_BATCH);
        assert_eq!(lines.skipped, 3001 - MAX_ROWS);
    }
}
