//! The layer's enhanced barriers as legacy resource barriers, for a card
//! whose driver has no enhanced ones (GCN 1-4, Vega: an RX 580 has all else
//! the layer asks for, `crate::host` `checked_device`).
//!
//! Every enhanced barrier of the layer goes through [`emit`]. On a card with
//! enhanced barriers it is the `Barrier` call it always was. Without them
//! ([`on`]) the groups are translated one entry at a time ([`translate`]):
//!
//! - A texture entry between two layouts of different legacy states is a
//!   transition of its subresources (a legacy barrier has no ranges). Within
//!   one state it is a UAV barrier for unordered access, a full wait for
//!   writes the state does not separate (the common state, copy to copy),
//!   and nothing between reads.
//! - An entry out of UNDEFINED takes memory another texture may have had: a
//!   full wait, a transition from the common state, and with the discard
//!   flag a `DiscardResource`, which is what readies the texture's metadata.
//!   The state it really was left in is not known here. The release runtime
//!   does not check it; the debug layer will say so.
//! - A buffer entry is a transition where both sides are one legacy state,
//!   which is what flushes a write for the reader that follows (the indirect
//!   arguments' above all). Ranges of one buffer are in use in different
//!   ways at once, which legacy states cannot say: a buffer has no
//!   compression to lose, so the transition stands for its flush alone.
//!   Again only the debug layer objects.
//! - A global entry names no resource: a UAV barrier of all resources between
//!   unordered accesses, else a full wait ([`Op::Full`]). A UAV and an
//!   aliasing barrier of everything are not enough for it: neither says who
//!   reads next, and the card's front end then fetched indirect arguments
//!   that the write before them had not reached memory with (a GTX 1080 Ti
//!   hung as the world came up, and did not with DRED's writes between the
//!   commands). So it also takes two buffers of the layer's own, which
//!   nothing else uses, from written to read in every way ([`scratch`]).
//!
//! Compute lists cannot name the graphics states, so the title's compute
//! runs on a direct queue in this mode (`crate::queues::async_compute`).
//!
//! `LARP_LEGACY_BARRIERS=1` forces the mode on any card, to compare the two.

use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use smallvec::SmallVec;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::*;

static LACKING: AtomicBool = AtomicBool::new(false);

/// Whether `LARP_LEGACY_BARRIERS=1` asks for the mode on any card.
pub(crate) fn forced() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_LEGACY_BARRIERS").is_ok_and(|v| v.trim() == "1"))
}

/// The device the layer chose has no enhanced barriers. Said once, before
/// the host's first list.
pub(crate) fn device_lacks_enhanced() {
    LACKING.store(true, Relaxed);
}

/// Whether barriers are recorded as legacy ones.
#[inline]
pub(crate) fn on() -> bool {
    LACKING.load(Relaxed) || forced()
}

const COMMON: u32 = 0;
const VERTEX_CONSTANT: u32 = 0x1;
const INDEX: u32 = 0x2;
const RENDER_TARGET: u32 = 0x4;
const UNORDERED: u32 = 0x8;
const DEPTH_WRITE: u32 = 0x10;
const DEPTH_READ: u32 = 0x20;
const SHADER_READ: u32 = 0x40 | 0x80;
const INDIRECT: u32 = 0x200;
const COPY_DEST: u32 = 0x400;
const COPY_SOURCE: u32 = 0x800;
const RESOLVE_DEST: u32 = 0x1000;
const RESOLVE_SOURCE: u32 = 0x2000;

/// What the translation must know of a resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shape {
    /// Mips, array slices (one for a volume), planes.
    pub(crate) subresources: [u32; 3],
    /// Made with ALLOW_DEPTH_STENCIL.
    pub(crate) depth: bool,
    pub(crate) multisampled: bool,
    /// In a default heap: one in an upload or readback heap keeps its state.
    pub(crate) movable: bool,
}

/// One legacy command. Resources are borrowed, as in the entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Transition { resource: *mut core::ffi::c_void, subresource: u32, before: u32, after: u32 },
    /// Unordered access behind unordered access; null: of every resource.
    Uav(*mut core::ffi::c_void),
    /// Everything behind everything: a UAV barrier and an aliasing barrier,
    /// both of all resources, and the scratch buffers' transitions.
    Full,
    /// `first` and `count` of the subresources; a count of zero is all.
    Discard { resource: *mut core::ffi::c_void, first: u32, count: u32 },
}

pub(crate) type Ops = SmallVec<[Op; 16]>;

/// The legacy state of a texture in `layout`; `None` for UNDEFINED.
pub(crate) fn layout_state(layout: u32, depth: bool, multisampled: bool) -> Option<u32> {
    Some(match layout {
        LAYOUT_UNDEFINED => return None,
        LAYOUT_GENERIC_READ | LAYOUT_DIRECT_GENERIC_READ | 25 => {
            SHADER_READ
                | COPY_SOURCE
                | if depth { DEPTH_READ } else { 0 }
                | if multisampled { RESOLVE_SOURCE } else { 0 }
        }
        LAYOUT_RENDER_TARGET => RENDER_TARGET,
        LAYOUT_UNORDERED_ACCESS | 20 | 26 => UNORDERED,
        LAYOUT_DEPTH_STENCIL_WRITE => DEPTH_WRITE,
        LAYOUT_DEPTH_STENCIL_READ => DEPTH_READ,
        LAYOUT_SHADER_RESOURCE | 21 | 27 => SHADER_READ,
        LAYOUT_COPY_SOURCE | 22 | 28 => COPY_SOURCE,
        LAYOUT_COPY_DEST | 23 | 29 => COPY_DEST,
        LAYOUT_RESOLVE_SOURCE => RESOLVE_SOURCE,
        LAYOUT_RESOLVE_DEST => RESOLVE_DEST,
        // Neither card this is for has variable rate shading.
        LAYOUT_SHADING_RATE_SOURCE => SHADER_READ,
        _ => COMMON,
    })
}

/// The accesses that write. COMMON may be any access.
fn writes(access: u32) -> bool {
    const WRITES: u32 = ACCESS_RENDER_TARGET
        | ACCESS_UNORDERED_ACCESS
        | ACCESS_DEPTH_STENCIL_WRITE
        | 0x100
        | ACCESS_COPY_DEST
        | ACCESS_RESOLVE_DEST
        | ACCESS_RTAS_WRITE;
    access == ACCESS_COMMON || (access != ACCESS_NO_ACCESS && access & WRITES != 0)
}

/// The one legacy buffer state that holds `access`: reads together or one
/// write alone. `None` where no state does, or the access is not known.
fn buffer_state(access: u32) -> Option<u32> {
    const READS: [(u32, u32); 5] = [
        (0x1 | ACCESS_CONSTANT_BUFFER, VERTEX_CONSTANT),
        (ACCESS_INDEX_BUFFER, INDEX),
        (ACCESS_SHADER_RESOURCE, SHADER_READ),
        (ACCESS_INDIRECT_ARGUMENT, INDIRECT),
        (ACCESS_COPY_SOURCE, COPY_SOURCE),
    ];
    match access {
        ACCESS_UNORDERED_ACCESS => return Some(UNORDERED),
        ACCESS_COPY_DEST => return Some(COPY_DEST),
        _ => {}
    }
    let known = READS.iter().fold(0, |k, r| k | r.0);
    (access != 0 && access & !known == 0)
        .then(|| READS.iter().filter(|r| access & r.0 != 0).fold(0, |s, r| s | r.1))
}

fn push(ops: &mut Ops, op: Op) {
    // A full wait holds every UAV wait beside it, as long as nothing stands
    // between the two.
    match (ops.last(), op) {
        (Some(Op::Full), Op::Full | Op::Uav(_)) => {}
        (Some(Op::Uav(null)), Op::Uav(_)) if null.is_null() => {}
        (Some(Op::Uav(last)), Op::Uav(this)) if *last == this => {}
        (Some(Op::Uav(_)), Op::Full) => {
            ops.pop();
            push(ops, op);
        }
        _ => ops.push(op),
    }
}

/// The flat indices `sub` covers, in runs of (first, count); `None` for the
/// whole resource.
fn runs(shape: [u32; 3], sub: [u32; 6]) -> Option<SmallVec<[(u32, u32); 8]>> {
    let [mips, slices, planes] = shape.map(|n| n.max(1));
    let total = mips * slices * planes;
    let mut runs = SmallVec::<[(u32, u32); 8]>::new();
    if sub[1] == 0 {
        if sub[0] == ALL_SUBRESOURCES || total == 1 {
            return None;
        }
        if sub[0] < total {
            runs.push((sub[0], 1));
        }
        return Some(runs);
    }
    // No slice or plane count reads as one, as the runtime takes it.
    let span = |first: u32, count: u32, most: u32| first.min(most)..first.saturating_add(count.max(1)).min(most);
    let mip = span(sub[0], sub[1], mips);
    for plane in span(sub[4], sub[5], planes) {
        for slice in span(sub[2], sub[3], slices) {
            if mip.is_empty() {
                continue;
            }
            let first = mip.start + mips * (slice + slices * plane);
            let count = mip.end - mip.start;
            match runs.last_mut() {
                Some(last) if last.0 + last.1 == first => last.1 += count,
                _ => runs.push((first, count)),
            }
        }
    }
    if runs.as_slice() == [(0, total)] { None } else { Some(runs) }
}

pub(crate) fn global(ops: &mut Ops, g: &Global) {
    // A split's first half orders nothing yet; its second is the wait.
    if g.sync[0] == SYNC_NONE || g.sync[1] == SYNC_NONE || g.sync[1] & SYNC_SPLIT != 0 {
        return;
    }
    if !writes(g.access[0]) && !writes(g.access[1]) {
        return;
    }
    push(ops, if g.access == [ACCESS_UNORDERED_ACCESS; 2] { Op::Uav(std::ptr::null_mut()) } else { Op::Full });
}

pub(crate) fn buffer(ops: &mut Ops, b: &Buffer, shape: Shape) {
    if b.sync[0] == SYNC_NONE || b.sync[1] == SYNC_NONE || b.sync[1] & SYNC_SPLIT != 0 {
        return;
    }
    if b.access.contains(&ACCESS_NO_ACCESS) || (!writes(b.access[0]) && !writes(b.access[1])) {
        return;
    }
    match b.access.map(buffer_state) {
        [Some(UNORDERED), Some(UNORDERED)] => push(ops, Op::Uav(b.resource)),
        [Some(before), Some(after)] if before != after && shape.movable => {
            push(ops, Op::Transition { resource: b.resource, subresource: ALL_SUBRESOURCES, before, after });
        }
        _ => push(ops, Op::Full),
    }
}

pub(crate) fn texture(ops: &mut Ops, t: &Texture, shape: Shape) {
    if t.sync[1] & SYNC_SPLIT != 0 {
        return;
    }
    let [before, after] = t.layout.map(|l| layout_state(l, shape.depth, shape.multisampled));
    // Into UNDEFINED: the contents end here. Whoever takes the memory next
    // comes out of UNDEFINED and waits there.
    let Some(after) = after else { return };
    let resource = t.resource;
    let whole = |first: u32, count: u32| Op::Discard { resource, first, count };
    let transition = |ops: &mut Ops, before: u32| match runs(shape.subresources, t.sub) {
        None => push(ops, Op::Transition { resource, subresource: ALL_SUBRESOURCES, before, after }),
        Some(runs) => {
            for subresource in runs.into_iter().flat_map(|(first, count)| first..first + count) {
                push(ops, Op::Transition { resource, subresource, before, after });
            }
        }
    };
    match before {
        None => {
            push(ops, Op::Full);
            if after != COMMON {
                transition(ops, COMMON);
            }
            if t.flags & 1 != 0 && matches!(after, RENDER_TARGET | DEPTH_WRITE | UNORDERED) {
                match runs(shape.subresources, t.sub) {
                    None => push(ops, whole(0, 0)),
                    Some(runs) => runs.into_iter().for_each(|(first, count)| push(ops, whole(first, count))),
                }
            }
        }
        Some(before) if before != after => transition(ops, before),
        // One state on both sides: only an order between uses is left.
        Some(_) if t.sync[0] == SYNC_NONE || t.sync[1] == SYNC_NONE => {}
        Some(UNORDERED) => push(ops, Op::Uav(resource)),
        Some(COMMON | COPY_DEST | RESOLVE_DEST) if writes(t.access[0]) || writes(t.access[1]) => push(ops, Op::Full),
        Some(_) => {}
    }
}

/// The groups of one `Barrier` call, in order.
///
/// # Safety
/// Each group holds as many entries of its kind as it says.
pub(crate) unsafe fn translate(groups: &[D3D12_BARRIER_GROUP], shape: impl Fn(*mut core::ffi::c_void) -> Shape) -> Ops {
    let mut ops = Ops::new();
    let mut known: Option<(*mut core::ffi::c_void, Shape)> = None;
    let mut shape = |resource| match known {
        Some((last, s)) if last == resource => s,
        _ => known.insert((resource, shape(resource))).1,
    };
    for group in groups {
        let count = group.NumBarriers as usize;
        if count == 0 {
            continue;
        }
        // SAFETY: the caller's; the three entry types have the native
        // layouts (asserted beside them).
        unsafe {
            match group.Type {
                D3D12_BARRIER_TYPE_GLOBAL => {
                    let entries = std::slice::from_raw_parts(group.Anonymous.pGlobalBarriers.cast::<Global>(), count);
                    entries.iter().for_each(|g| global(&mut ops, g));
                }
                D3D12_BARRIER_TYPE_BUFFER => {
                    let entries = std::slice::from_raw_parts(group.Anonymous.pBufferBarriers.cast::<Buffer>(), count);
                    entries.iter().for_each(|b| buffer(&mut ops, b, shape(b.resource)));
                }
                _ => {
                    let entries = std::slice::from_raw_parts(group.Anonymous.pTextureBarriers.cast::<Texture>(), count);
                    entries.iter().for_each(|t| texture(&mut ops, t, shape(t.resource)));
                }
            }
        }
    }
    ops
}

/// Planes of a depth or video format, whose subresources come in as many
/// sets.
fn planes(format: DXGI_FORMAT) -> u32 {
    match format {
        DXGI_FORMAT_R24G8_TYPELESS
        | DXGI_FORMAT_D24_UNORM_S8_UINT
        | DXGI_FORMAT_R24_UNORM_X8_TYPELESS
        | DXGI_FORMAT_X24_TYPELESS_G8_UINT
        | DXGI_FORMAT_R32G8X24_TYPELESS
        | DXGI_FORMAT_D32_FLOAT_S8X24_UINT
        | DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS
        | DXGI_FORMAT_X32_TYPELESS_G8X24_UINT
        | DXGI_FORMAT_NV12
        | DXGI_FORMAT_P010
        | DXGI_FORMAT_P016 => 2,
        _ => 1,
    }
}

fn shape_of(resource: *mut core::ffi::c_void) -> Shape {
    // SAFETY: whoever records the barrier holds the resource through the call.
    let resource = unsafe { ID3D12Resource::from_raw_borrowed(&resource) };
    let Some(resource) = resource else {
        return Shape { subresources: [1; 3], depth: false, multisampled: false, movable: false };
    };
    // SAFETY: plain queries of a live resource.
    let desc = unsafe { resource.GetDesc() };
    let is_buffer = desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER;
    let movable = !is_buffer || {
        let mut heap = D3D12_HEAP_PROPERTIES::default();
        // SAFETY: as above. A reserved buffer has no heap and is not refused
        // a transition.
        match unsafe { resource.GetHeapProperties(Some(&mut heap), None) } {
            Ok(()) => heap.Type == D3D12_HEAP_TYPE_DEFAULT,
            Err(_) => true,
        }
    };
    let volume = desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
    Shape {
        subresources: [
            u32::from(desc.MipLevels).max(1),
            if volume { 1 } else { u32::from(desc.DepthOrArraySize).max(1) },
            planes(desc.Format),
        ],
        depth: desc.Flags.0 & D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL.0 != 0,
        multisampled: desc.SampleDesc.Count > 1,
        movable,
    }
}

/// The first state of a resource made in `layout`: a buffer is made in the
/// common one always.
fn first_state(desc: &D3D12_RESOURCE_DESC1, layout: D3D12_BARRIER_LAYOUT) -> D3D12_RESOURCE_STATES {
    let depth = desc.Flags.0 & D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL.0 != 0;
    let state = if desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER {
        COMMON
    } else {
        layout_state(layout.0 as u32, depth, desc.SampleDesc.Count > 1).unwrap_or(COMMON)
    };
    D3D12_RESOURCE_STATES(state as i32)
}

/// `ID3D12Device10::CreateCommittedResource3`, or the creation in the state
/// of the layout. (No castable formats in the second: a device without
/// enhanced barriers has no relaxed casting, `crate::formatviews`.)
///
/// # Safety
/// As the creation call.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn committed(
    device: &ID3D12Device10,
    heap: &D3D12_HEAP_PROPERTIES,
    flags: D3D12_HEAP_FLAGS,
    desc: &D3D12_RESOURCE_DESC1,
    layout: D3D12_BARRIER_LAYOUT,
    clear: Option<*const D3D12_CLEAR_VALUE>,
    casts: Option<&[DXGI_FORMAT]>,
    out: &mut Option<ID3D12Resource>,
) -> windows::core::Result<()> {
    let none = None::<&ID3D12ProtectedResourceSession>;
    // SAFETY: the caller's.
    unsafe {
        if on() {
            device.CreateCommittedResource2(heap, flags, desc, first_state(desc, layout), clear, none, out)
        } else {
            device.CreateCommittedResource3(heap, flags, desc, layout, clear, none, casts, out)
        }
    }
}

/// `ID3D12Device10::CreatePlacedResource2`, as [`committed`].
///
/// # Safety
/// As the creation call.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn placed(
    device: &ID3D12Device10,
    heap: &ID3D12Heap,
    offset: u64,
    desc: &D3D12_RESOURCE_DESC1,
    layout: D3D12_BARRIER_LAYOUT,
    clear: Option<*const D3D12_CLEAR_VALUE>,
    casts: Option<&[DXGI_FORMAT]>,
    out: &mut Option<ID3D12Resource>,
) -> windows::core::Result<()> {
    // SAFETY: the caller's.
    unsafe {
        if on() {
            device.CreatePlacedResource1(heap, offset, desc, first_state(desc, layout), clear, out)
        } else {
            device.CreatePlacedResource2(heap, offset, desc, layout, clear, casts, out)
        }
    }
}

/// `ID3D12Device10::CreateReservedResource2`, as [`committed`].
///
/// # Safety
/// As the creation call.
pub(crate) unsafe fn reserved(
    device: &ID3D12Device10,
    desc: &D3D12_RESOURCE_DESC,
    layout: D3D12_BARRIER_LAYOUT,
    clear: Option<*const D3D12_CLEAR_VALUE>,
    casts: Option<&[DXGI_FORMAT]>,
    out: &mut Option<ID3D12Resource>,
) -> windows::core::Result<()> {
    let none = None::<&ID3D12ProtectedResourceSession>;
    // SAFETY: the caller's.
    unsafe {
        if on() {
            let of = D3D12_RESOURCE_DESC1 {
                Dimension: desc.Dimension,
                SampleDesc: desc.SampleDesc,
                Flags: desc.Flags,
                ..Default::default()
            };
            device.CreateReservedResource(desc, first_state(&of, layout), clear, out)
        } else {
            device.CreateReservedResource2(desc, layout, clear, none, casts, out)
        }
    }
}

/// `resource` as a barrier borrows it: no reference taken, none released.
fn borrowed(resource: *mut core::ffi::c_void) -> ManuallyDrop<Option<ID3D12Resource>> {
    // SAFETY: an interface pointer or null has the layout of the option.
    unsafe { std::mem::transmute(resource) }
}

/// Every state a buffer is read in.
const ANY_READ: u32 = VERTEX_CONSTANT | INDEX | SHADER_READ | INDIRECT | COPY_SOURCE;

/// Two buffers whose transitions stand for the flush of what shaders and of
/// what copies wrote, for every reader ([`Op::Full`]). They are never read or
/// written, and never taken back: a driver goes by the two states it is given.
fn scratch(list: &ID3D12GraphicsCommandList7) -> &'static [ID3D12Resource] {
    static MADE: std::sync::OnceLock<Vec<ID3D12Resource>> = std::sync::OnceLock::new();
    MADE.get_or_init(|| {
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: 65536,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let make = || -> windows::core::Result<ID3D12Resource> {
            let (mut device, mut buffer) = (None::<ID3D12Device>, None);
            // SAFETY: plain creation on the live list's device.
            unsafe {
                list.GetDevice(&mut device)?;
                let device = device.ok_or_else(windows::core::Error::empty)?;
                device.CreateCommittedResource(
                    &heap,
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &mut buffer,
                )?;
            }
            buffer.ok_or_else(windows::core::Error::empty)
        };
        [make(), make()]
            .into_iter()
            .collect::<windows::core::Result<_>>()
            .inspect_err(|error| tracing::warn!(%error, "legacy barriers: no scratch buffers, waits may not flush"))
            .unwrap_or_default()
    })
}

fn native(op: Op, scratch: &[ID3D12Resource], out: &mut SmallVec<[D3D12_RESOURCE_BARRIER; 16]>) {
    let uav = |resource| D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            UAV: ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER { pResource: borrowed(resource) }),
        },
    };
    match op {
        Op::Transition { resource, subresource, before, after } => out.push(D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    pResource: borrowed(resource),
                    Subresource: subresource,
                    StateBefore: D3D12_RESOURCE_STATES(before as i32),
                    StateAfter: D3D12_RESOURCE_STATES(after as i32),
                }),
            },
        }),
        Op::Uav(resource) => out.push(uav(resource)),
        Op::Full => {
            out.push(uav(std::ptr::null_mut()));
            for (buffer, before) in scratch.iter().zip([UNORDERED, COPY_DEST]) {
                let resource = buffer.as_raw();
                native(Op::Transition { resource, subresource: ALL_SUBRESOURCES, before, after: ANY_READ }, &[], out);
            }
            out.push(D3D12_RESOURCE_BARRIER {
                Type: D3D12_RESOURCE_BARRIER_TYPE_ALIASING,
                Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
                Anonymous: D3D12_RESOURCE_BARRIER_0 {
                    Aliasing: ManuallyDrop::new(D3D12_RESOURCE_ALIASING_BARRIER {
                        pResourceBefore: borrowed(std::ptr::null_mut()),
                        pResourceAfter: borrowed(std::ptr::null_mut()),
                    }),
                },
            });
        }
        Op::Discard { .. } => {}
    }
}

/// Records `groups` on `list`: one `Barrier` call, or the legacy commands
/// for it.
///
/// # Safety
/// As `ID3D12GraphicsCommandList7::Barrier`: an open list, entries as many as
/// each group says, their resources live through the call.
pub(crate) unsafe fn emit(list: &ID3D12GraphicsCommandList7, groups: &[D3D12_BARRIER_GROUP]) {
    if !on() {
        // SAFETY: the caller's.
        unsafe { list.Barrier(groups) };
        return;
    }
    // SAFETY: the caller's.
    let ops = unsafe { translate(groups, shape_of) };
    let mut pending = SmallVec::<[D3D12_RESOURCE_BARRIER; 16]>::new();
    for op in ops {
        let Op::Discard { resource, first, count } = op else {
            native(op, scratch(list), &mut pending);
            continue;
        };
        // SAFETY: the caller's; a discard stands behind the transition that
        // took the texture to a state it is allowed in.
        unsafe {
            if !pending.is_empty() {
                list.ResourceBarrier(&pending);
                pending.clear();
            }
            if let Some(resource) = ID3D12Resource::from_raw_borrowed(&resource) {
                let region = D3D12_DISCARD_REGION { FirstSubresource: first, NumSubresources: count, ..Default::default() };
                list.DiscardResource(resource, (count != 0).then_some(&raw const region));
            }
        }
    }
    if !pending.is_empty() {
        // SAFETY: the caller's.
        unsafe { list.ResourceBarrier(&pending) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: *mut core::ffi::c_void = 0x1000 as _;
    const COLOUR: Shape = Shape { subresources: [4, 2, 1], depth: false, multisampled: false, movable: true };
    const DEPTH: Shape = Shape { subresources: [1, 1, 2], depth: true, multisampled: false, movable: true };

    fn entry(layout: [u32; 2], access: [u32; 2], sub: [u32; 6]) -> Texture {
        Texture { sync: [SYNC_ALL; 2], access, layout, resource: R, sub, flags: 0 }
    }

    fn of_texture(t: Texture, shape: Shape) -> Vec<Op> {
        let mut ops = Ops::new();
        texture(&mut ops, &t, shape);
        ops.to_vec()
    }

    fn of_buffer(access: [u32; 2], movable: bool) -> Vec<Op> {
        let mut ops = Ops::new();
        let b = Buffer { sync: [SYNC_ALL; 2], access, resource: R, offset: 0, size: u64::MAX };
        buffer(&mut ops, &b, Shape { movable, ..COLOUR });
        ops.to_vec()
    }

    fn of_global(sync: [u32; 2], access: [u32; 2]) -> Vec<Op> {
        let mut ops = Ops::new();
        global(&mut ops, &Global { sync, access });
        ops.to_vec()
    }

    fn moved(subresource: u32, before: u32, after: u32) -> Op {
        Op::Transition { resource: R, subresource, before, after }
    }

    #[test]
    fn a_state_the_title_creates_in_survives_the_way_through_its_layout() {
        for state in [0u32, 0x4, 0x8, 0x10, 0x20, 0x400, 0x800, 0x1000, 0x2000] {
            assert_eq!(layout_state(state_layout(state), false, false), Some(state), "{state:#x}");
        }
        assert_eq!(layout_state(LAYOUT_UNDEFINED, false, false), None);
    }

    #[test]
    fn no_state_joins_a_write_with_anything() {
        const WRITE: u32 = 0x4 | 0x8 | 0x10 | 0x400 | 0x1000;
        for layout in 0..=31 {
            for (depth, multisampled) in [(false, false), (true, false), (false, true), (true, true)] {
                let state = layout_state(layout, depth, multisampled).unwrap();
                assert!(state & WRITE == 0 || state.is_power_of_two(), "layout {layout}: {state:#x}");
                assert!(depth || state & DEPTH_READ == 0 || layout == LAYOUT_DEPTH_STENCIL_READ);
            }
        }
    }

    #[test]
    fn a_whole_texture_moves_in_one_transition() {
        let layouts = [LAYOUT_RENDER_TARGET, LAYOUT_SHADER_RESOURCE];
        let access = [ACCESS_RENDER_TARGET, ACCESS_SHADER_RESOURCE];
        for sub in [WHOLE, [0, 4, 0, 2, 0, 1]] {
            assert_eq!(
                of_texture(entry(layouts, access, sub), COLOUR),
                [moved(u32::MAX, RENDER_TARGET, SHADER_READ)]
            );
        }
    }

    #[test]
    fn a_range_moves_exactly_its_subresources() {
        let layouts = [LAYOUT_COPY_DEST, LAYOUT_SHADER_RESOURCE];
        let access = [ACCESS_COPY_DEST, ACCESS_SHADER_RESOURCE];
        for shape in [COLOUR, Shape { subresources: [3, 4, 2], ..COLOUR }] {
            let [mips, slices, planes] = shape.subresources;
            for sub in [[1, 2, 0, slices, 0, 1], [0, 1, 1, 1, 0, planes], [2, 0, 0, 0, 0, 0], [1, 9, 1, 9, 0, 9]] {
                let expected: Vec<_> = (0..mips * slices * planes)
                    .filter(|&s| subresource_in_range(shape.subresources, sub, s))
                    .map(|s| moved(s, COPY_DEST, SHADER_READ))
                    .collect();
                assert!(!expected.is_empty());
                assert_eq!(of_texture(entry(layouts, access, sub), shape), expected, "{sub:?}");
            }
        }
    }

    #[test]
    fn a_range_outside_the_texture_records_nothing() {
        let layouts = [LAYOUT_COPY_DEST, LAYOUT_SHADER_RESOURCE];
        for sub in [[8, 0, 0, 0, 0, 0], [4, 1, 0, 1, 0, 1], [0, 1, 2, 1, 0, 1]] {
            assert_eq!(of_texture(entry(layouts, [ACCESS_COPY_DEST, 0x80], sub), COLOUR), []);
        }
    }

    #[test]
    fn the_stencil_plane_moves_alone() {
        let t = entry(
            [LAYOUT_DEPTH_STENCIL_WRITE, LAYOUT_GENERIC_READ],
            [ACCESS_DEPTH_STENCIL_WRITE, ACCESS_SHADER_RESOURCE],
            [0, 1, 0, 1, 1, 1],
        );
        assert_eq!(of_texture(t, DEPTH), [moved(1, DEPTH_WRITE, SHADER_READ | COPY_SOURCE | DEPTH_READ)]);
    }

    #[test]
    fn one_state_on_both_sides_never_makes_a_transition() {
        let same = |layout, access| of_texture(entry([layout; 2], access, WHOLE), COLOUR);
        assert_eq!(same(LAYOUT_UNORDERED_ACCESS, [ACCESS_UNORDERED_ACCESS; 2]), [Op::Uav(R)]);
        assert_eq!(same(LAYOUT_COMMON, [ACCESS_COMMON; 2]), [Op::Full]);
        assert_eq!(same(LAYOUT_COMMON, [ACCESS_COPY_DEST, ACCESS_SHADER_RESOURCE]), [Op::Full]);
        assert_eq!(same(LAYOUT_COPY_DEST, [ACCESS_COPY_DEST; 2]), [Op::Full]);
        assert_eq!(same(LAYOUT_GENERIC_READ, [ACCESS_SHADER_RESOURCE, ACCESS_COPY_SOURCE]), []);
        assert_eq!(same(LAYOUT_RENDER_TARGET, [ACCESS_RENDER_TARGET; 2]), []);
        // Two layouts, one state (the direct queue's own of each).
        let queue = entry([LAYOUT_GENERIC_READ, LAYOUT_DIRECT_GENERIC_READ], [ACCESS_SHADER_RESOURCE; 2], WHOLE);
        assert_eq!(of_texture(queue, COLOUR), []);
    }

    #[test]
    fn memory_taken_over_waits_moves_and_is_discarded_where_asked() {
        let mut t = entry([LAYOUT_UNDEFINED, LAYOUT_RENDER_TARGET], [ACCESS_NO_ACCESS, ACCESS_RENDER_TARGET], WHOLE);
        assert_eq!(of_texture(t, COLOUR), [Op::Full, moved(u32::MAX, COMMON, RENDER_TARGET)]);
        t.flags = 1;
        assert_eq!(
            of_texture(t, COLOUR),
            [
                Op::Full,
                moved(u32::MAX, COMMON, RENDER_TARGET),
                Op::Discard { resource: R, first: 0, count: 0 }
            ]
        );
        t.sub = [0, 4, 1, 1, 0, 1];
        assert_eq!(of_texture(t, COLOUR).last(), Some(&Op::Discard { resource: R, first: 4, count: 4 }));
        // Not allowed in a read state.
        t.layout[1] = LAYOUT_SHADER_RESOURCE;
        assert!(!of_texture(t, COLOUR).iter().any(|op| matches!(op, Op::Discard { .. })));
        t.layout = [LAYOUT_RENDER_TARGET, LAYOUT_UNDEFINED];
        assert_eq!(of_texture(t, COLOUR), []);
    }

    #[test]
    fn a_written_buffer_is_moved_to_its_reader() {
        assert_eq!(
            of_buffer([ACCESS_UNORDERED_ACCESS, ACCESS_INDIRECT_ARGUMENT], true),
            [moved(u32::MAX, UNORDERED, INDIRECT)]
        );
        assert_eq!(
            of_buffer([ACCESS_COPY_DEST, ACCESS_CONSTANT_BUFFER | ACCESS_SHADER_RESOURCE], true),
            [moved(u32::MAX, COPY_DEST, VERTEX_CONSTANT | SHADER_READ)]
        );
        assert_eq!(of_buffer([ACCESS_UNORDERED_ACCESS; 2], true), [Op::Uav(R)]);
        assert_eq!(of_buffer([ACCESS_COPY_DEST; 2], true), [Op::Full]);
        assert_eq!(of_buffer([ACCESS_SHADER_RESOURCE, ACCESS_COPY_SOURCE], true), []);
        // Two writes are no one state, and an upload heap's buffer has one for good.
        assert_eq!(of_buffer([ACCESS_UNORDERED_ACCESS | ACCESS_COPY_DEST, ACCESS_COPY_SOURCE], true), [Op::Full]);
        assert_eq!(of_buffer([ACCESS_COPY_DEST, ACCESS_COPY_SOURCE], false), [Op::Full]);
        assert_eq!(of_buffer([ACCESS_COMMON, ACCESS_SHADER_RESOURCE], true), [Op::Full]);
    }

    #[test]
    fn a_global_waits_for_no_less_than_it_names() {
        let null = Op::Uav(std::ptr::null_mut());
        assert_eq!(of_global([SYNC_ALL; 2], [ACCESS_COMMON; 2]), [Op::Full]);
        assert_eq!(of_global([SYNC_COMPUTE_SHADING; 2], [ACCESS_UNORDERED_ACCESS; 2]), [null]);
        assert_eq!(of_global([SYNC_ALL; 2], [ACCESS_UNORDERED_ACCESS, ACCESS_SHADER_RESOURCE]), [Op::Full]);
        assert_eq!(of_global([SYNC_ALL; 2], [ACCESS_UNORDERED_ACCESS, ACCESS_INDIRECT_ARGUMENT]), [Op::Full]);
        assert_eq!(of_global([SYNC_COPY, SYNC_ALL], [ACCESS_COPY_DEST, ACCESS_COMMON]), [Op::Full]);
        assert_eq!(of_global([SYNC_ALL; 2], [ACCESS_SHADER_RESOURCE, ACCESS_COPY_SOURCE]), []);
        assert_eq!(of_global([SYNC_NONE, SYNC_ALL], [ACCESS_COMMON; 2]), []);
        // The wait of a split is at its second half.
        assert_eq!(of_global([SYNC_ALL, SYNC_SPLIT], [ACCESS_COMMON; 2]), []);
        assert_eq!(of_global([SYNC_SPLIT, SYNC_ALL], [ACCESS_COMMON; 2]), [Op::Full]);
    }

    #[test]
    fn groups_are_read_in_order_and_adjacent_waits_become_one() {
        let globals = [Global { sync: [SYNC_ALL; 2], access: [ACCESS_COMMON; 2] }; 3];
        let textures = [entry([LAYOUT_RENDER_TARGET, LAYOUT_COPY_SOURCE], [ACCESS_RENDER_TARGET, ACCESS_COPY_SOURCE], WHOLE)];
        let uav = Global { sync: [SYNC_ALL; 2], access: [ACCESS_UNORDERED_ACCESS; 2] };
        let last = [uav, globals[0]];
        let global_group = |g: &[Global]| D3D12_BARRIER_GROUP {
            Type: D3D12_BARRIER_TYPE_GLOBAL,
            NumBarriers: g.len() as u32,
            Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: g.as_ptr().cast() },
        };
        let groups = [
            global_group(&globals),
            D3D12_BARRIER_GROUP {
                Type: D3D12_BARRIER_TYPE_TEXTURE,
                NumBarriers: 1,
                Anonymous: D3D12_BARRIER_GROUP_0 { pTextureBarriers: textures.as_ptr().cast() },
            },
            global_group(&last),
        ];
        // SAFETY: the groups hold the slices above.
        let ops = unsafe { translate(&groups, |_| COLOUR) };
        assert_eq!(ops.to_vec(), [Op::Full, moved(u32::MAX, RENDER_TARGET, COPY_SOURCE), Op::Full]);
    }

    /// On an AMD card of this machine (an RX 580 has no enhanced barriers):
    /// its driver takes a texture through every state the translation names,
    /// placed over other memory too, and what was cleared is what is read.
    /// `LARP_LEGACY_BARRIERS=1 cargo test -p larp-gpu --lib -- --ignored legacy_on_the_card`
    #[test]
    #[ignore = "needs an AMD card and LARP_LEGACY_BARRIERS=1"]
    fn legacy_on_the_card() {
        assert!(on(), "set LARP_LEGACY_BARRIERS=1");
        let device = crate::host::amd_test_device().unwrap();
        let device10 = device.cast::<ID3D12Device10>().unwrap();
        const SIDE: u32 = 256;
        let texture = D3D12_RESOURCE_DESC1 {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(SIDE),
            Height: SIDE,
            DepthOrArraySize: 2,
            MipLevels: 3,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let depth = D3D12_RESOURCE_DESC1 {
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R32G8X24_TYPELESS,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
            ..texture
        };
        let default = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let readback = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
        let bytes = u64::from(SIDE * SIDE * 4);
        let plain = D3D12_RESOURCE_DESC1 {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        // SAFETY: a private device, its resources held to the end of the
        // test, one list executed once and waited for.
        unsafe {
            let made = |heap: &D3D12_HEAP_PROPERTIES, desc: &D3D12_RESOURCE_DESC1, layout| {
                let mut out = None;
                committed(&device10, heap, D3D12_HEAP_FLAG_NONE, desc, D3D12_BARRIER_LAYOUT(layout as i32), None, None, &mut out)
                    .unwrap();
                out.unwrap()
            };
            // Made in each layout the title names.
            for layout in [LAYOUT_COMMON, LAYOUT_GENERIC_READ, LAYOUT_RENDER_TARGET, LAYOUT_UNORDERED_ACCESS,
                LAYOUT_SHADER_RESOURCE, LAYOUT_COPY_SOURCE, LAYOUT_COPY_DEST, LAYOUT_RESOLVE_DEST]
            {
                made(&default, &texture, layout);
            }
            for layout in [LAYOUT_COMMON, LAYOUT_GENERIC_READ, LAYOUT_DEPTH_STENCIL_WRITE, LAYOUT_DEPTH_STENCIL_READ] {
                made(&default, &depth, layout);
            }
            // Two textures in the same memory.
            let heap: ID3D12Heap = {
                let mut out = None;
                let desc = D3D12_HEAP_DESC {
                    SizeInBytes: 16 << 20,
                    Properties: default,
                    Flags: D3D12_HEAP_FLAG_ALLOW_ALL_BUFFERS_AND_TEXTURES,
                    ..Default::default()
                };
                device.CreateHeap(&desc, &mut out).unwrap();
                out.unwrap()
            };
            let place = || {
                let mut out = None;
                placed(&device10, &heap, 0, &texture, D3D12_BARRIER_LAYOUT_COMMON, None, None, &mut out).unwrap();
                out.unwrap()
            };
            let (first, second) = (place(), place());
            let (middle, back) = (made(&default, &plain, LAYOUT_UNDEFINED), made(&readback, &plain, LAYOUT_UNDEFINED));
            let targets: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                    NumDescriptors: 2,
                    ..Default::default()
                })
                .unwrap();
            let start = targets.GetCPUDescriptorHandleForHeapStart();
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) as usize;
            let view = |at: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start.ptr + at * step };
            device.CreateRenderTargetView(&first, None, view(0));
            device.CreateRenderTargetView(&second, None, view(1));

            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .unwrap();
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList7 =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            let step = |of: &ID3D12Resource, layout: [u32; 2], flags| {
                let t = Texture {
                    sync: [SYNC_ALL; 2],
                    access: [ACCESS_COMMON; 2],
                    layout,
                    resource: of.as_raw(),
                    sub: WHOLE,
                    flags,
                };
                record(&list, &[Global { sync: [SYNC_ALL; 2], access: [ACCESS_COMMON; 2] }], &[t]);
            };
            // `second` overwrites `first`, and is read back.
            step(&first, [LAYOUT_UNDEFINED, LAYOUT_RENDER_TARGET], 1);
            list.ClearRenderTargetView(view(0), &[1.0, 0.0, 0.0, 1.0], None);
            step(&second, [LAYOUT_UNDEFINED, LAYOUT_RENDER_TARGET], 1);
            list.ClearRenderTargetView(view(1), &[0.0, 1.0, 0.0, 1.0], None);
            let mut at = LAYOUT_RENDER_TARGET;
            for next in [LAYOUT_GENERIC_READ, LAYOUT_UNORDERED_ACCESS, LAYOUT_UNORDERED_ACCESS, LAYOUT_COMMON,
                LAYOUT_COMMON, LAYOUT_SHADER_RESOURCE, LAYOUT_DIRECT_GENERIC_READ]
            {
                step(&second, [at, next], 0);
                at = next;
            }
            let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                Offset: 0,
                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    Width: SIDE,
                    Height: SIDE,
                    Depth: 1,
                    RowPitch: SIDE * 4,
                },
            };
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: borrowed(middle.as_raw()),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
            };
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: borrowed(second.as_raw()),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
            record_buffers_on(&list, &[Buffer::whole([SYNC_COPY; 2], [ACCESS_COPY_DEST, ACCESS_COPY_SOURCE], &middle)]);
            list.CopyResource(&back, &middle);
            list.Close().unwrap();
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            queue.Signal(&fence, 1).unwrap();
            let started = std::time::Instant::now();
            while fence.GetCompletedValue() < 1 {
                assert!(started.elapsed().as_secs() < 10, "the card did not finish");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            device.GetDeviceRemovedReason().unwrap();
            let mut data = std::ptr::null_mut();
            back.Map(0, None, Some(&mut data)).unwrap();
            let texels = std::slice::from_raw_parts(data.cast::<u32>(), (SIDE * SIDE) as usize);
            let wrong = texels.iter().filter(|&&t| t != 0xff00_ff00).count();
            assert_eq!(wrong, 0, "first texel {:#x}", texels[0]);
        }
    }
}
