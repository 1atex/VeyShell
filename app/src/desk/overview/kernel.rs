fn pearson(xx: f64, xy: f64, yy: f64) -> f64 {
    if xx > 0. && yy > 0. {
        (xy / (xx.sqrt() * yy.sqrt())).clamp(-1., 1.)
    } else {
        f64::NAN
    }
}

/// Chronological samples at times in seconds. Returns mean, min, max, nearest-rank
/// p95, population sigma, slope per second, R² and the last sample's baseline z.
pub fn stats(t: &[f64], x: &[f64]) -> [f64; 8] {
    let n = x.len();
    if n == 0 || t.len() != n {
        return [f64::NAN; 8];
    }
    let last = n - 1;
    let (mut min, mut max) = (x[last], x[last]);
    // Keep means as offsets so a large constant does not erase small fluctuations.
    let (mut st, mut sx) = (0., 0.);
    for (&time, &value) in t.iter().zip(&x[..last]) {
        st += time - t[0];
        sx += value - x[0];
        min = min.min(value);
        max = max.max(value);
    }
    let newest = x[last] - x[0];
    let mt = (st + (t[last] - t[0])) / n as f64;
    let mx = (sx + newest) / n as f64;
    if !mt.is_finite() || !mx.is_finite() {
        return [f64::NAN; 8];
    }
    let baseline = sx / last.max(1) as f64;
    let (mut tt, mut tx, mut xx, mut previous) = (0., 0., 0., 0.);
    for (&time, &value) in t.iter().zip(&x[..last]) {
        let dt = (time - t[0]) - mt;
        let offset = value - x[0];
        let dx = offset - mx;
        tt += dt * dt;
        tx += dt * dx;
        xx += dx * dx;
        previous += (offset - baseline) * (offset - baseline);
    }
    let dt = (t[last] - t[0]) - mt;
    let dx = newest - mx;
    tt += dt * dt;
    tx += dt * dx;
    xx += dx * dx;

    let sigma = (xx / n as f64).sqrt();
    let slope = if tt > 0. { tx / tt } else { f64::NAN };
    let r = pearson(tt, tx, xx);
    let z = if last >= 2 && previous > 0. {
        (newest - baseline) / (previous / last as f64).sqrt()
    } else {
        f64::NAN
    };
    // ceil(0.95 * n) - 1, without rounding or multiplying n.
    let mut scratch = x.to_vec();
    let p95 = *scratch
        .select_nth_unstable_by(last - n / 20, f64::total_cmp)
        .1;
    [x[0] + mx, min, max, p95, sigma, slope, r * r, z]
}

/// Pearson correlation of aligned observations. Undefined results are NaN.
pub fn correlation(x: &[f64], y: &[f64]) -> f64 {
    let n = x.len();
    if n < 2 || n != y.len() {
        return f64::NAN;
    }
    let (mut sx, mut sy) = (0., 0.);
    for (&a, &b) in x.iter().zip(y) {
        sx += a - x[0];
        sy += b - y[0];
    }
    let (mx, my) = (sx / n as f64, sy / n as f64);
    let (mut xx, mut xy, mut yy) = (0., 0., 0.);
    for (&a, &b) in x.iter().zip(y) {
        let dx = (a - x[0]) - mx;
        let dy = (b - y[0]) - my;
        xx += dx * dx;
        xy += dx * dy;
        yy += dy * dy;
    }
    pearson(xx, xy, yy)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-12, "{actual} != {expected}");
    }

    #[test]
    fn irregular_timing_and_previous_population() {
        let t = [0., 1., 3., 6.];
        let x = [5., 1., 3., 7.];
        let s = stats(&t, &x);
        assert_eq!(&s[..4], &[4., 1., 7., 7.]);
        close(s[4], 5_f64.sqrt());
        close(s[5], 4. / 7.);
        close(s[6], 12. / 35.);
        close(s[7], 6_f64.sqrt());
        close(correlation(&t, &x), s[6].sqrt());
    }

    #[test]
    fn nearest_rank_on_both_sides_of_integer_rank() {
        for n in [19, 20, 21, 39, 40, 41] {
            let t: Vec<_> = (0..n).map(f64::from).collect();
            let x: Vec<_> = (1..=n).rev().map(f64::from).collect();
            let s = stats(&t, &x);
            assert_eq!(s[3], (0.95 * f64::from(n)).ceil());
            close(s[5], -1.);
            close(s[6], 1.);
            close(correlation(&x, &t), -1.);
        }
    }

    #[test]
    fn constant_values_and_duplicate_times() {
        let t = [0., 0., 1.];
        let s = stats(&t, &[0.1; 3]);
        assert_eq!(&s[4..6], &[0., 0.]);
        assert!(s[6].is_nan() && s[7].is_nan());
        assert!(correlation(&t, &[0.1; 3]).is_nan());
        let spike = stats(&t, &[2., 2., 9.]);
        close(spike[5], 7.);
        assert!(spike[7].is_nan());
        let same_time = stats(&[1.; 3], &[3., 2., 1.]);
        assert!(same_time[5].is_nan() && same_time[6].is_nan());
        close(same_time[7], -3.);
    }

    #[test]
    fn short_and_invalid_windows() {
        assert!(stats(&[], &[]).iter().all(|v| v.is_nan()));
        assert!(stats(&[0.], &[1., 2.]).iter().all(|v| v.is_nan()));
        assert!(stats(&[0., 1.], &[f64::NAN, 1.]).iter().all(|v| v.is_nan()));
        assert!(correlation(&[1., 2.], &[1.]).is_nan());
        assert!(correlation(&[1.], &[1.]).is_nan());
        let one = stats(&[42.], &[3.]);
        assert_eq!(&one[..5], &[3., 3., 3., 3., 0.]);
        assert!(one[5..].iter().all(|v| v.is_nan()));
        let two = stats(&[0., 0.5], &[2., 1.]);
        close(two[5], -2.);
        close(two[6], 1.);
        assert!(two[7].is_nan());
    }

    #[test]
    fn fractional_means_above_unit_resolution() {
        let base = 2_f64.powi(52);
        let t = [0., 1., 2., 3.];
        let x = [base, base + 1., base, base + 1.];
        let s = stats(&t, &x);
        close(s[4], 0.5);
        close(s[5], 0.2);
        close(s[6], 0.2);
        close(s[7], 2_f64.sqrt());
        close(correlation(&x, &t), 0.2_f64.sqrt());
    }
}
