//! Median and 95th percentile of a series of samples.

use serde::Serialize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Summary {
    pub median: f64,
    pub p95: f64,
    pub max: f64,
}

/// The value below which `share` (0..=1) of the samples lie, interpolated between the two nearest ones.
/// `sorted` must be in ascending order.
fn percentile(sorted: &[f64], share: f64) -> f64 {
    let Some(last) = sorted.len().checked_sub(1) else { return 0.0 };
    let at = share.clamp(0.0, 1.0) * last as f64;
    let (low, high) = (at.floor() as usize, at.ceil() as usize);
    sorted[low] + (sorted[high] - sorted[low]) * (at - low as f64)
}

pub fn summarize(samples: impl IntoIterator<Item = f64>) -> Summary {
    let mut sorted: Vec<f64> = samples.into_iter().filter(|value| value.is_finite()).collect();
    sorted.sort_by(f64::total_cmp);
    Summary { median: percentile(&sorted, 0.5), p95: percentile(&sorted, 0.95), max: sorted.last().copied().unwrap_or(0.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_median_and_p95_are_interpolated() {
        let summary = summarize((1..=100).map(f64::from));
        assert!((summary.median - 50.5).abs() < 1e-9);
        assert!((summary.p95 - 95.05).abs() < 1e-9);
        assert_eq!(summary.max, 100.0);
    }

    #[test]
    fn order_does_not_matter_and_bad_values_are_left_out() {
        let summary = summarize([3.0, f64::NAN, 1.0, 2.0]);
        assert_eq!(summary, Summary { median: 2.0, p95: 2.9, max: 3.0 });
    }

    #[test]
    fn nothing_measured_is_zero() {
        assert_eq!(summarize([]), Summary::default());
        assert_eq!(summarize([7.0]), Summary { median: 7.0, p95: 7.0, max: 7.0 });
    }
}
