use super::*;
use windows::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::Time::FileTimeToSystemTime,
};

pub(super) fn stamp(ms: u64) -> String {
    let ticks = ms.saturating_mul(10_000).saturating_add(116444736000000000);
    let time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut t = SYSTEMTIME::default();
    if unsafe { FileTimeToSystemTime(&time, &mut t) }.is_err() {
        return "—".into();
    }
    format!(
        "{:02}.{:02}  {:02}:{:02}",
        t.wDay, t.wMonth, t.wHour, t.wMinute
    )
}

#[derive(Default, Clone, Copy)]
pub(super) struct Bar {
    pub count: u64,
    pub avg: f64,
    pub min: f32,
    pub max: f32,
    pub complete: bool,
    pub slots: usize,
}
impl Bar {
    fn add(&mut self, v: overview::archive::Metric) {
        if self.count == 0 {
            self.min = v.min;
        }
        self.min = self.min.min(v.min);
        self.max = self.max.max(v.max);
        self.count += u64::from(v.count);
        self.avg += (f64::from(v.mean) - self.avg) * f64::from(v.count) / self.count as f64;
        self.slots += 1;
    }
}

#[derive(Default)]
pub(super) struct Report {
    pub bars: Vec<Bar>,
    pub total: Bar,
    pub slots: usize,
    pub p95: f32,
    pub before: Option<f32>,
    pub start: u64,
    pub resolution: u64,
    pub last: u64,
    pub peak: u64,
    pub high: usize,
}

impl Report {
    pub fn build(data: &[Bucket], at: u64, period: usize, k: usize) -> Self {
        let days = [1, 7, 30][period];
        let slots = 288 * days;
        let width = [1, 6, 24][period];
        let end = (at / STEP_MS + 1) * STEP_MS;
        let start = end.saturating_sub(slots as u64 * STEP_MS);
        let mut r = Self {
            bars: vec![Bar::default(); slots / width],
            slots,
            start,
            resolution: width as u64 * STEP_MS,
            ..Default::default()
        };
        let mut previous = Bar::default();
        let mut means = Vec::with_capacity(data.len().min(slots));
        for bucket in data {
            let v = bucket.metrics[k];
            if v.count == 0 || bucket.ms >= end {
                continue;
            }
            if bucket.ms < start {
                if days != 30 && bucket.ms >= start.saturating_sub(end - start) {
                    previous.add(v);
                }
                continue;
            }
            if r.total.count == 0 || v.max > r.total.max {
                r.peak = bucket.ms;
            }
            r.last = bucket.last_ms;
            if k <= 2 && v.mean >= 90. {
                r.high += 1;
            }
            means.push(v.mean);
            r.total.add(v);
            let i = ((bucket.ms - start) / r.resolution) as usize;
            r.bars[i].add(v);
        }
        if previous.slots > 0 {
            r.before = Some(previous.avg as f32);
        }
        if !means.is_empty() {
            let rank = means.len() - 1 - means.len() / 20;
            r.p95 = *means.select_nth_unstable_by(rank, f32::total_cmp).1;
        }
        for b in &mut r.bars {
            b.complete = b.slots == width;
        }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use overview::archive::Metric;
    #[test]
    fn periods_have_real_gaps_weighted_means_and_true_peaks() {
        let now = 1_800_000_000_000;
        let row = |age, mean, count| {
            let ms = now - STEP_MS * age;
            let mut b = Bucket {
                ms,
                first_ms: ms,
                last_ms: ms,
                ..Default::default()
            };
            b.metrics[0] = Metric {
                count,
                min: mean - 2.,
                mean,
                max: mean + 3.,
            };
            b
        };
        let data = [
            row(8640, 40., 1),
            row(2016, 20., 1),
            row(288, 30., 1),
            row(287, 95., 1),
            row(0, 15., 3),
        ];
        let day = Report::build(&data, now, 0, 0);
        assert_eq!(day.total.avg, 35.);
        assert_eq!(day.total.max, 98.);
        assert_eq!(day.p95, 95.);
        assert_eq!(day.total.count, 4);
        assert_eq!(day.high, 1);
        assert_eq!(day.before, Some(30.));
        assert_eq!(day.bars[1].count, 0);
        assert_eq!(day.bars[287].count, 3);
        let week = Report::build(&data, now, 1, 0);
        assert_eq!(week.bars.len(), 336);
        assert_eq!(week.total.count, 5);
        assert_eq!(week.before, Some(20.));
        let month = Report::build(&data, now, 2, 0);
        assert_eq!(month.bars.len(), 360);
        assert_eq!(month.total.count, 6);
        assert_eq!(month.before, None);
        assert_eq!(Report::build(&data, now, 2, 1).total.count, 0);
        assert_eq!(stamp(0), "01.01  00:00");
    }
}
