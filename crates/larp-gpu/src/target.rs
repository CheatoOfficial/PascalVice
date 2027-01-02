//! BudgetVice-pv: a frame-rate target (`LARP_TARGET_FPS`).
//!
//! `LARP_TARGET_FPS=<rendered fps>` (30 is 60 with 2x frame generation)
//! steps the title's settings down a ladder, one rung at a time, while
//! the median time between the title's presents is over the target, and
//! back up while there is room to spare. Each step goes to the title the
//! way a `set.<key>=<choice>` line of `LARP_LIVE_SWITCHES` does, and a
//! step back gives the setting back to the title (`default`).
//!
//! Render scale goes down first, a step at a time to ultra performance, and
//! the quality rungs follow. A paired run on a GTX 1080 Ti at 3440x1440
//! (2026-12-30) has ultra performance upscaling alone at -5.8 ms of 45.9,
//! and the nine quality rungs together at -1.8 ms: quality first gave up
//! detail for next to nothing. The order among the quality rungs is from a
//! sweep that did not hand settings back between its steps: not to be trusted.
//! `LARP_TARGET_LADDER=<key>=<choice>;...` puts another in its place.
//!
//! A change of render scale makes the title build its targets anew, and the
//! picture stands still for it: 1.1 to 1.4 s after 8 of 11 such steps in our
//! logs (GTX 1080 Ti, 2026-12-30), and next to nothing after the others'. So
//! two render-scale rungs are taken as one step while the time is far over
//! the target ([`FAR_OVER`]).
//!
//! `LARP_TARGET_SHOWN=<shown fps>` with `LARP_TARGET_FG=auto` (PascalVODKA's
//! launcher, frame generation "Auto") aims at the pictures shown instead:
//! the ladder starts with frame generation's own steps (3x, then 4x, from
//! the 2x it starts at), each of which lowers the rendered rate the target
//! needs, and only then turns detail down. Stepping back off a frame
//! generation step waits until the title renders fast enough for the
//! smaller multiplier with room to spare, so the two do not see-saw.
//!
//! A rung is judged only after it has settled ([`SETTLE`]) and been
//! measured for a whole window ([`WINDOW`]): steps judged sooner read the
//! walk, not the setting. Only frames of the world count ([`WORLD_DRAWS`]
//! draws or more, under [`LONGEST_US`]): menus and loading screens are not
//! what the target is for, and the title takes no settings before its
//! settings are up.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::PoisonError;
use std::time::Duration;
use std::time::Instant;

/// The quality rungs, taken after the render-scale rungs ([`RENDER`]).
const LADDER: &[(&str, &str)] = &[
    ("lod_scale", "0.5"),
    ("draw_scale", "60%"),
    ("water_quality", "low"),
    ("world_height_shadow_quality", "0"),
    ("ped_max_texture_quality", "low"),
    ("shadow_alpha_shadow_quality", "low"),
    ("texture_streaming_quality", "low"),
    ("rt_directional_shadows", "low"),
    ("tex_lod_scale_global", "0.5"),
];

/// Render scales the target steps through before [`LADDER`], finest first;
/// only those below the scale the game starts with are taken.
const RENDER: &[(&str, f64)] = &[
    ("quality", 0.667),
    ("balanced", 0.58),
    ("performance", 0.5),
    ("ultra performance", 1.0 / 3.0),
];

/// The render-scale rungs below `scale` (`LARP_UPSCALER_SCALE`); with no
/// scale known, only the last.
fn render_rungs(scale: Option<f64>) -> Vec<(String, String)> {
    let last = RENDER.len() - 1;
    RENDER
        .iter()
        .enumerate()
        .filter(|&(i, &(_, s))| scale.map_or(i == last, |now| s < now - 0.01))
        .map(|(_, &(k, _))| ("upscaler_mode".to_owned(), k.to_owned()))
        .collect()
}

/// After a step, the time before frames count again.
const SETTLE: Duration = Duration::from_secs(10);
/// The time a rung is measured for before it is judged.
const WINDOW: Duration = Duration::from_secs(20);
/// Over the target by this share: one rung down.
const OVER: f64 = 1.03;
/// Over the target by this share, two render-scale rungs go in one step: one
/// saves about 8 % (39.7, 36.4, 33.3 ms on a GTX 1080 Ti at 3440x1440).
const FAR_OVER: f64 = 1.12;
/// Under the target by this share: one rung back up.
const UNDER: f64 = 0.80;
/// Draws in a frame of the world; the title's menus draw tens.
const WORLD_DRAWS: u64 = 1000;
/// A longer time between presents is a load, not a frame.
const LONGEST_US: u32 = 500_000;
/// Frames that are not the world for this long are a menu or a load: the
/// window starts again. Shorter runs of them are only left out, because a
/// present can count few draws in the middle of the world.
const LOST: Duration = Duration::from_secs(1);

struct Target {
    /// The target time between presents with frame generation's starting
    /// multiplier, in microseconds.
    want_us: f64,
    /// Frame generation's multiplier at the start (1: off), when the target
    /// is for the pictures shown; `None` for a rendered target.
    shown_from: Option<u32>,
    /// The largest multiplier the generator can show, once known
    /// ([`crate::dlssfg::most_multiplier`]); a requested multiplier above it
    /// is clamped so the target does not aim at pictures never shown.
    shown_most: Option<u32>,
    ladder: Vec<(String, String)>,
    /// Rungs taken, from the top of the ladder.
    taken: usize,
    /// Frames count from here.
    from: Instant,
    times: Vec<u32>,
    /// The draw count at the last present.
    drawn: u64,
    /// Since when frames have not been the world.
    lost: Option<Instant>,
    /// Frames left out of the window being measured.
    skipped: usize,
    /// Whether the frame generation rungs were fitted to what the
    /// generator can show ([`fit_frame_rungs`]).
    fitted: bool,
    /// Where the settled settings are kept between runs, when
    /// `LARP_DATA_DIR` gives a folder.
    state: Option<StateStore>,
}

static TARGET: Mutex<Option<Target>> = Mutex::new(None);
static READ: std::sync::Once = std::sync::Once::new();

fn ladder(asked: Option<&str>, scale: Option<f64>) -> Vec<(String, String)> {
    let parsed: Vec<(String, String)> = asked
        .into_iter()
        .flat_map(|s| s.split(';'))
        .filter_map(|r| {
            let (k, v) = r.split_once('=')?;
            let (k, v) = (k.trim(), v.trim());
            (!k.is_empty() && !v.is_empty()).then(|| (k.to_owned(), v.to_owned()))
        })
        .collect();
    if parsed.is_empty() {
        let mut all = render_rungs(scale);
        all.extend(LADDER.iter().map(|&(k, v)| (k.to_owned(), v.to_owned())));
        all
    } else {
        parsed
    }
}

fn fps(asked: Option<&str>) -> Option<f64> {
    let fps: f64 = asked?.trim().parse().ok()?;
    (fps.is_finite() && fps >= 5.0 && fps <= 500.0).then_some(fps)
}

/// Frame generation's multiplier for a `frame_generation` choice or
/// `LARP_FRAME_GENERATION` value: `2x` is 2, `off` is 1.
fn multiplier(choice: &str) -> Option<u32> {
    let c = choice.trim().to_ascii_lowercase();
    if c == "off" || c == "0" {
        return Some(1);
    }
    let n: u32 = c.trim_end_matches('x').parse().ok()?;
    (1..=4).contains(&n).then_some(n)
}

/// Frame generation's steps up from `from` to 4x, for the ladder's top.
fn frame_rungs(from: u32) -> Vec<(String, String)> {
    (from.max(1) + 1..=4).map(|n| ("frame_generation".to_owned(), format!("{n}x"))).collect()
}

/// Drops the frame generation rungs not yet taken that ask for more than
/// `most` (the generator's largest multiplier on this PC): a 3x asked of
/// MVFG is shown at 2x, so the rung would change nothing and the shown
/// target would be reckoned at a multiplier never shown. How many dropped.
fn fit_frame_rungs(ladder: &mut Vec<(String, String)>, taken: usize, most: u32) -> usize {
    let before = ladder.len();
    let mut i = 0;
    ladder.retain(|(k, v)| {
        let keep = i < taken || k != "frame_generation" || multiplier(v).is_none_or(|n| n <= most);
        i += 1;
        keep
    });
    before - ladder.len()
}

/// Frame generation's multiplier once the first `taken` rungs are taken.
fn multiplier_at(ladder: &[(String, String)], taken: usize, from: u32) -> u32 {
    ladder[..taken.min(ladder.len())]
        .iter()
        .rev()
        .find(|(k, _)| k == "frame_generation")
        .and_then(|(_, v)| multiplier(v))
        .unwrap_or(from)
}

impl Target {
    /// The time between the title's presents wanted once `taken` rungs are
    /// taken: with frame generation's multiplier then, for a shown target.
    fn want_at(&self, taken: usize) -> f64 {
        match self.shown_from {
            Some(from) => {
                let multiplier = multiplier_at(&self.ladder, taken, from).min(self.shown_most.unwrap_or(u32::MAX));
                self.want_us * f64::from(multiplier) / f64::from(from)
            }
            None => self.want_us,
        }
    }

    /// Keeps the settled rungs for the next run after a step, or clears
    /// the file when the ladder is back at its start.
    fn save_state(&self) {
        let Some(store) = &self.state else { return };
        if self.shown_from.is_none() || !self.fitted {
            return;
        }
        if self.taken == 0 {
            match std::fs::remove_file(&store.path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    tracing::warn!(error = %error, path = %store.path.display(), "frame-rate target: could not clear settled state");
                }
            }
            return;
        }
        let Some(most) = self.shown_most else { return };
        let saved = SavedState {
            identity: store.identity.clone(),
            most,
            taken: self.taken,
            settings: current_settings(&self.ladder, self.taken).into_iter().collect(),
        };
        if let Err(error) = saved.write(&store.path) {
            tracing::warn!(error = %error, path = %store.path.display(), "frame-rate target: could not save settled state");
        }
    }
}

/// The launcher/engine settings that decide the target's ladder and starting
/// multiplier. A saved state is used only when they are unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
struct StateIdentity {
    scale: String,
    frame_generation: String,
    shown: String,
    rendered: String,
    auto_fg: String,
    ladder: String,
    resolution: String,
}

impl StateIdentity {
    fn from_env() -> Self {
        let env = |name: &str| std::env::var(name).unwrap_or_default();
        Self {
            scale: env("LARP_UPSCALER_SCALE"),
            frame_generation: env("LARP_FRAME_GENERATION"),
            shown: env("LARP_TARGET_SHOWN"),
            rendered: env("LARP_TARGET_FPS"),
            auto_fg: env("LARP_TARGET_FG"),
            ladder: env("LARP_TARGET_LADDER"),
            resolution: env("LARP_RESOLUTION"),
        }
    }

    fn fields(&self) -> [(&'static str, &str); 7] {
        [
            ("scale", &self.scale),
            ("frame_generation", &self.frame_generation),
            ("shown", &self.shown),
            ("rendered", &self.rendered),
            ("auto_fg", &self.auto_fg),
            ("ladder", &self.ladder),
            ("resolution", &self.resolution),
        ]
    }
}

/// The settled target rungs saved between runs.
#[derive(Clone, Debug, PartialEq, Eq)]
struct SavedState {
    identity: StateIdentity,
    most: u32,
    taken: usize,
    settings: Vec<(String, String)>,
}

#[derive(Clone)]
struct StateStore {
    path: PathBuf,
    identity: StateIdentity,
}

/// The settings the first `taken` rungs of `ladder` leave in effect.
fn current_settings(ladder: &[(String, String)], taken: usize) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (key, value) in ladder.iter().take(taken) {
        out.insert(key.clone(), value.clone());
    }
    out
}

fn clean_field(value: &str) -> String {
    value.replace(['\r', '\n'], " ")
}

fn state_path() -> Option<PathBuf> {
    let dir = std::env::var_os("LARP_DATA_DIR")?;
    (!dir.is_empty()).then(|| PathBuf::from(dir).join("target-state.txt"))
}

impl SavedState {
    fn read(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        let mut fields = BTreeMap::new();
        let mut settings = BTreeMap::new();
        for line in text.lines() {
            let line = line.trim_end_matches('\r');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line.split_once('=')?;
            let key = key.trim();
            if let Some(name) = key.strip_prefix("set.") {
                if name.is_empty() {
                    return None;
                }
                settings.insert(name.to_owned(), value.to_owned());
            } else {
                fields.insert(key.to_owned(), value.to_owned());
            }
        }
        if fields.remove("version")?.parse::<u32>().ok()? != 1 {
            return None;
        }
        let identity = StateIdentity {
            scale: fields.remove("scale")?,
            frame_generation: fields.remove("frame_generation")?,
            shown: fields.remove("shown")?,
            rendered: fields.remove("rendered")?,
            auto_fg: fields.remove("auto_fg")?,
            ladder: fields.remove("ladder")?,
            resolution: fields.remove("resolution")?,
        };
        let most = fields.remove("most")?.parse().ok()?;
        let taken = fields.remove("taken")?.parse().ok()?;
        if !fields.is_empty() {
            return None;
        }
        Some(Self {
            identity,
            most,
            taken,
            settings: settings.into_iter().collect(),
        })
    }

    fn write(&self, path: &Path) -> std::io::Result<()> {
        let mut text = String::from("version=1\n");
        for (key, value) in self.identity.fields() {
            let _ = writeln!(text, "{key}={}", clean_field(value));
        }
        let _ = writeln!(text, "most={}", self.most);
        let _ = writeln!(text, "taken={}", self.taken);
        for (key, value) in &self.settings {
            let _ = writeln!(text, "set.{key}={}", clean_field(value));
        }
        std::fs::write(path, text)
    }
}

struct Restored {
    ladder: Vec<(String, String)>,
    taken: usize,
    most: u32,
    settings: Vec<(String, String)>,
}

/// The saved state if it belongs to this identity and fits the current
/// generator cap and ladder.
fn restored_state(
    ladder: &[(String, String)],
    saved: &SavedState,
    identity: &StateIdentity,
    most: Option<u32>,
) -> Option<Restored> {
    if saved.identity != *identity {
        return None;
    }
    let most = most?;
    if saved.most != most || saved.taken == 0 || saved.taken > ladder.len() {
        return None;
    }
    let mut fitted = ladder.to_vec();
    fit_frame_rungs(&mut fitted, 0, most);
    if saved.taken > fitted.len() {
        return None;
    }
    let current = current_settings(&fitted, saved.taken);
    let stored: BTreeMap<String, String> = saved.settings.iter().cloned().collect();
    if stored != current {
        return None;
    }
    Some(Restored {
        ladder: fitted,
        taken: saved.taken,
        most,
        settings: saved.settings.clone(),
    })
}

fn start(now: Instant) {
    let var = |name| std::env::var(name).ok();
    let auto = var("LARP_TARGET_FG").is_some_and(|v| v.trim().eq_ignore_ascii_case("auto"));
    let shown = fps(var("LARP_TARGET_SHOWN").as_deref());
    let rendered = fps(var("LARP_TARGET_FPS").as_deref());
    let scale = var("LARP_UPSCALER_SCALE").and_then(|s| s.trim().parse::<f64>().ok());
    let mut ladder = ladder(var("LARP_TARGET_LADDER").as_deref(), scale);
    let state = state_path().map(|path| StateStore { path, identity: StateIdentity::from_env() });
    let mut restored = None;
    let (want_us, shown_from) = match (shown, rendered) {
        (Some(shown), _) => {
            let from = var("LARP_FRAME_GENERATION").as_deref().and_then(multiplier).unwrap_or(1);
            if auto && from > 1 {
                let mut all = frame_rungs(from);
                all.append(&mut ladder);
                ladder = all;
            }
            tracing::info!(
                "frame-rate target: {shown} shown fps, frame generation {from}x{}, {} rungs",
                if auto && from > 1 { " and up as needed" } else { "" },
                ladder.len()
            );
            if let Some(store) = &state
                && let Some(saved) = SavedState::read(&store.path)
                && let Some(r) = restored_state(
                    &ladder,
                    &saved,
                    &store.identity,
                    crate::dlssfg::most_multiplier(),
                )
            {
                let Restored {
                    ladder: fitted_ladder,
                    taken,
                    most,
                    settings,
                } = r;
                tracing::info!(
                    taken,
                    most,
                    rungs = fitted_ladder.len(),
                    "frame-rate target: restored settled settings"
                );
                crate::live::ask_settings(settings);
                ladder = fitted_ladder;
                restored = Some((taken, most));
            }
            (1e6 * f64::from(from) / shown, Some(from))
        }
        (None, Some(fps)) => {
            tracing::info!("frame-rate target: {fps} rendered fps, {} rungs", ladder.len());
            (1e6 / fps, None)
        }
        (None, None) => return,
    };
    let (taken, shown_most, fitted) = match restored {
        Some((taken, most)) => (taken, Some(most), true),
        None => (0, None, false),
    };
    let state = if shown_from.is_some() { state } else { None };
    *TARGET.lock().unwrap_or_else(PoisonError::into_inner) = Some(Target {
        want_us,
        shown_from,
        shown_most,
        ladder,
        taken,
        from: now,
        times: Vec::new(),
        drawn: crate::draw::drawn(),
        lost: None,
        skipped: 0,
        fitted,
        state,
    });
}

/// What the judge of a window says.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    Down,
    Up,
    Stay,
}

/// `want_us` is the time wanted now, `back_us` the one wanted after a step
/// back: longer than `want_us` only off a frame generation step.
fn judge(median_us: f64, want_us: f64, back_us: f64, taken: usize, rungs: usize) -> Step {
    if median_us > want_us * OVER && taken < rungs {
        Step::Down
    } else if taken > 0 && median_us < back_us * UNDER {
        Step::Up
    } else {
        Step::Stay
    }
}

/// The rungs a step down takes, `taken` being behind it: one, or two where
/// both are render scales and one is not expected to be enough.
fn rungs_down(ladder: &[(String, String)], taken: usize, median_us: f64, want_us: f64) -> usize {
    let scale = |i: usize| ladder.get(i).is_some_and(|(k, _)| k == "upscaler_mode");
    if median_us > want_us * FAR_OVER && scale(taken) && scale(taken + 1) { 2 } else { 1 }
}

/// Stepping back off rung `i`: the rung before it of the same setting, or the
/// game's own value if there is none.
fn back(ladder: &[(String, String)], i: usize) -> (String, String) {
    let key = &ladder[i].0;
    let before = ladder[..i].iter().rev().find(|(k, _)| k == key);
    (key.clone(), before.map_or_else(|| "default".to_owned(), |(_, v)| v.clone()))
}

fn lost_too_long(since: Instant, now: Instant) -> bool {
    now.saturating_duration_since(since) >= LOST
}

/// One time between the title's presents, in microseconds.
pub fn presented(dt_us: u32, now: Instant) {
    READ.call_once(|| start(now));
    let mut guard = TARGET.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(t) = guard.as_mut() else { return };
    let drawn = crate::draw::drawn();
    let frame_draws = drawn.saturating_sub(std::mem::replace(&mut t.drawn, drawn));
    if frame_draws < WORLD_DRAWS || dt_us > LONGEST_US {
        let since = *t.lost.get_or_insert(now);
        if lost_too_long(since, now) {
            // A menu or a load: the window starts again after it.
            t.times.clear();
            t.skipped = 0;
            t.from = t.from.max(now + SETTLE);
        } else {
            t.skipped += 1;
        }
        return;
    }
    t.lost = None;
    if now < t.from {
        return;
    }
    t.times.push(dt_us);
    if now < t.from + WINDOW {
        return;
    }
    let mut times = std::mem::take(&mut t.times);
    times.sort_unstable();
    let median = f64::from(times[times.len() / 2]);
    if t.shown_from.is_some() && !t.fitted {
        if let Some(most) = crate::dlssfg::most_multiplier() {
            t.fitted = true;
            t.shown_most = Some(most);
            let dropped = fit_frame_rungs(&mut t.ladder, t.taken, most);
            let asked = t.shown_from.unwrap_or(1);
            if dropped > 0 || asked > most {
                tracing::info!(
                    "frame-rate target: frame generation here shows at most {most}x; asked {asked}x, {dropped} frame generation rung(s) left out, {} rungs",
                    t.ladder.len()
                );
            }
        }
    }
    let (want, back_us) = (t.want_at(t.taken), t.want_at(t.taken.saturating_sub(1)));
    let ask = match judge(median, want, back_us, t.taken, t.ladder.len()) {
        Step::Down => {
            t.taken += rungs_down(&t.ladder, t.taken, median, want);
            Some(t.ladder[t.taken - 1].clone())
        }
        Step::Up => {
            t.taken -= 1;
            Some(back(&t.ladder, t.taken))
        }
        Step::Stay => None,
    };
    tracing::info!(
        "frame-rate target: median {:.1} ms over {} frames ({} left out), want {:.1} ms; rung {}/{}{}",
        median / 1e3,
        times.len(),
        std::mem::take(&mut t.skipped),
        t.want_at(t.taken) / 1e3,
        t.taken,
        t.ladder.len(),
        ask.as_ref().map_or(String::new(), |(k, v)| format!("; set.{k}={v}")),
    );
    t.from = now + if ask.is_some() { SETTLE } else { Duration::ZERO };
    if let Some(one) = ask {
        crate::live::ask_settings(vec![one]);
        t.save_state();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn far_over_the_target_two_render_scales_go_in_one_step() {
        let ladder = ladder(None, Some(0.8));
        let want = 1e6 / 30.0;
        assert_eq!(rungs_down(&ladder, 0, 39_700.0, want), 2);
        assert_eq!(rungs_down(&ladder, 0, 36_400.0, want), 1);
        // The last render scale, and what comes after, go one at a time.
        assert_eq!(ladder[3].0, "upscaler_mode");
        assert_eq!(rungs_down(&ladder, 2, 60_000.0, want), 2);
        assert_eq!(rungs_down(&ladder, 3, 60_000.0, want), 1);
        assert_eq!(rungs_down(&ladder, 4, 60_000.0, want), 1);
        assert_eq!(rungs_down(&ladder, ladder.len() - 1, 60_000.0, want), 1);
        // Nor frame generation's own steps.
        assert_eq!(rungs_down(&frame_rungs(2), 0, 60_000.0, want), 1);
    }

    #[test]
    fn steps() {
        let want = 1e6 / 30.0;
        assert_eq!(judge(43_500.0, want, want, 0, 10), Step::Down);
        assert_eq!(judge(43_500.0, want, want, 10, 10), Step::Stay);
        assert_eq!(judge(34_000.0, want, want, 3, 10), Step::Stay);
        assert_eq!(judge(25_000.0, want, want, 3, 10), Step::Up);
        assert_eq!(judge(25_000.0, want, want, 0, 10), Step::Stay);
    }

    #[test]
    fn frame_generation_steps_up_first_and_back_only_with_room() {
        assert_eq!(multiplier("2x"), Some(2));
        assert_eq!(multiplier("off"), Some(1));
        assert_eq!(multiplier("5x"), None);
        assert_eq!(frame_rungs(2), [("frame_generation".to_owned(), "3x".to_owned()), ("frame_generation".to_owned(), "4x".to_owned())]);
        assert!(frame_rungs(4).is_empty());
        // 120 shown from 2x: 60 rendered wanted; at 3x, 40; at 4x, 30.
        let mut ladder = frame_rungs(2);
        ladder.extend(super::ladder(None, Some(0.8)));
        let t = Target { want_us: 1e6 * 2.0 / 120.0, shown_from: Some(2), shown_most: Some(4), ladder, taken: 0, from: Instant::now(), times: Vec::new(), drawn: 0, lost: None, skipped: 0, fitted: true, state: None };
        assert!((t.want_at(0) - 1e6 / 60.0).abs() < 1.0);
        assert!((t.want_at(1) - 1e6 / 40.0).abs() < 1.0);
        assert!((t.want_at(2) - 1e6 / 30.0).abs() < 1.0);
        assert!((t.want_at(5) - 1e6 / 30.0).abs() < 1.0);
        // At 3x rendering 45 fps (22.2 ms): enough for 3x, but stepping back to
        // 2x wants under 16.7 ms * 0.8, so it stays.
        assert_eq!(judge(22_200.0, t.want_at(1), t.want_at(0), 1, t.ladder.len()), Step::Stay);
        // Rendering 80 fps at 3x: room for 2x, back it goes.
        assert_eq!(judge(12_500.0, t.want_at(1), t.want_at(0), 1, t.ladder.len()), Step::Up);
        assert_eq!(back(&t.ladder, 1), ("frame_generation".to_owned(), "3x".to_owned()));
        assert_eq!(back(&t.ladder, 0), ("frame_generation".to_owned(), "default".to_owned()));
    }

    #[test]
    fn short_gaps_are_left_out() {
        let t0 = Instant::now();
        assert!(!lost_too_long(t0, t0 + Duration::from_millis(400)));
        assert!(lost_too_long(t0, t0 + LOST));
    }

    #[test]
    fn reads() {
        assert_eq!(fps(Some("30")), Some(30.0));
        assert_eq!(fps(Some(" 60 ")), Some(60.0));
        assert_eq!(fps(Some("0")), None);
        assert_eq!(fps(Some("x")), None);
        assert_eq!(ladder(None, None).len(), LADDER.len() + 1);
        assert_eq!(ladder(Some("a=1; b=low ;bad"), None), vec![("a".into(), "1".into()), ("b".into(), "low".into())]);
    }

    #[test]
    fn render_rungs_only_go_below_the_starting_scale() {
        let names = |scale| render_rungs(scale).into_iter().map(|(_, v)| v).collect::<Vec<_>>();
        assert_eq!(names(None), ["ultra performance"]);
        assert_eq!(names(Some(0.8)), ["quality", "balanced", "performance", "ultra performance"]);
        assert_eq!(names(Some(0.667)), ["balanced", "performance", "ultra performance"]);
        assert_eq!(names(Some(0.5)), ["ultra performance"]);
        assert_eq!(ladder(None, Some(1.0)).len(), LADDER.len() + 4);
        assert_eq!(ladder(Some("a=b"), Some(1.0)).len(), 1);
    }

    #[test]
    fn frame_generation_rungs_past_what_the_generator_shows_are_left_out() {
        // MVFG on a GTX 10 card: 2x at most. 3x and 4x would change nothing.
        let mut ladder = frame_rungs(2);
        ladder.push(("lod_scale".to_owned(), "0.5".to_owned()));
        assert_eq!(fit_frame_rungs(&mut ladder, 0, 2), 2);
        assert_eq!(ladder, [("lod_scale".to_owned(), "0.5".to_owned())]);
        // DLSS-G with 4x: all kept.
        let mut ladder = frame_rungs(2);
        assert_eq!(fit_frame_rungs(&mut ladder, 0, 4), 0);
        assert_eq!(ladder.len(), 2);
        // 3x offered: 3x kept, 4x left out; a rung already taken stays.
        let mut ladder = frame_rungs(2);
        assert_eq!(fit_frame_rungs(&mut ladder, 1, 3), 1);
        assert_eq!(ladder, [("frame_generation".to_owned(), "3x".to_owned())]);
        // With the rungs left out, 120 shown from 2x wants 60 rendered.
        let mut ladder = frame_rungs(2);
        fit_frame_rungs(&mut ladder, 0, 2);
        assert_eq!(multiplier_at(&ladder, ladder.len(), 2), 2);
    }

    #[test]
    fn shown_target_clamps_to_the_multiplier_the_generator_shows() {
        let base = super::ladder(None, Some(0.8));
        // Asked for 3x on MVFG/FSR (2x at most): the 4x rung is left out and
        // the shown target aims at 2x (60 shown from 2x -> 33.3 ms rendered),
        // not at the requested 3x (50 ms), which the generator never shows.
        let mut ladder = frame_rungs(3);
        ladder.extend(base.clone());
        let dropped = fit_frame_rungs(&mut ladder, 0, 2);
        assert_eq!(dropped, 1);
        let t = Target {
            want_us: 1e6 * 3.0 / 60.0,
            shown_from: Some(3),
            shown_most: Some(2),
            ladder,
            taken: 0,
            from: Instant::now(),
            times: Vec::new(),
            drawn: 0,
            lost: None,
            skipped: 0,
            fitted: true,
            state: None,
        };
        assert!((t.want_at(0) - 1e6 * 2.0 / 60.0).abs() < 1.0);
        assert_eq!(judge(50_000.0, t.want_at(0), t.want_at(0), 0, t.ladder.len()), Step::Down);

        // Asked for 4x on a 2x generator: there is no rung above it to drop,
        // yet the requested start multiplier must still be clamped to 2x.
        let ladder = super::ladder(None, Some(0.8));
        let t = Target {
            want_us: 1e6 * 4.0 / 60.0,
            shown_from: Some(4),
            shown_most: Some(2),
            ladder,
            taken: 0,
            from: Instant::now(),
            times: Vec::new(),
            drawn: 0,
            lost: None,
            skipped: 0,
            fitted: true,
            state: None,
        };
        assert!((t.want_at(0) - 1e6 * 2.0 / 60.0).abs() < 1.0);

        // Asked for 3x on a 4x generator: 3x counts as 3x, and its 4x rung
        // still counts as 4x.
        let mut ladder = frame_rungs(3);
        ladder.extend(base);
        let t = Target {
            want_us: 1e6 * 3.0 / 60.0,
            shown_from: Some(3),
            shown_most: Some(4),
            ladder,
            taken: 0,
            from: Instant::now(),
            times: Vec::new(),
            drawn: 0,
            lost: None,
            skipped: 0,
            fitted: true,
            state: None,
        };
        assert!((t.want_at(0) - 1e6 * 3.0 / 60.0).abs() < 1.0);
        assert!((t.want_at(1) - 1e6 * 4.0 / 60.0).abs() < 1.0);
    }

    #[test]
    fn settled_target_state_round_trips_and_only_restores_its_own_ladder() {
        let identity = StateIdentity {
            scale: "0.8".into(),
            frame_generation: "2x".into(),
            shown: "60".into(),
            rendered: String::new(),
            auto_fg: "auto".into(),
            ladder: String::new(),
            resolution: "1920x1080".into(),
        };
        let mut raw = frame_rungs(2);
        raw.extend(super::ladder(None, Some(0.8)));
        let mut fitted = raw.clone();
        assert_eq!(fit_frame_rungs(&mut fitted, 0, 2), 2);
        let taken = 4;
        assert_eq!(
            current_settings(&fitted, taken).into_iter().collect::<Vec<_>>(),
            vec![("upscaler_mode".to_owned(), "ultra performance".to_owned())]
        );
        let with_quality: std::collections::BTreeMap<String, String> = current_settings(&fitted, 5).into_iter().collect();
        assert_eq!(with_quality.get("lod_scale").map(String::as_str), Some("0.5"));

        let saved = SavedState {
            identity: identity.clone(),
            most: 2,
            taken,
            settings: current_settings(&fitted, taken).into_iter().collect(),
        };
        let path = std::env::temp_dir().join(format!("larp-target-state-{}.txt", std::process::id()));
        saved.write(&path).unwrap();
        let read = SavedState::read(&path).unwrap();
        assert_eq!(read, saved);
        let _ = std::fs::remove_file(&path);

        let restored = restored_state(&raw, &read, &identity, Some(2)).expect("same ladder restores");
        assert_eq!(restored.ladder, fitted);
        assert_eq!((restored.taken, restored.most), (taken, 2));
        assert_eq!(restored.settings, saved.settings);
        // No restore before the generator cap is known or when it changed.
        assert!(restored_state(&raw, &read, &identity, None).is_none());
        assert!(restored_state(&raw, &read, &identity, Some(4)).is_none());
        // Another starting scale or ladder does not restore the old rungs.
        let other = StateIdentity { scale: "0.667".into(), ..identity.clone() };
        assert!(restored_state(&raw, &read, &other, Some(2)).is_none());
        let other_res = StateIdentity { resolution: "2560x1440".into(), ..identity.clone() };
        assert!(restored_state(&raw, &read, &other_res, Some(2)).is_none());
        let shorter = super::ladder(None, Some(0.667));
        assert!(restored_state(&shorter, &read, &identity, Some(2)).is_none());
        let mut stale = saved.clone();
        stale.settings[0].1 = "performance".into();
        assert!(restored_state(&raw, &stale, &identity, Some(2)).is_none());

        let bad = std::env::temp_dir().join(format!("larp-target-state-bad-{}.txt", std::process::id()));
        std::fs::write(&bad, "version=2\n").unwrap();
        assert!(SavedState::read(&bad).is_none());
        let _ = std::fs::remove_file(&bad);
    }

    #[test]
    fn stepping_back_returns_to_the_rung_before() {
        let l = ladder(None, Some(0.8));
        let n = RENDER.len();
        assert_eq!(back(&l, 0), ("upscaler_mode".to_owned(), "default".to_owned()));
        assert_eq!(back(&l, 1), ("upscaler_mode".to_owned(), "quality".to_owned()));
        assert_eq!(back(&l, 3), ("upscaler_mode".to_owned(), "performance".to_owned()));
        assert_eq!(back(&l, n), ("lod_scale".to_owned(), "default".to_owned()));
    }

    #[test]
    fn render_scale_goes_down_before_quality() {
        let l = ladder(None, Some(0.667));
        let last_scale = l.iter().rposition(|(k, _)| k == "upscaler_mode");
        let first_quality = l.iter().position(|(k, _)| k != "upscaler_mode");
        assert_eq!((last_scale, first_quality), (Some(2), Some(3)));
        assert_eq!(l.len(), 3 + LADDER.len());
        // Already at the softest scale: quality is all that is left.
        assert_eq!(ladder(None, Some(1.0 / 3.0)).len(), LADDER.len());
    }
}
