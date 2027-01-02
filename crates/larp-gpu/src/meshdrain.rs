//! `LARP_MESH_DRAIN=<16-digit program hashes, comma-separated|all>[:n]`
//! (off by default): the graphics pipe is drained between the
//! direct mesh dispatches of the programs named (`crate::draw`'s
//! `State::dispatch_mesh`), so that at most `n` of them ([`EVERY`] if not
//! given) are in flight at once. What is drawn stays the same.
//!
//! Their indirect executions (`State::execute_indirect`'s) are drained before
//! too, each counted as the most records it may run. Inside one execution no
//! barrier can go: its records are in flight together, whatever `n` says
//! ([`before_indirect`] says how many that may be).
//!
//! A drain is one enhanced barrier ([`BARRIER`]), a global one: no texture
//! changes its layout, no target is touched. It is recorded right before a
//! dispatch, with everything for that one set. The layer records no D3D12
//! render pass and no bundle, the two places where it would not be allowed,
//! and does not start on a host without enhanced barriers.
//!
//! The dispatches are counted by host list, in the list's own state, and the
//! first one of a list is drained too: how many the list before it left in
//! flight is not known while lists are recorded side by side. Nothing but
//! these dispatches is counted: other draws may be in flight between.
//!
//! With the switch set, a test may change `n` while the title runs, and whose
//! dispatches are meant: a line `drain=<n>|off|default[@<programs>]` in the
//! file of `LARP_LIVE_SWITCHES` (`crate::live`), so that what each costs is
//! measured in one session. Without `@` they are the switch's own programs.

use std::sync::{LazyLock, OnceLock};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;

use crate::host::HostList;

/// The dispatches to a drain where the switch does not say: the value most of
/// the hang tests ran with.
const EVERY: u32 = 1;

/// The stages the barrier waits for, and those it holds back: both are the
/// ones before the rasterizer (the mesh stage is of these) and the pixel
/// stage. With the pixel stage alone after it a driver may let the next mesh
/// waves start and hold only their pixels back, which drains nothing.
const STAGES: D3D12_BARRIER_SYNC =
    D3D12_BARRIER_SYNC(D3D12_BARRIER_SYNC_VERTEX_SHADING.0 | D3D12_BARRIER_SYNC_PIXEL_SHADING.0);

/// Unordered access on both sides: a write after a write, which has to wait
/// whatever a driver makes of reads; and no target's access, whose caches
/// would be written back each time.
static BARRIER: D3D12_GLOBAL_BARRIER = D3D12_GLOBAL_BARRIER {
    SyncBefore: STAGES,
    SyncAfter: STAGES,
    AccessBefore: D3D12_BARRIER_ACCESS_UNORDERED_ACCESS,
    AccessAfter: D3D12_BARRIER_ACCESS_UNORDERED_ACCESS,
};

#[derive(Debug, PartialEq, Eq)]
struct Drain {
    programs: Vec<String>,
    every: u32,
}

impl Drain {
    /// The switch's value, and what of it is neither a hash nor a count.
    fn read(value: &str) -> (Option<Drain>, Vec<String>) {
        if matches!(value.trim().to_ascii_lowercase().as_str(), "0" | "off") {
            return (None, Vec::new());
        }
        let (list, count) = value
            .split_once(':')
            .map_or((value, None), |(list, n)| (list, Some(n.trim())));
        let words = list
            .split(',')
            .map(|w| w.trim().to_ascii_lowercase())
            .filter(|w| !w.is_empty());
        let (programs, mut other): (Vec<_>, Vec<_>) = words.partition(|w| is_program(w));
        let every = count.map_or(EVERY, |n| {
            n.parse().ok().filter(|&n| n != 0).unwrap_or_else(|| {
                other.push(format!(":{n}"));
                EVERY
            })
        });
        (
            (!programs.is_empty()).then_some(Drain { programs, every }),
            other,
        )
    }
}

/// Whether a word names a program: its 16 digits, or `all`.
fn is_program(word: &str) -> bool {
    word == "all" || word.len() == 16 && word.bytes().all(|b| b.is_ascii_hexdigit())
}

fn has(programs: &[String], program: &str) -> bool {
    programs.iter().any(|p| p == "all" || p == program)
}

static DRAIN: LazyLock<Option<Drain>> = LazyLock::new(|| {
    let (drain, other) = Drain::read(&std::env::var("LARP_MESH_DRAIN").ok()?);
    if !other.is_empty() {
        tracing::warn!(
            ?other,
            "mesh drain (LARP_MESH_DRAIN): neither a 16-digit hash nor a count from 1; left out"
        );
    }
    if let Some(d) = &drain {
        tracing::info!(
            programs = ?d.programs,
            most_in_flight = d.every,
            "mesh drain (LARP_MESH_DRAIN): these programs' mesh dispatches have the graphics pipe drained between them"
        );
    }
    drain
});

/// Whether the switch is set (one load of a set-once value); at the first
/// call, at the start, it is said.
#[inline]
pub(crate) fn on() -> bool {
    DRAIN.is_some()
}

/// What a test asked for in place of the switch's own count: [`OWN`], [`OFF`]
/// or a count.
static ASKED: AtomicU32 = AtomicU32::new(OWN);
const OWN: u32 = 0;
const OFF: u32 = u32::MAX;

/// The programs a test's file has named so far, each list once and there for
/// good, so that a dispatch reads them without a lock.
static NAMED: [OnceLock<Vec<String>>; 8] = [const { OnceLock::new() }; 8];
/// Which of [`NAMED`] goes now, counted from 1; 0 for the switch's own.
static WHICH: AtomicU32 = AtomicU32::new(0);

/// What the last `drain=` line of a test's file asks for, if it says so: the
/// count, and the programs if it names any. A line with a word that is
/// neither is left out whole.
fn line(text: &str) -> Option<(u32, Option<Vec<String>>)> {
    text.lines().rev().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        if !name.trim().eq_ignore_ascii_case("drain") {
            return None;
        }
        let value = value.to_ascii_lowercase();
        let (count, programs) = value.split_once('@').map_or((&*value, None), |(n, p)| (n, Some(p)));
        let count = match count.trim() {
            "default" => OWN,
            "off" | "0" => OFF,
            n => n.parse().ok().filter(|&n| n != OWN && n != OFF)?,
        };
        let programs = match programs {
            None => None,
            Some(p) => {
                let words: Vec<String> = p.split(',').map(|w| w.trim().to_owned()).collect();
                if !words.iter().all(|w| is_program(w)) {
                    return None;
                }
                Some(words)
            }
        };
        Some((count, programs))
    })
}

/// Where `programs` is in `named`, counted from 1: put there if it is new,
/// `None` with no room left.
fn place(named: &[OnceLock<Vec<String>>], programs: &[String]) -> Option<u32> {
    let i = named.iter().position(|n| n.get_or_init(|| programs.to_vec()) == programs)?;
    u32::try_from(i + 1).ok()
}

/// A test's file was read: what it asks for goes from the next dispatch on.
/// Nothing without the switch.
pub(crate) fn asked(text: &str) {
    let (Some(drain), Some((n, programs))) = (DRAIN.as_ref(), line(text)) else { return };
    let which = match &programs {
        None => 0,
        Some(p) => {
            let Some(which) = place(&NAMED, p) else {
                tracing::warn!("mesh drain (LARP_MESH_DRAIN): too many lists of programs in one session; line left out");
                return;
            };
            which
        }
    };
    let whose = WHICH.swap(which, Relaxed) != which;
    if ASKED.swap(n, Relaxed) != n || whose {
        let now = match n {
            OWN => drain.every.to_string(),
            OFF => "off".to_owned(),
            n => n.to_string(),
        };
        tracing::info!(
            most_in_flight = now,
            programs = ?programs.as_ref().unwrap_or(&drain.programs),
            "mesh drain (LARP_MESH_DRAIN): changed by the live switches"
        );
    }
}

/// The programs that are meant now.
fn programs(own: &Drain) -> &[String] {
    (WHICH.load(Relaxed) as usize)
        .checked_sub(1)
        .and_then(|i| NAMED.get(i)?.get())
        .unwrap_or(&own.programs)
}

/// The count that goes now, for a switch that says `own`; `None` for no
/// drains.
fn every(own: u32, asked: u32) -> Option<u32> {
    match asked {
        OWN => Some(own),
        OFF => None,
        n => Some(n),
    }
}

/// Since the start: dispatches of the programs named, and drains.
static DISPATCHES: AtomicU64 = AtomicU64::new(0);
static DRAINS: AtomicU64 = AtomicU64::new(0);

/// Whether `records` dispatches of list `list` are drained before, and what
/// is to be kept for the next: `last` is the list of the dispatch before them
/// and the dispatches of it since its last drain.
fn step(last: (u64, u32), list: u64, every: u32, records: u32) -> (bool, (u64, u32)) {
    let out = last.1.saturating_add(records);
    if last.0 != list || out > every {
        (true, (list, records))
    } else {
        (false, (list, out))
    }
}

/// Right before a direct mesh dispatch of the programs `hashes` on `list`:
/// the drain if one is due. `last` goes with the list ([`step`]'s), so that
/// it stays right when another thread goes on recording it.
pub(crate) fn before<'a>(
    list: &HostList,
    last: &mut (u64, u32),
    hashes: impl Iterator<Item = &'a str>,
) {
    drain_before(list, last, hashes, 1);
}

/// Right before an indirect execution of at most `most` mesh dispatches: the
/// drain if one is due. They count as that many, whatever the count buffer
/// holds. No barrier goes between the records of one execution: with more
/// than one of them, that many may be in flight at once, whatever the switch
/// says. The number of the first execution is said once for each program (the
/// first 16).
pub(crate) fn before_indirect<'a>(
    list: &HostList,
    last: &mut (u64, u32),
    hashes: impl Iterator<Item = &'a str>,
    most: u32,
) {
    let Some(program) = drain_before(list, last, hashes, most.max(1)) else {
        return;
    };
    static SAID_FULL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if SAID_FULL.load(Relaxed) {
        return;
    }
    static SAID: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let Ok(mut said) = SAID.lock() else { return };
    if said.len() >= 16 {
        SAID_FULL.store(true, Relaxed);
        return;
    }
    if !said.iter().any(|s| s == program) {
        said.push(program.to_owned());
        if said.len() >= 16 {
            SAID_FULL.store(true, Relaxed);
        }
        tracing::info!(
            program,
            most_in_one_execution = most,
            "mesh drain (LARP_MESH_DRAIN): this program's indirect executions are drained between them, not the records of one"
        );
    }
}

/// The drain before `records` dispatches if one is due, and the program named
/// that they are of. Said (INFO) at the first drain and at each tenfold.
fn drain_before<'a>(
    list: &HostList,
    last: &mut (u64, u32),
    mut hashes: impl Iterator<Item = &'a str>,
    records: u32,
) -> Option<&'a str> {
    let asked = DRAIN.as_ref()?;
    let Some(every) = every(asked.every, ASKED.load(Relaxed)) else {
        // Unknown again, so that the first one after it is drained.
        *last = (0, 0);
        return None;
    };
    let programs = programs(asked);
    let program = hashes.find(|h| has(programs, h))?;
    let dispatches = DISPATCHES.fetch_add(1, Relaxed) + 1;
    let (due, kept) = step(*last, list.id(), every, records);
    *last = kept;
    if !due {
        return Some(program);
    }
    drain(&list.list7);
    let drains = DRAINS.fetch_add(1, Relaxed) + 1;
    if tenfold(drains) {
        tracing::info!(
            drains,
            dispatches,
            program,
            "mesh drain (LARP_MESH_DRAIN): drained (said at the first and at each tenfold)"
        );
    }
    Some(program)
}

/// One drain, on an open graphics list outside any render pass.
fn drain(list: &ID3D12GraphicsCommandList7) {
    let group = D3D12_BARRIER_GROUP {
        Type: D3D12_BARRIER_TYPE_GLOBAL,
        NumBarriers: 1,
        Anonymous: D3D12_BARRIER_GROUP_0 {
            pGlobalBarriers: &raw const BARRIER,
        },
    };
    // SAFETY: the list is open (above); the barrier the group points at is
    // there for good.
    unsafe { crate::barriers::legacy::emit(list, &[group]) };
}

fn tenfold(n: u64) -> bool {
    n.checked_ilog10().is_some_and(|p| n == 10u64.pow(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_a_list_and_a_count() {
        let asked = |programs: &[&str], every| {
            Some(Drain {
                programs: programs.iter().map(|p| p.to_string()).collect(),
                every,
            })
        };
        assert_eq!(Drain::read(""), (None, vec![]));
        assert_eq!(
            Drain::read("38AD582F523FD7CF"),
            (asked(&["38ad582f523fd7cf"], EVERY), vec![])
        );
        assert_eq!(
            Drain::read("38ad582f523fd7cf, 0123456789abcdef:1"),
            (asked(&["38ad582f523fd7cf", "0123456789abcdef"], 1), vec![])
        );
        assert_eq!(Drain::read("all : 32 "), (asked(&["all"], 32), vec![]));
        // Off is said by nobody.
        assert_eq!(Drain::read("0"), (None, vec![]));
        assert_eq!(Drain::read(" Off "), (None, vec![]));
        // What is neither is said; with no program left there is no drain.
        assert_eq!(
            Drain::read("38ad582f523fd7cf,on:0"),
            (
                asked(&["38ad582f523fd7cf"], EVERY),
                vec!["on".to_string(), ":0".to_string()]
            )
        );
        assert_eq!(Drain::read("on:4"), (None, vec!["on".to_string()]));
        let (some, _) = Drain::read("38ad582f523fd7cf");
        assert!(
            some.as_ref()
                .is_some_and(|d| has(&d.programs, "38ad582f523fd7cf") && !has(&d.programs, "0123456789abcdef"))
        );
    }

    #[test]
    fn no_more_than_n_dispatches_go_without_a_drain() {
        for every in [1, 3, 8] {
            let (mut last, mut since) = ((0, 0), 0);
            // Lists of every length, one after the other.
            for list in 1..=20u64 {
                for _ in 0..list {
                    let (due, kept) = step(last, list, every, 1);
                    (last, since) = (kept, if due { 1 } else { since + 1 });
                    assert!(since <= every);
                }
            }
        }
        // Drained before the first, then before each n-th after it.
        let mut last = (0, 0);
        let drained: Vec<bool> = (0..7)
            .map(|_| {
                let (due, kept) = step(last, 5, 3, 1);
                last = kept;
                due
            })
            .collect();
        assert_eq!(drained, [true, false, false, true, false, false, true]);
    }

    /// An indirect execution counts as the most records it may run: more than
    /// `n` are drained before, and so is whatever follows them.
    #[test]
    fn an_indirect_execution_counts_as_its_records() {
        let drained = |every: u32, records: &[u32]| -> Vec<bool> {
            let mut last = (0, 0);
            let one = |&r: &u32| {
                let (due, kept) = step(last, 7, every, r);
                last = kept;
                due
            };
            records.iter().map(one).collect()
        };
        assert_eq!(drained(1, &[1, 64, 1, 1]), [true, true, true, true]);
        assert_eq!(
            drained(8, &[5, 3, 1, 64, 1, 7, 1]),
            [true, false, true, true, true, false, true]
        );
        assert_eq!(drained(8, &[u32::MAX, u32::MAX, 1]), [true, true, true]);
    }

    #[test]
    fn a_line_of_a_tests_file_changes_the_count() {
        assert_eq!(line(""), None);
        assert_eq!(line("all=1\nwaits=0"), None);
        assert_eq!(line("drain=32\r\nall=1"), Some((32, None)));
        assert_eq!(line("drain=32\n Drain = off "), Some((OFF, None)));
        assert_eq!(line("drain=0"), Some((OFF, None)));
        assert_eq!(line("drain=8\ndrain=default"), Some((OWN, None)));
        // What is no count leaves the line before it.
        assert_eq!(line("drain=64\ndrain=some\ndrain=-1"), Some((64, None)));
        assert_eq!(line(&format!("drain={}", u32::MAX)), None);
        assert_eq!(every(8, OWN), Some(8));
        assert_eq!(every(8, 32), Some(32));
        assert_eq!(every(8, OFF), None);
    }

    #[test]
    fn a_line_of_a_tests_file_names_the_programs() {
        let two = || vec!["0a2ea81ca59d6510".to_owned(), "29f7805ffefc2e63".to_owned()];
        assert_eq!(line("drain=8 @ 0A2EA81CA59D6510, 29f7805ffefc2e63\r\n"), Some((8, Some(two()))));
        assert_eq!(line("drain=default@all"), Some((OWN, Some(vec!["all".to_owned()]))));
        // One word that names no program leaves the whole line out.
        assert_eq!(line("drain=4\ndrain=8@0a2ea81ca59d6510,some"), Some((4, None)));
        assert_eq!(line("drain=8@"), None);
        // Each list has one place, until there is no more room.
        let named = [const { OnceLock::new() }; 2];
        assert_eq!(place(&named, &two()), Some(1));
        assert_eq!(place(&named, &["all".to_owned()]), Some(2));
        assert_eq!(place(&named, &two()), Some(1));
        assert_eq!(place(&named, &two()[..1]), None);
    }

    #[test]
    fn the_barrier_waits_for_pixels_and_holds_the_mesh_stage() {
        for sync in [BARRIER.SyncBefore.0, BARRIER.SyncAfter.0] {
            assert_eq!(
                sync,
                D3D12_BARRIER_SYNC_VERTEX_SHADING.0 | D3D12_BARRIER_SYNC_PIXEL_SHADING.0
            );
        }
        assert_eq!(BARRIER.AccessBefore, D3D12_BARRIER_ACCESS_UNORDERED_ACCESS);
        assert_eq!(BARRIER.AccessAfter, D3D12_BARRIER_ACCESS_UNORDERED_ACCESS);
    }

    #[test]
    fn the_first_and_each_tenfold_are_said() {
        assert_eq!(
            (0..=1000).filter(|&n| tenfold(n)).collect::<Vec<_>>(),
            [1, 10, 100, 1000]
        );
    }
}
