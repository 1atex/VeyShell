use super::*;
use veyra_i18n::tr;

#[derive(Default)]
pub(super) struct Analysis {
    pub series: [Series; 7],
    pub pairs: [[Pair; 7]; 7],
    pub samples: usize,
    pub gaps: usize,
    pub seconds: f64,
}

#[derive(Default)]
pub(super) struct Series {
    pub n: usize,
    pub consecutive: usize,
    pub mean: f32,
    pub max: f32,
    pub min: f32,
    pub p95: f32,
    pub deviation: f32,
    pub slope: Option<f64>,
    pub r2: Option<f64>,
    pub anomaly: Option<String>,
    pub pressure: Option<String>,
    pub forecast: String,
    pub advice: String,
}

#[derive(Default, Clone, Copy)]
pub(super) struct Pair {
    pub r: Option<f64>,
    pub n: usize,
}

impl Pair {
    pub fn from_samples(a: &[f64], b: &[f64]) -> Self {
        let n = a.len();
        let r = if n >= 8 {
            kernel::correlation(a, b)
        } else {
            f64::NAN
        };
        Self {
            r: r.is_finite().then_some(r),
            n,
        }
    }
}

fn horizon(seconds: f64) -> String {
    if seconds < 60. {
        tr!(format!("{:.0} с", seconds.ceil()))
    } else if seconds < 3600. {
        tr!(format!("{:.0} мин", (seconds / 60.).ceil()))
    } else {
        tr!(format!("{:.1} ч", seconds / 3600.))
    }
}

fn forecast(
    k: usize,
    latest: f64,
    n: usize,
    elapsed: f64,
    slope: f64,
    r2: f64,
) -> Result<f64, &'static str> {
    if k != RAM && k != ROOT {
        return Err(tr!("Прогноз доступен для RAM и диска /"));
    }
    if latest >= 99.95 {
        return Err(tr!("Занято почти 100%"));
    }
    if n < 12 || elapsed < 60. {
        return Err(tr!("Нужно 12 замеров за минуту или дольше"));
    }
    if !slope.is_finite() || slope <= 0. || slope * elapsed < 0.05 {
        return Err(tr!("Заметного роста нет"));
    }
    if !r2.is_finite() || r2 < 0.8 {
        return Err(tr!("Неустойчивый тренд · R² ниже 0,80"));
    }
    let eta = (100. - latest) / slope;
    if eta > elapsed * 10. {
        return Err(tr!("Слишком мало истории для оценки срока"));
    }
    Ok(eta)
}

fn analyze(k: usize, times: &[f64], values: &[f64], start: usize) -> Series {
    let n = values.len();
    let mut s = Series {
        n,
        ..Default::default()
    };
    if n == 0 {
        s.forecast = tr!("Нет замеров").into();
        s.advice = tr!("Включите автоопрос или обновите данные").into();
        return s;
    }
    let all = kernel::stats(times, values);
    [s.mean, s.min, s.max, s.p95, s.deviation] = std::array::from_fn(|i| all[i] as f32);
    if start == n {
        s.forecast = tr!("Нет свежего замера").into();
        s.advice = tr!("Проверьте доступность метрики").into();
        return s;
    }
    // Never estimate a trend or baseline across a reboot, pause or missing value.
    let x = &values[start..];
    let t = &times[start..];
    s.consecutive = x.len();
    let tail = if start == 0 { all } else { kernel::stats(t, x) };
    let [_, _, _, _, _, slope, r2, z] = tail;
    let last = x[x.len() - 1];
    let elapsed = t[t.len() - 1] - t[0];
    s.slope = (x.len() >= 3 && slope.is_finite()).then_some(slope);
    s.r2 = (s.slope.is_some() && r2.is_finite()).then_some(r2);
    let prediction = forecast(k, last, x.len(), elapsed, slope, r2);
    s.forecast = match prediction {
        Ok(eta) => tr!(format!("До 100% ≈ {} при том же росте", horizon(eta))),
        Err(reason) => reason.into(),
    };
    if k <= ROOT && last >= 90. {
        let high = x.iter().rev().take_while(|&&v| v >= 90.).count();
        s.pressure = Some(if high >= 3 {
            tr!(format!("От 90% · {} замеров подряд", high))
        } else {
            tr!(format!("Высокая загрузка · {last:.1}%"))
        });
    }
    if x.len() >= 12 {
        let previous = &x[..x.len() - 1];
        let avg = previous.iter().sum::<f64>() / previous.len() as f64;
        let delta = last - avg;
        let floor = ANOMALY_FLOOR[k];
        if delta.abs() >= floor && (z.abs() >= 3. || previous.iter().all(|v| *v == previous[0])) {
            let kind = if delta > 0. {
                tr!("Всплеск")
            } else {
                tr!("Спад")
            };
            s.anomaly = Some(tr!(format!(
                "{kind} · обычно {}",
                value(k, Some(avg as f32))
            )));
        }
    }
    s.advice = if s.anomaly.is_some() || s.pressure.is_some() || prediction.is_ok() {
        [
            tr!("Проверьте процессы с высоким CPU"),
            tr!("Сверьте RSS процессов и swap"),
            tr!("Проверьте размер логов и слоёв Docker"),
            tr!("Проверьте входящий трафик и загрузки"),
            tr!("Проверьте исходящие передачи и бэкапы"),
            tr!("Проверьте чтение БД и резервные копии"),
            tr!("Проверьте запись логов и активность БД"),
        ][k]
    } else if x.len() < 12 {
        tr!("Для поиска аномалий нужно 12 замеров")
    } else {
        tr!("Сравните с соседними метриками")
    }
    .into();
    s
}

impl Trends {
    pub(super) fn recalculate(&mut self) {
        let start = self.window_start();
        let points = self.points.range(start..);
        let n = points.len();
        if n == 0 {
            self.analytics = Analysis::default();
            return;
        }
        let first = self.points[start].ms;
        let mut a = Analysis {
            samples: n,
            gaps: points.clone().filter(|p| p.gap).count(),
            seconds: (self.points.back().unwrap().ms - first) as f64 / 1000.,
            ..Default::default()
        };
        let mut x = Vec::with_capacity(n);
        let mut y = Vec::with_capacity(n);
        for i in 0..7 {
            x.clear();
            y.clear();
            let mut segment = 0;
            for p in points.clone() {
                if p.gap {
                    segment = x.len();
                }
                if let Some(v) = p.get(i) {
                    x.push((p.ms - first) as f64 / 1000.);
                    y.push(v as f64);
                } else {
                    segment = x.len();
                }
            }
            a.series[i] = analyze(i, &x, &y, segment);
            for j in 0..i {
                x.clear();
                y.clear();
                for p in points.clone() {
                    if let (Some(v), Some(w)) = (p.get(i), p.get(j)) {
                        x.push(v as f64);
                        y.push(w as f64);
                    }
                }
                let pair = Pair::from_samples(&x, &y);
                a.pairs[i][j] = pair;
                a.pairs[j][i] = pair;
            }
        }
        self.analytics = a;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn forecast_requires_sustained_growth_and_limits_extrapolation() {
        let t: Vec<_> = (0..=12).map(|i| 5. * i as f64).collect();
        let x: Vec<_> = t.iter().map(|t| 80. + t * 0.2).collect();
        let s = analyze(RAM, &t, &x, 0);
        assert!(s.forecast.starts_with("До 100%"));
        assert!(s.pressure.is_some());
        assert!(!analyze(RAM, &t, &x, 2).forecast.starts_with("До 100%"));
        assert!(forecast(ROOT, 50., 13, 60., 0.01, 1.).is_err());
        assert!(forecast(ROOT, 91., 13, 60., 0.2, 0.2).is_err());
    }
    #[test]
    fn constant_baseline_needs_meaningful_change() {
        let t: Vec<_> = (0..12).map(f64::from).collect();
        let mut x = [5.; 12];
        x[11] = 6.;
        assert!(analyze(CPU, &t, &x, 0).anomaly.is_none());
        x[11] = 42.;
        assert!(analyze(CPU, &t, &x, 0).anomaly.is_some());
        assert!(analyze(CPU, &t, &x, 5).anomaly.is_none());
        assert!(analyze(CPU, &t, &x, 12).anomaly.is_none());
    }
    #[test]
    fn aligned_pairs_and_last_segment() {
        let mut t = Trends::default();
        for i in 0..14 {
            let x = i as f32;
            t.points.push_back(Point::new(
                i * 5000,
                i == 12,
                [Some(x), Some(100. - x), None, None, None, None, None],
            ));
        }
        t.recalculate();
        assert_eq!(t.analytics.samples, 13);
        assert_eq!(t.analytics.gaps, 1);
        assert_eq!(t.analytics.pairs[CPU][RAM].n, 13);
        assert!(t.analytics.pairs[CPU][RAM].r.unwrap() < -0.999);
        assert_eq!(t.analytics.pairs[RX][RAM].n, 0);
        assert!(t.analytics.series[RAM].slope.is_none());
    }
}
