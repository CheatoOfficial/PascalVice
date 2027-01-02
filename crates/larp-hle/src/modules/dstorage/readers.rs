//! What the workers take from the processors, and which way the decoded
//! blocks go: a line for every five seconds in which they had requests, and
//! one where `LARP_SMOOTH_READERS` or `LARP_SMOOTH_LOADING` changed, so that
//! a line tells of one way only. The processors are full while the world
//! streams in, so what these threads use is missing elsewhere. How long the
//! title waited for them ([`super::waits`]) is told at the same times.

use super::{loader, waits};
use crate::modules::placement::cycles;
use std::cell::Cell;
use std::sync::atomic::{
    AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How a plain zlib block of up to 4 MB was served
/// ([`super::inflate_cache`]).
#[derive(Clone, Copy)]
pub(super) enum Way {
    /// Decoded right into a texture's buffer.
    InPlace,
    /// Decoded in the worker's own buffer and copied, not kept.
    Passed,
    /// Decoded into a block that the set keeps, and copied.
    Kept,
    /// Copied from the set.
    Found,
}

/// How long a line's time lasts.
const EVERY: Duration = Duration::from_secs(5);

/// How often each worker samples `QueryThreadCycleTime` while info logging is
/// active; span boundaries still sample immediately.
const CYCLE_SAMPLE_EVERY: Duration = Duration::from_millis(50);

fn pack_hint(ways: [bool; 2], deadline_ms: u64) -> u64 {
    let tag = 0b100_u64 | (u64::from(ways[0]) << 1) | u64::from(ways[1]);
    (deadline_ms << 3) | tag
}

/// Since the last line: the blocks and their bytes by [`Way`], the bytes read
/// from files, the requests, the cycles the workers ran, and the reads of
/// helpers that were lent a priority ([`super::loan`]).
struct State {
    blocks: [[AtomicU64; 2]; 4],
    read: AtomicU64,
    requests: AtomicU64,
    ran: AtomicU64,
    lent: AtomicU64,
    epoch: OnceLock<Instant>,
    /// Packed `(deadline_ms << 3) | tag`, where `tag == 0` means no span yet and
    /// `0b100 | (ways[0] << 1) | ways[1]` matches an active span's `ways`.
    hint: AtomicU64,
    span: Mutex<Option<Span>>,
    waits: &'static waits::Counts,
}

static STATE: State = State::new(&waits::COUNTS);

/// The time the next line is about: when it began, by the clock and by the
/// processors' counter, and with which of the two ways each.
#[derive(Clone, Copy)]
struct Span {
    since: Instant,
    clock: u64,
    ways: [bool; 2],
}

impl Span {
    fn over(&self, now: Instant, ways: [bool; 2]) -> bool {
        self.ways != ways || now.saturating_duration_since(self.since) >= EVERY
    }

    /// Cycles of threads as milliseconds of a processor: `clock` counts them
    /// at the same pace.
    fn ms(&self, ran: u64, now: Instant, clock: u64) -> f64 {
        let passed = clock.saturating_sub(self.clock).max(1) as f64;
        ran as f64 / passed * now.saturating_duration_since(self.since).as_secs_f64() * 1e3
    }
}

impl State {
    const fn new(waits: &'static waits::Counts) -> Self {
        Self {
            blocks: [const { [const { AtomicU64::new(0) }; 2] }; 4],
            read: AtomicU64::new(0),
            requests: AtomicU64::new(0),
            ran: AtomicU64::new(0),
            lent: AtomicU64::new(0),
            epoch: OnceLock::new(),
            hint: AtomicU64::new(0),
            span: Mutex::new(None),
            waits,
        }
    }

    fn went(&self, way: Way, bytes: usize) {
        let [blocks, all] = &self.blocks[way as usize];
        blocks.fetch_add(1, Relaxed);
        all.fetch_add(bytes as u64, Relaxed);
    }

    fn span_due(&self, now: Instant, ways: [bool; 2]) -> bool {
        let hint = self.hint.load(Acquire);
        let want_tag = 0b100_u64 | (u64::from(ways[0]) << 1) | u64::from(ways[1]);
        if (hint & 0b111) != want_tag {
            return true;
        }
        let Some(&epoch) = self.epoch.get() else {
            return true;
        };
        let now_ms = now.saturating_duration_since(epoch).as_millis() as u64;
        now_ms >= (hint >> 3)
    }

    fn next_with(
        &self,
        ways: [bool; 2],
        before: &Cell<Option<(Instant, u64)>>,
        mut sample_cycles: impl FnMut() -> Option<[u64; 2]>,
        sample_now: impl FnOnce() -> Instant,
        tell_loader: impl FnOnce(f64),
    ) {
        if !tracing::enabled!(tracing::Level::INFO) {
            return;
        }
        let now = sample_now();
        let due = self.span_due(now, ways);
        let prev = before.get();
        let need_cycles = due
            || prev.is_none_or(|(last_at, _)| {
                now.saturating_duration_since(last_at) >= CYCLE_SAMPLE_EVERY
            });
        let sampled = if need_cycles {
            let Some(sampled) = sample_cycles() else {
                return;
            };
            if let Some((_, prev_ran)) = prev {
                self.ran
                    .fetch_add(sampled[0].saturating_sub(prev_ran), Relaxed);
            }
            before.set(Some((now, sampled[0])));
            Some(sampled)
        } else {
            None
        };
        self.requests.fetch_add(1, Relaxed);
        if !due {
            return;
        }
        let [_, clock] = sampled.expect("due calls always sample cycles");
        // (Another worker at it does what there is to do.)
        let Ok(mut span) = self.span.try_lock() else {
            return;
        };
        if span.is_some_and(|span| !span.over(now, ways)) {
            return;
        }
        let ended = span.replace(Span {
            since: now,
            clock,
            ways,
        });
        let epoch = *self.epoch.get_or_init(|| now);
        let deadline_ms = now
            .checked_add(EVERY)
            .unwrap_or(now)
            .saturating_duration_since(epoch)
            .as_millis() as u64;
        self.hint.store(pack_hint(ways, deadline_ms), Release);
        let [requests, ran, read, lent] =
            [&self.requests, &self.ran, &self.read, &self.lent].map(|count| count.swap(0, Relaxed));
        let blocks = self
            .blocks
            .each_ref()
            .map(|way| way.each_ref().map(|count| count.swap(0, Relaxed)));
        let waits = self.waits.take();
        drop(span);
        let Some(ended) = ended else { return };
        let mb = |bytes: u64| bytes as f64 / 1e6;
        let [in_place, passed, kept, found] = blocks;
        let [readers, loading] = ended.ways;
        let ms = ended.ms(ran, now, clock);
        let seconds = now.saturating_duration_since(ended.since).as_secs_f64();
        let [queue, open, helpers_only] = waits.spent.map(|ns| ns as f64 / 1e6);
        let [worker, helper] = waits.ran;
        tracing::info!(
            readers,
            loading,
            seconds = format_args!("{seconds:.1}"),
            requests,
            read_mb = format_args!("{:.1}", mb(read)),
            in_place = in_place[0],
            in_place_mb = format_args!("{:.1}", mb(in_place[1])),
            passed = passed[0],
            passed_mb = format_args!("{:.1}", mb(passed[1])),
            kept = kept[0],
            kept_mb = format_args!("{:.1}", mb(kept[1])),
            found = found[0],
            found_mb = format_args!("{:.1}", mb(found[1])),
            cpu_ms = format_args!("{ms:.0}"),
            cpu_ms_per_served_mb = format_args!("{:.2}", per_served_mb(ms, &blocks)),
            // (Of these seconds: with any read not complete, with one that no
            // worker had, and with none but helpers still at one. Then the
            // longest queue, and how long a worker and a helper took for a read.)
            open_ms = format_args!("{open:.0}"),
            queue_ms = format_args!("{queue:.0}"),
            helpers_only_ms = format_args!("{helpers_only:.0}"),
            queue_most = waits.most[0],
            queue_most_mb = format_args!("{:.1}", mb(waits.most[1])),
            ran_p50_ms = format_args!("{:.2}", worker.p50),
            ran_p95_ms = format_args!("{:.2}", worker.p95),
            ran_max_ms = format_args!("{:.2}", worker.max),
            helped = helper.count,
            helped_p50_ms = format_args!("{:.2}", helper.p50),
            helped_p95_ms = format_args!("{:.2}", helper.p95),
            helped_max_ms = format_args!("{:.2}", helper.max),
            lent,
            "dstorage: what the workers did"
        );
        waits.tell(loading, seconds);
        tell_loader(seconds);
    }
}

/// Milliseconds of a processor for each MB of zlib blocks the title asked
/// for, whichever way they went. Not for each MB decoded: one way decodes a
/// block again that the other finds in the set, and that work would then make
/// its own figure smaller.
fn per_served_mb(ms: f64, ways: &[[u64; 2]; 4]) -> f64 {
    let bytes: u64 = ways.iter().map(|way| way[1]).sum();
    if bytes == 0 {
        0.0
    } else {
        ms / (bytes as f64 / 1e6)
    }
}

/// A block of `bytes` went `way`.
pub(super) fn went(way: Way, bytes: usize) {
    if !tracing::enabled!(tracing::Level::INFO) {
        return;
    }
    STATE.went(way, bytes);
}

/// `bytes` are read from a file.
pub(super) fn read(bytes: usize) {
    if !tracing::enabled!(tracing::Level::INFO) {
        return;
    }
    STATE.read.fetch_add(bytes as u64, Relaxed);
}

/// A helper's read was lent a priority.
pub(super) fn lent() {
    if !tracing::enabled!(tracing::Level::INFO) {
        return;
    }
    STATE.lent.fetch_add(1, Relaxed);
}

/// This worker is at its next request, `ways` being those of now: whether a
/// new block passes the set, and whether helpers are lent a priority. What it
/// ran since the one before is counted, its search for work included.
pub(super) fn next(ways: [bool; 2]) {
    if !tracing::enabled!(tracing::Level::INFO) {
        return;
    }
    thread_local! {
        static BEFORE: Cell<Option<(Instant, u64)>> = const { Cell::new(None) };
    }
    BEFORE.with(|before| {
        STATE.next_with(ways, before, cycles, Instant::now, loader::tell);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tracing::subscriber::Interest;

    #[derive(Clone)]
    struct Capture {
        info_enabled: bool,
        events: Arc<Mutex<Vec<String>>>,
    }

    impl Capture {
        fn new(info_enabled: bool) -> Self {
            Self {
                info_enabled,
                events: Arc::new(Mutex::new(Vec::new())),
            }
        }

        fn events(&self) -> Vec<String> {
            self.events.lock().unwrap().clone()
        }
    }

    impl tracing::Subscriber for Capture {
        fn register_callsite(&self, _: &'static tracing::Metadata<'static>) -> Interest {
            Interest::sometimes()
        }
        fn enabled(&self, meta: &tracing::Metadata<'_>) -> bool {
            self.info_enabled || *meta.level() < tracing::Level::INFO
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            let mut line = event.metadata().level().to_string();
            event.record(
                &mut |field: &tracing::field::Field, value: &dyn std::fmt::Debug| {
                    line.push_str(&format!(" {}={value:?}", field.name()));
                },
            );
            self.events.lock().unwrap().push(line);
        }
    }

    #[test]
    fn a_line_ends_after_five_seconds_or_where_the_way_changes() {
        let since = Instant::now();
        let span = Span {
            since,
            clock: 1000,
            ways: [true, true],
        };
        let at = |ms: u64| since + Duration::from_millis(ms);
        assert!(!span.over(at(0), [true, true]));
        assert!(!span.over(at(4999), [true, true]));
        assert!(span.over(at(5000), [true, true]));
        assert!(span.over(at(1), [false, true]));
        assert!(span.over(at(1), [true, false]));
        // Two workers that ran for a quarter of two seconds each.
        assert_eq!(span.ms(4000, at(2000), 9000), 1000.0);
        // A counter that stood still divides nothing by zero.
        assert!(span.ms(1, at(2000), 1000).is_finite());
    }

    /// The same ten requests of 1 MB: one block found in the set, or decoded
    /// again. The second costs more, and has to read so.
    #[test]
    fn a_block_decoded_again_does_not_flatter_the_way_that_does_it() {
        let found = per_served_mb(9.0 * 2.0, &[[0; 2], [0; 2], [9, 9_000_000], [1, 1_000_000]]);
        let again = per_served_mb(
            10.0 * 2.0,
            &[[4, 4_000_000], [5, 5_000_000], [1, 1_000_000], [0; 2]],
        );
        assert_eq!((found, again), (1.8, 2.0));
        assert_eq!(per_served_mb(3.0, &[[0; 2]; 4]), 0.0);
    }

    #[test]
    fn a_thread_s_own_cycles_only_grow() {
        let [ran, clock] = cycles().unwrap();
        std::hint::black_box((0..100_000u64).sum::<u64>());
        let [later, later_clock] = cycles().unwrap();
        assert!(later > ran && later_clock > clock);
    }

    #[test]
    fn next_skips_timing_syscalls_and_counters_when_info_is_disabled() {
        static COUNTS: waits::Counts = waits::Counts::new();
        let state = State::new(&COUNTS);
        let before = Cell::new(None);
        let base = Instant::now();
        let (mut cycle_calls, mut now_calls, mut tell_calls) = (0_usize, 0_usize, 0_usize);
        let log = Capture::new(false);
        let _guard = tracing::subscriber::set_default(log.clone());

        for i in 0..8 {
            state.next_with(
                [true, true],
                &before,
                || {
                    cycle_calls += 1;
                    Some([100, 1000])
                },
                || {
                    now_calls += 1;
                    base + Duration::from_secs(i * 6)
                },
                |_| tell_calls += 1,
            );
            next([true, true]);
        }

        assert_eq!((cycle_calls, now_calls, tell_calls), (0, 0, 0));
        assert_eq!(state.requests.load(Relaxed), 0);
        assert_eq!(state.ran.load(Relaxed), 0);
        assert!(state.span.lock().unwrap().is_none());
        assert!(before.get().is_none());
        assert!(log.events().is_empty());
    }

    #[test]
    fn next_amortizes_cycle_sampling_and_reports_clean_spans_when_info_is_enabled() {
        static COUNTS: waits::Counts = waits::Counts::new();
        let state = State::new(&COUNTS);
        let before = Cell::new(None);
        let base = Instant::now();
        let at = |ms: u64| base + Duration::from_millis(ms);
        let (cycle_calls, now_calls, tell_calls) =
            (Cell::new(0_usize), Cell::new(0_usize), Cell::new(0_usize));
        let counts = || (cycle_calls.get(), now_calls.get(), tell_calls.get());
        let ran_counter = Cell::new(1_000_u64);
        let clock_counter = Cell::new(10_000_u64);
        let log = Capture::new(true);
        let _guard = tracing::subscriber::set_default(log.clone());

        let step = |ms: u64, ways: [bool; 2]| {
            state.next_with(
                ways,
                &before,
                || {
                    cycle_calls.set(cycle_calls.get() + 1);
                    ran_counter.set(ran_counter.get() + 250);
                    clock_counter.set(clock_counter.get() + 1_000);
                    Some([ran_counter.get(), clock_counter.get()])
                },
                || {
                    now_calls.set(now_calls.get() + 1);
                    at(ms)
                },
                |_| tell_calls.set(tell_calls.get() + 1),
            );
        };

        // First call opens the initial span, resets counters, and samples cycles once.
        step(0, [true, true]);
        assert_eq!(counts(), (1, 1, 0));
        assert_eq!(state.requests.load(Relaxed), 0);

        // Rapid calls within CYCLE_SAMPLE_EVERY skip cycles() and the SPAN lock.
        for ms in 1..=10 {
            step(ms, [true, true]);
        }
        assert_eq!(counts(), (1, 11, 0));
        assert_eq!(state.requests.load(Relaxed), 10);
        assert!(log.events().is_empty());

        // Crossing CYCLE_SAMPLE_EVERY samples cycles() without ending the span.
        step(60, [true, true]);
        assert_eq!(counts(), (2, 12, 0));
        assert_eq!(state.ran.load(Relaxed), 250);
        assert!(log.events().is_empty());

        // Crossing 5 s ends the first span and emits one INFO event.
        step(5_000, [true, true]);
        assert_eq!(counts(), (3, 13, 1));
        assert_eq!(state.requests.load(Relaxed), 0);
        assert_eq!(log.events().len(), 1);
        assert!(log.events()[0].contains("requests=12"));
        assert!(log.events()[0].contains("readers=true"));
        assert!(log.events()[0].contains("loading=true"));

        // Changing `ways` ends the span immediately even before 5 s.
        step(5_100, [false, true]);
        assert_eq!(counts(), (4, 14, 2));
        assert_eq!(log.events().len(), 2);
        assert!(log.events()[1].contains("requests=1"));
    }

    #[test]
    fn next_toggles_cleanly_between_disabled_and_enabled_info_logging() {
        static COUNTS: waits::Counts = waits::Counts::new();
        let state = State::new(&COUNTS);
        let before = Cell::new(None);
        let base = Instant::now();
        let (mut cycle_calls, mut tell_calls) = (0_usize, 0_usize);

        let disabled = Capture::new(false);
        let guard = tracing::subscriber::set_default(disabled.clone());
        state.next_with(
            [true, false],
            &before,
            || {
                cycle_calls += 1;
                Some([100, 1_000])
            },
            || base,
            |_| tell_calls += 1,
        );
        assert_eq!((cycle_calls, tell_calls), (0, 0));
        drop(guard);

        let enabled = Capture::new(true);
        let _guard = tracing::subscriber::set_default(enabled.clone());
        state.next_with(
            [true, false],
            &before,
            || {
                cycle_calls += 1;
                Some([200, 2_000])
            },
            || base + Duration::from_millis(10),
            |_| tell_calls += 1,
        );
        state.next_with(
            [true, false],
            &before,
            || {
                cycle_calls += 1;
                Some([700, 4_000])
            },
            || base + Duration::from_millis(5_010),
            |_| tell_calls += 1,
        );
        assert_eq!((cycle_calls, tell_calls), (2, 1));
        assert_eq!(enabled.events().len(), 1);
    }
}
