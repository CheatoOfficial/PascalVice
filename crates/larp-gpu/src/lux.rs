//! Phone lux diagnostic (`LARP_LOG_PHONE_LUX=1`): logs the value of the
//! title's lux-compression buffer written by `ComputeLuxCompressionInfoSmooth`
//! (hash `3fe821a8916a4564`; the phone pixel shader reads it as `[L, 1/L, 8, 1/8]`)
//! every ~5 s, to size the phone-screen emissive floor (`LARP_PHONE_FLOOR`,
//! `larp_shader::emit::by_hash::phone_emissive_floor`). Off by default, no
//! effect on normal runs. The switch starts with `LARP_LOG_`, so the pipeline
//! cache manifest treats it as runtime-only (`LARP_LOG_` in
//! `pipeline::manifest::RUNTIME_ONLY_PREFIXES`): no pipeline identity changes.
//!
//! On a throttled dispatch of the lux program the probe records a 16-byte
//! `CopyBufferRegion` of each small buffer (16..=4096 bytes) the program binds
//! as UAV/SRV (table entry or root view) into a CPU-mapped read-back buffer,
//! and at the next sample logs the four floats of each slot; the first sample
//! of a pipeline also logs every used binding with its resolved resource so a
//! run shows which small buffer is the lux output. The read is one sample
//! behind (the copy recorded at the previous sample), so no fence or wait is
//! needed. Plan: `reports/phone-lux-readback-plan-0101.md`.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use crate::object::This;

/// The lux program's content hash
/// (`crates/larp-shader/src/emit/by_hash/phone_emissive.rs`).
pub(crate) const LUX_HASH: &str = "3fe821a8916a4564";
/// Its program name, without group or `_hash` suffix.
const LUX_NAME: &str = "ComputeLuxCompressionInfoSmooth";

/// Candidate slots in the read-back buffer.
pub(crate) const SLOTS: usize = 8;
/// Bytes copied per candidate (four f32: `L`, `1/L`, `8`, `1/8`).
const SLOT_BYTES: usize = 16;
/// Largest buffer taken as a lux-output candidate.
pub(crate) const MAX_CANDIDATE_BYTES: u64 = 4096;
const READBACK_BYTES: usize = SLOTS * SLOT_BYTES;
const SAMPLE_EVERY: Duration = Duration::from_secs(5);

/// Whether the phone lux read-back is on (`LARP_LOG_PHONE_LUX=1`).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LARP_LOG_PHONE_LUX")
            .is_ok_and(|v| matches!(v.trim(), "1" | "on" | "true" | "ON" | "TRUE"));
        if on {
            tracing::info!("phone lux: logging the lux buffer's [L, 1/L, 8, 1/8] every 5 s (LARP_LOG_PHONE_LUX=1)");
        }
        on
    })
}

/// Whether `stage` program `hash`, from `container`, is the title's
/// `ComputeLuxCompressionInfoSmooth` (compute only).
pub(crate) fn is_lux_program(stage: &str, hash: &str, container: &[u8]) -> bool {
    if stage != "compute" {
        return false;
    }
    if hash == LUX_HASH {
        return true;
    }
    crate::cullfirst::program_name(container).is_some_and(|name| {
        let name = name.rsplit(':').next().unwrap_or(name);
        name.strip_prefix(LUX_NAME).is_some_and(|rest| rest.is_empty() || rest.starts_with('_'))
    })
}

/// Whether `f` is the lux buffer's `[L, 1/L, 8, 1/8]`, within tolerance.
pub(crate) fn looks_like_lux(f: [f32; 4]) -> bool {
    f.iter().all(|x| x.is_finite())
        && f[0] > 0.0
        && f[1] > 0.0
        && (f[0] * f[1] - 1.0).abs() <= 0.02
        && (f[2] - 8.0).abs() <= 0.05
        && (f[3] - 0.125).abs() <= 0.01
}

/// Relative boost of the `LARP_PHONE_FLOOR=1` rule over stock `1/L`:
/// `max(1/L, 1/24) / (1/L) = max(1, L/24)`.
pub(crate) fn floor_boost(lux: f32) -> f32 {
    (lux / 24.0).max(1.0)
}

/// Relative boost of the `PHONE_EMISSIVE` rule (`L^1.5/2048` vs `1/L`):
/// `max(1, L^2.5/2048)`.
pub(crate) fn emissive_boost(lux: f32) -> f32 {
    (lux.powf(2.5) / 2048.0).max(1.0)
}

/// Describe a bound descriptor view and, if it is a buffer view of a small
/// buffer, give the title address and length the copy reads from.
pub(crate) fn describe_view(view: &crate::descriptor::View) -> (String, Option<(u64, u64)>) {
    use crate::descriptor::View;
    match view {
        View::Constant(address, size) => (format!("cbv at={address:#x} size={size}"), None),
        View::Sampler(_) => ("sampler".to_owned(), None),
        View::ConsoleSampler(_) => ("sampler (console)".to_owned(), None),
        View::Shader(r, desc) | View::Unordered(r, _, desc) => {
            let this = *r as This;
            if let Some((ptr, len)) = crate::resource::buffer_bytes(this) {
                let range = crate::descriptor::host::buffer_range(view);
                let extent = crate::descriptor::host::buffer_extent(view).unwrap_or((ptr as u64, len));
                let (at, n) = range.unwrap_or(extent);
                let candidate =
                    (n >= SLOT_BYTES as u64 && n <= MAX_CANDIDATE_BYTES).then_some((at, n));
                (
                    format!(
                        "buffer at={at:#x} range={n} extent={:#x}+{} desc={} candidate={}",
                        extent.0,
                        extent.1,
                        desc.is_some(),
                        candidate.is_some()
                    ),
                    candidate,
                )
            } else {
                (format!("resource={this:p} (not a buffer)"), None)
            }
        }
        View::Placed(unordered, resource, desc) => {
            if resource[0] == 1 {
                let at = u64::from(desc[10]) | (u64::from(desc[11]) << 32);
                let width = u64::from(resource[4]) | (u64::from(resource[5]) << 32);
                let range = crate::descriptor::host::buffer_range(view);
                let (start, n) = range.unwrap_or((at, width));
                let candidate =
                    (n >= SLOT_BYTES as u64 && n <= MAX_CANDIDATE_BYTES).then_some((start, n));
                (
                    format!(
                        "placed {} buffer at={start:#x} range={n} width={width} candidate={}",
                        if *unordered { "uav" } else { "srv" },
                        candidate.is_some()
                    ),
                    candidate,
                )
            } else {
                ("placed texture".to_owned(), None)
            }
        }
    }
}

pub(crate) struct Probe {
    readback: ID3D12Resource,
    /// Start of the read-back buffer, mapped for its life (16 bytes per slot).
    data: *mut u8,
    /// Slots copied at the last sample; read at the next one.
    pending: AtomicU32,
    last: Mutex<Option<Instant>>,
    /// Pipeline hashes whose bindings were logged.
    seen: Mutex<Vec<String>>,
}

// SAFETY: the read-back resource is free-threaded; the mapping lives as long
// as the buffer and is only read, bytes at a time.
unsafe impl Send for Probe {}
// SAFETY: as above; the atomics and mutexes guard the rest.
unsafe impl Sync for Probe {}

impl Probe {
    /// True once every [`SAMPLE_EVERY`] (the first call is due at once).
    pub(crate) fn due(&self) -> bool {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        match *last {
            Some(t) if now.duration_since(t) < SAMPLE_EVERY => false,
            _ => {
                *last = Some(now);
                true
            }
        }
    }

    /// Whether `hash` has not been seen before (and note it).
    pub(crate) fn first_sight(&self, hash: &str) -> bool {
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if seen.iter().any(|h| h == hash) {
            false
        } else {
            seen.push(hash.to_owned());
            true
        }
    }

    /// Log the slots copied at the previous sample.
    pub(crate) fn log_previous(&self) {
        let n = (self.pending.swap(0, Ordering::Relaxed) as usize).min(SLOTS);
        for slot in 0..n {
            let mut bytes = [0u8; SLOT_BYTES];
            for (j, b) in bytes.iter_mut().enumerate() {
                // SAFETY: inside the mapped read-back buffer; the copies were
                // recorded at the previous sample and submitted since.
                *b = unsafe { std::ptr::read_volatile(self.data.add(slot * SLOT_BYTES + j)) };
            }
            let f = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
            let raw = [f(0), f(4), f(8), f(12)];
            if looks_like_lux(raw) {
                tracing::info!(
                    "phone lux: slot {slot} L={:.3} inv={:.5} check=[{:.3}, {:.4}] floor_boost={:.2}x emissive_boost={:.2}x",
                    raw[0],
                    raw[1],
                    raw[2],
                    raw[3],
                    floor_boost(raw[0]),
                    emissive_boost(raw[0])
                );
            } else {
                tracing::info!(
                    "phone lux: slot {slot} raw=[{:.4e}, {:.4e}, {:.4e}, {:.4e}] (not [L, 1/L, 8, 1/8])",
                    raw[0],
                    raw[1],
                    raw[2],
                    raw[3]
                );
            }
        }
    }

    /// Record a 16-byte copy of each source `(title address, length)` into its
    /// read-back slot, right after the dispatch that wrote it. Sources whose
    /// host copy is not found or too short are skipped.
    pub(crate) fn record(&self, list: &crate::host::HostList, sources: &[(u64, u64)]) {
        let mut recorded = 0u32;
        for &(address, len) in sources.iter().take(SLOTS) {
            let Some(shadow) = crate::shadow::find(address, len.max(SLOT_BYTES as u64)) else {
                tracing::info!("phone lux: no host copy at {address:#x} (+{len}); slot skipped");
                continue;
            };
            let Some(offset) = shadow.offset_in(address) else {
                tracing::info!("phone lux: {address:#x} not in its host copy; slot skipped");
                continue;
            };
            if shadow.left(address) < SLOT_BYTES as u64 {
                tracing::info!(
                    "phone lux: {address:#x} has only {} bytes in its host copy; slot skipped",
                    shadow.left(address)
                );
                continue;
            }
            crate::barriers::wait_for_copy(
                list,
                crate::barriers::Wait::CopyBefore,
                &shadow.buffer,
                Some(&self.readback),
            );
            // SAFETY: an open list; the read-back buffer is alive and has one
            // 16-byte slot per candidate, and the range is inside the shadow
            // buffer, which the list keeps below.
            unsafe {
                list.list.CopyBufferRegion(
                    &self.readback,
                    u64::from(recorded) * SLOT_BYTES as u64,
                    &shadow.buffer,
                    offset,
                    SLOT_BYTES as u64,
                );
            }
            crate::barriers::wait_for_copy(
                list,
                crate::barriers::Wait::CopyAfter,
                &shadow.buffer,
                Some(&self.readback),
            );
            list.keep(&shadow.buffer);
            recorded += 1;
        }
        self.pending.store(recorded, Ordering::Relaxed);
    }
}

/// The probe's read-back buffer, made on first use of the switch.
pub(crate) fn probe() -> Option<&'static Probe> {
    static PROBE: OnceLock<Option<Probe>> = OnceLock::new();
    PROBE
        .get_or_init(|| {
            let host = crate::host::host()?;
            let Some(readback) =
                host.read_back_buffer(crate::hostmem::Pool::Diagnostics, READBACK_BYTES as u64)
            else {
                tracing::warn!("phone lux: no read-back buffer (LARP_LOG_PHONE_LUX)");
                return None;
            };
            let mut data = std::ptr::null_mut();
            // SAFETY: our read-back buffer, mapped for its life (the probe
            // holds it, never releases or unmaps).
            unsafe {
                if readback.Map(0, None, Some(&mut data)).is_err() || data.is_null() {
                    tracing::warn!("phone lux: the read-back buffer could not be mapped");
                    return None;
                }
                std::ptr::write_bytes(data.cast::<u8>(), 0, READBACK_BYTES);
            }
            Some(Probe {
                readback,
                data: data.cast::<u8>(),
                pending: AtomicU32::new(0),
                last: Mutex::new(None),
                seen: Mutex::new(Vec::new()),
            })
        })
        .as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lux_program_is_known_by_hash_and_name() {
        assert!(is_lux_program("compute", LUX_HASH, b""));
        assert!(is_lux_program(
            "compute",
            "0000000000000000",
            b"\0\x01gfx:ComputeLuxCompressionInfoSmooth_445ed429_Wrapped\0"
        ));
        assert!(is_lux_program(
            "compute",
            "0000000000000000",
            b"ComputeLuxCompressionInfoSmooth_Wrapped"
        ));
        assert!(!is_lux_program("pixel", LUX_HASH, b""));
        assert!(!is_lux_program(
            "compute",
            "0000000000000000",
            b"gfx:ComputeLuxCompressionInfoSmoothOther_12345678_Wrapped"
        ));
        assert!(!is_lux_program(
            "compute",
            "0000000000000000",
            b"gfx:PS_DeferredTextured_12345678_Wrapped"
        ));
        assert!(!is_lux_program("compute", "0000000000000000", b"nothing"));
    }

    #[test]
    fn lux_pattern_and_boosts() {
        assert!(looks_like_lux([256.0, 1.0 / 256.0, 8.0, 0.125]));
        assert!(looks_like_lux([10.7, 1.0 / 10.7, 8.0, 0.125]));
        assert!(!looks_like_lux([10.7, 1.0 / 10.7, 8.0, 0.5]));
        assert!(!looks_like_lux([0.0, 0.0, 0.0, 0.0]));
        assert!(!looks_like_lux([f32::NAN, 0.0, 8.0, 0.125]));
        assert_eq!(floor_boost(10.7), 1.0);
        assert!((floor_boost(48.0) - 2.0).abs() < 1e-6);
        assert!((emissive_boost(256.0) - 512.0).abs() < 1e-2);
        assert_eq!(emissive_boost(20.0), 1.0);
    }
}
