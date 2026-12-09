use std::collections::HashMap;
use std::fmt::Write as _;
use std::future::Future;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

pub const UNTRACKED_ROUTE: &str = "<untracked>";

// Sub-logarithmic microsecond histogram:
// - Buckets 0..4 cover exact values 0, 1, 2, 3 us.
// - Exponents 2..24 (4 us up to 16,777,215 us ~= 16.78 s) each have 4 linear sub-buckets
//   (max relative bucket width <= 25%).
// - Final bucket holds overflow values >= 2^24 us.
const SUB_BITS: u32 = 2;
const SUB_COUNT: usize = 1 << SUB_BITS;
const MAX_EXP: u32 = 24;
const BUCKET_COUNT: usize = SUB_COUNT + ((MAX_EXP - SUB_BITS) as usize) * SUB_COUNT + 1;

tokio::task_local! {
    static CURRENT_ROUTE: Arc<str>;
}

pub fn untracked_route() -> Arc<str> {
    static UNTRACKED: OnceLock<Arc<str>> = OnceLock::new();
    Arc::clone(UNTRACKED.get_or_init(|| Arc::from(UNTRACKED_ROUTE)))
}

pub async fn scope_route<F: Future>(route: Arc<str>, future: F) -> F::Output {
    CURRENT_ROUTE.scope(route, future).await
}

pub fn current_route() -> Arc<str> {
    CURRENT_ROUTE
        .try_with(Arc::clone)
        .unwrap_or_else(|_| untracked_route())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum StoreLane {
    Writer,
    ReportWrite,
    ReportSnapshot,
    Report,
    Auth,
}

impl StoreLane {
    fn prefix(self) -> &'static str {
        match self {
            StoreLane::Writer => "",
            StoreLane::ReportWrite => "[report_write] ",
            StoreLane::ReportSnapshot => "[report_snapshot] ",
            StoreLane::Report => "[report] ",
            StoreLane::Auth => "[auth] ",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HistogramSummary {
    pub p50_us: u64,
    pub p95_us: u64,
    pub p99_us: u64,
    pub max_us: u64,
    pub total_us: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteMetricsSnapshot {
    pub route: String,
    pub count: u64,
    pub queue_wait: HistogramSummary,
    pub run_time: HistogramSummary,
}

#[derive(Debug, Clone)]
struct LogHistogram {
    buckets: [u64; BUCKET_COUNT],
    count: u64,
    max_us: u64,
    total_us: u64,
}

impl Default for LogHistogram {
    fn default() -> Self {
        Self {
            buckets: [0; BUCKET_COUNT],
            count: 0,
            max_us: 0,
            total_us: 0,
        }
    }
}

impl LogHistogram {
    fn record(&mut self, value_us: u64) {
        let index = bucket_index(value_us);
        self.buckets[index] = self.buckets[index].saturating_add(1);
        self.count = self.count.saturating_add(1);
        if value_us > self.max_us {
            self.max_us = value_us;
        }
        self.total_us = self.total_us.saturating_add(value_us);
    }

    fn summary(&self) -> HistogramSummary {
        if self.count == 0 {
            return HistogramSummary::default();
        }
        HistogramSummary {
            p50_us: self.percentile(50),
            p95_us: self.percentile(95),
            p99_us: self.percentile(99),
            max_us: self.max_us,
            total_us: self.total_us,
        }
    }

    fn percentile(&self, pct: u64) -> u64 {
        let target = (u128::from(self.count) * u128::from(pct))
            .div_ceil(100)
            .max(1);
        let mut seen: u128 = 0;
        for (index, &bucket_count) in self.buckets.iter().enumerate() {
            seen += u128::from(bucket_count);
            if seen >= target {
                if index >= BUCKET_COUNT - 1 {
                    return self.max_us;
                }
                return bucket_upper_us(index).min(self.max_us);
            }
        }
        self.max_us
    }
}

fn bucket_index(value_us: u64) -> usize {
    if value_us < SUB_COUNT as u64 {
        return value_us as usize;
    }
    let exp = 63 - value_us.leading_zeros();
    if exp >= MAX_EXP {
        return BUCKET_COUNT - 1;
    }
    let shift = exp - SUB_BITS;
    let sub = ((value_us >> shift) as usize) & (SUB_COUNT - 1);
    SUB_COUNT + ((exp - SUB_BITS) as usize) * SUB_COUNT + sub
}

fn bucket_upper_us(index: usize) -> u64 {
    if index < SUB_COUNT {
        return index as u64;
    }
    if index >= BUCKET_COUNT - 1 {
        return 1u64 << MAX_EXP;
    }
    let offset = index - SUB_COUNT;
    let exp = SUB_BITS + (offset / SUB_COUNT) as u32;
    let sub = (offset % SUB_COUNT) as u64;
    let shift = exp - SUB_BITS;
    let step = 1u64 << shift;
    let lower = ((SUB_COUNT as u64) + sub) << shift;
    lower + step - 1
}

#[derive(Default)]
struct RouteHistogram {
    queue_wait: LogHistogram,
    run_time: LogHistogram,
}

type RouteMap = HashMap<(StoreLane, Arc<str>), RouteHistogram>;

#[derive(Clone, Default)]
pub(crate) struct StoreMetrics {
    routes: Arc<Mutex<RouteMap>>,
}

impl StoreMetrics {
    pub(crate) fn record(
        &self,
        lane: StoreLane,
        route: Arc<str>,
        queue_wait: Duration,
        run_time: Duration,
    ) {
        let wait_us = duration_to_us(queue_wait);
        let run_us = duration_to_us(run_time);
        let mut map = self.routes.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = map.entry((lane, route)).or_default();
        entry.queue_wait.record(wait_us);
        entry.run_time.record(run_us);
    }

    pub(crate) fn snapshot(&self) -> Vec<RouteMetricsSnapshot> {
        let map = self.routes.lock().unwrap_or_else(PoisonError::into_inner);
        let mut rows: Vec<RouteMetricsSnapshot> = map
            .iter()
            .map(|((lane, route), hist)| RouteMetricsSnapshot {
                route: format!("{}{}", lane.prefix(), route),
                count: hist.run_time.count,
                queue_wait: hist.queue_wait.summary(),
                run_time: hist.run_time.summary(),
            })
            .collect();
        sort_snapshots(&mut rows);
        rows
    }

    pub(crate) fn reset(&self) {
        self.routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

fn duration_to_us(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

fn sort_snapshots(rows: &mut [RouteMetricsSnapshot]) {
    rows.sort_by(|left, right| {
        right
            .run_time
            .total_us
            .cmp(&left.run_time.total_us)
            .then_with(|| left.route.cmp(&right.route))
    });
}

fn format_ms(us: u64) -> String {
    format!("{:.2}ms", us as f64 / 1000.0)
}

pub fn format_table(rows: &[RouteMetricsSnapshot]) -> String {
    let mut sorted = rows.to_vec();
    sort_snapshots(&mut sorted);
    let route_width = sorted
        .iter()
        .map(|row| row.route.len())
        .max()
        .unwrap_or(5)
        .max(5);
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{:<route_width$}  {:>6}  {:>9}  {:>9}  {:>9}  {:>9}  {:>9}  {:>9}  {:>9}  {:>9}  {:>10}",
        "Route",
        "Count",
        "Wait p50",
        "Wait p95",
        "Wait p99",
        "Wait max",
        "Run p50",
        "Run p95",
        "Run p99",
        "Run max",
        "Run total",
    );
    let total_width = route_width + 2 + 6 + (2 + 9) * 8 + 2 + 10;
    for _ in 0..total_width {
        out.push('-');
    }
    out.push('\n');
    for row in &sorted {
        let _ = writeln!(
            out,
            "{:<route_width$}  {:>6}  {:>9}  {:>9}  {:>9}  {:>9}  {:>9}  {:>9}  {:>9}  {:>9}  {:>10}",
            row.route,
            row.count,
            format_ms(row.queue_wait.p50_us),
            format_ms(row.queue_wait.p95_us),
            format_ms(row.queue_wait.p99_us),
            format_ms(row.queue_wait.max_us),
            format_ms(row.run_time.p50_us),
            format_ms(row.run_time.p95_us),
            format_ms(row.run_time.p99_us),
            format_ms(row.run_time.max_us),
            format_ms(row.run_time.total_us),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn histogram_buckets_and_percentiles_are_monotonic_and_accurate() {
        let mut hist = LogHistogram::default();
        for value in [
            0u64, 1, 2, 3, 4, 7, 8, 10, 50, 100, 500, 1_000, 10_000, 500_000,
        ] {
            let idx = bucket_index(value);
            let upper = bucket_upper_us(idx);
            assert!(
                upper >= value,
                "bucket upper {upper} must cover value {value} (idx={idx})"
            );
            hist.record(value);
        }
        let summary = hist.summary();
        assert_eq!(summary.max_us, 500_000);
        assert!(summary.p50_us <= summary.p95_us);
        assert!(summary.p95_us <= summary.p99_us);
        assert!(summary.p99_us <= summary.max_us);
    }

    #[test]
    fn histogram_handles_overflow_above_sixteen_seconds() {
        let mut hist = LogHistogram::default();
        hist.record(20_000_000);
        let summary = hist.summary();
        assert_eq!(summary.p50_us, 20_000_000);
        assert_eq!(summary.p95_us, 20_000_000);
        assert_eq!(summary.p99_us, 20_000_000);
        assert_eq!(summary.max_us, 20_000_000);
        assert_eq!(summary.total_us, 20_000_000);
    }
}
