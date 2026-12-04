//! Title memory as the card's own memory: a host heap opened on memory
//! the title already has, and a buffer placed in it, so that shaders read
//! and write the title's bytes themselves and no host copy stands between
//! (the console's one memory). This file holds the two openings Direct3D
//! has, a probe that says what this PC's driver makes of them
//! (`VICTORY_INPLACE_PROBE`), and a census of which title memory could be
//! opened.
//!
//! What the Direct3D runtime and the kernel answer, measured on this PC
//! with the software adapter (the rules are theirs, not the adapter's;
//! what the card's driver adds is what the probe is for):
//!
//! - `OpenExistingHeapFromAddress` takes the base address of a whole
//!   `VirtualAlloc` allocation and nothing inside it; every page must be
//!   committed and have one protection. Opening locks every page into the
//!   PC's memory at once (256 MiB never touched: 70 ms and 256 MB of
//!   working set).
//! - `OpenExistingHeapFromAddress1` (`ID3D12Device13`) takes any committed
//!   part of an allocation, with the same rule for its pages; parts may
//!   overlap, and the whole may be opened beside them. It also takes a
//!   committed view of a section.
//! - `OpenExistingHeapFromFileMapping` takes a section made with
//!   `SEC_COMMIT` and refuses one made with `SEC_RESERVE` (how `xmem`
//!   makes the title's page pool today). The heap is the section, not a
//!   view of it: views may be unmapped, mapped elsewhere or made
//!   read-only, and the section's handle closed, with the heap alive.
//!   Opening it locks nothing (256 MiB: 0.2 ms, no working set).
//! - The heap is a custom heap in the PC's memory (write-back pages, pool
//!   L0), shared and cross-adapter shared, 64 KiB aligned. A buffer in it
//!   must have `ALLOW_CROSS_ADAPTER`; unordered access beside it is taken.
//!   A texture must be row-major with one level. Tile mappings into such
//!   a heap are refused and REMOVE THE DEVICE: never call them.
//! - While a heap opened from an address stands, the title cannot
//!   decommit, release or protect the pages in it (`VirtualFree` and
//!   `VirtualProtect` fail with error 87), nor unmap a view in it. Pages
//!   outside the opened part are free to change.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, s};
use windows_sys::Win32::System::Memory as mem;

/// The unit heaps and placed buffers are cut on, and the console's page.
const K64: usize = 64 << 10;
/// The host's write watching (not in windows-sys' memory module).
const MEM_WRITE_WATCH: u32 = 0x20_0000;

/// `VICTORY_INPLACE_PROBE`: 0 (unset) nothing; 1 the probe on memory of
/// its own at the first sweep, and the census 30 and 150 seconds later;
/// 2 also opens one part of the title's own memory for a moment at the
/// first census.
pub(crate) fn probe_level() -> u8 {
    static LEVEL: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *LEVEL.get_or_init(|| std::env::var("VICTORY_INPLACE_PROBE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}

/// `VICTORY_INPLACE`: 3 (default) the fallback policy - a copy the policy refused a device-local
/// side (one that would stay in the PC's memory) is placed over the title's own memory instead
/// where it can be opened, so the system-memory copy and its refresh are not made ([`place_fallback`]).
/// 1/2: the older first mechanism, which places every copy whose memory opens ([`place_for`]);
/// 0 turns the class off. With the launcher's `VICTORY_CARD_BUFFERS_MIN_KB=64` (or
/// a card-copy size line under 64 KiB) every registered title buffer is carded, so 1/2 then place
/// windows only.
///
/// What stage 1 covers is private memory (`XMemVirtualAlloc`'s). View
/// memory (the page pool) is turned down here: its section is made
/// reserved, which the host refuses, and what a view shows changes when
/// the title maps pages.
///
/// What it assumes, for 2: nothing reads title memory that a submission
/// not yet run writes through such a buffer. With every submission waited
/// for that holds; with submissions in the air (the relay, on by default)
/// it does not, since the flights' rules know shader writes only by the
/// ranges copies declare. Do not combine 2 with late submissions: the host
/// warns at startup when it sees the combination, but nothing gates it.
///
/// shortcut: while a window is in place the title cannot decommit, free
/// or protect its pages (the call fails with error 87; the probe shows
/// it). The title's heaps are allocated once and kept, and nothing of the
/// kind was seen; [`title_memory_freeing`] is there for the runtime to
/// call before such a call once it takes them over.
pub(crate) fn level() -> u8 {
    static LEVEL: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *LEVEL.get_or_init(|| {
        // On by default: level 3, the fallback policy (a copy refused a device-local side is placed
        // over the title's own memory where it can be opened). Its region heaps are charged to the
        // shared budget by their whole size and that charge is in the ledger the texture queue plans
        // with, so it is admitted against the same budget as everything else; the closed review is
        // docs/research/direct-class-review.md. `VICTORY_INPLACE=0` turns it off. A test run is not
        // a host: the tests that exercise the class call its functions explicitly.
        std::env::var("VICTORY_INPLACE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(if cfg!(test) { 0 } else { 3 })
    })
}

/// `VICTORY_INPLACE_VIEW`: 0 (unset) off. 1: a window of title memory outside buffers that
/// lies in view memory (one contiguous run of one page-pool section) is placed over our own view
/// of that run instead of being copied - only where the window would otherwise be a copy in
/// system memory. The placed copy declares its shader writes to the copy machinery (Phase 5 of
/// `docs/copy-bridges.md`), so there is no flight gate. 2: title buffers too.
pub(crate) fn view_on() -> u8 {
    static ON: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_INPLACE_VIEW").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}

/// The most title memory in place at once, in bytes
/// (`VICTORY_INPLACE_MB`, 4096): opening locks the pages into the PC's
/// memory, also those the title never touched.
fn most() -> u64 {
    static MOST: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MOST.get_or_init(|| std::env::var("VICTORY_INPLACE_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(4096) << 20)
}

/// [`most`] bounded by a share of what the PC's shared budget has free: [`room_limit`]. A placed
/// heap's pages are charged to the shared budget (the CUSTOM write-back benchmark, docs section 31),
/// so what is left of that budget bounds the class on any host - no fixed ceiling is safe everywhere.
/// The groups are asked where the title lives (`IDXGIAdapter3`); without them the switch's ceiling
/// alone decides, as before.
fn admission_limit() -> u64 {
    let shared = crate::host::host()
        .and_then(|host| host.video_memory_groups())
        .map(|groups| groups[1])
        // A budget of zero is a software adapter's report, not a host without room: the ceiling
        // alone decides there (the WARP tests).
        .filter(|[budget, ..]| *budget > 0)
        .map(|[budget, used, ..]| (budget, used));
    let limit = room_limit(most(), shared).min(
        shared.map(|(budget, _)| budget / 100 * placement_percent()).unwrap_or(u64::MAX),
    );
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !SAID.swap(true, Ordering::Relaxed) {
        let (limit, ceiling) = (limit >> 20, most() >> 20);
        match shared {
            Some((budget, used)) => tracing::info!(
                limit, ceiling, free = (budget.saturating_sub(used)) >> 20, budget = budget >> 20, used = used >> 20,
                "title memory placement budget: {} MB (the switch's ceiling {} MB; the PC's shared budget has {} MB free of {}, {} in use)",
                limit, ceiling, (budget.saturating_sub(used)) >> 20, budget >> 20, used >> 20,
            ),
            None => tracing::info!(
                limit, ceiling,
                "title memory placement budget: {} MB (the switch's ceiling {} MB; the shared budget is not known)",
                limit, ceiling,
            ),
        }
    }
    limit
}

/// The most bytes of title memory in place under a share of the PC's shared budget: the more of the
/// two thirds that is left, the larger; a third of the free budget stays for the title's own
/// allocations and the frame's transient peaks. Without the system's groups, `ceiling` alone.
pub(crate) fn room_limit(ceiling: u64, shared: Option<(u64, u64)>) -> u64 {
    match shared {
        Some((budget, used)) => ceiling.min(budget.saturating_sub(used) / 3 * 2),
        None => ceiling,
    }
}

/// The share of the PC's shared budget the class may hold, in percent (`VICTORY_INPLACE_PERCENT`,
/// 15, 1..=80): a *budget* share, not a share of what happens to be free - the title's own textures
/// and targets fill most of the budget during loading, after the windows ask, so what is free then is
/// not room the class may count on. The class's region heaps are charged whole (a heap is charged by
/// its size, not by the buffer placed in it) and the charge is in the ledger the texture queue plans
/// with (see `resource.rs`), so both consumers of the budget see the same figure.
fn placement_percent() -> u64 {
    static PERCENT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *PERCENT.get_or_init(|| {
        std::env::var("VICTORY_INPLACE_PERCENT")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(|p| p.clamp(1, 80))
            .unwrap_or(15)
    })
}

/// The smallest openable stretch the window route places, in bytes (`VICTORY_INPLACE_STRETCH_KB`,
/// 0 = every stretch): a placed window costs a heap of its own on the private route, and the
/// loading frame asked for thousands of small ones, whose heaps exhausted the GPU's shared
/// memory (docs section 27). A minimum keeps the route to the runs worth a heap.
fn stretch_least() -> u64 {
    static LEAST: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *LEAST.get_or_init(|| std::env::var("VICTORY_INPLACE_STRETCH_KB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0) << 10)
}

/// What kind of backing `[start, start + len)` has for a direct placement, without opening
/// anything. The two openings the layer has (see the module comment) decide what a placement can
/// use: a committed part of one private allocation, or one run of one section through a view of
/// ours. A backing is not a virtual address: keying a decision by address alone is wrong once the
/// title remaps pages, so callers re-ask this after every mapping change.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Openability {
    /// Private memory, every page committed read-write in one allocation: [`place_part`] can
    /// open a part of it.
    Private,
    /// Title view memory whose bytes are one run of one section: our own view of that run could
    /// be opened (the mechanism `crate::port` uses for the sub-4-GiB graphics heap).
    View { section: usize, offset: u64 },
    /// Nothing can be opened over it; why.
    Refused(NotOpenable),
}

/// Why `[`Openability::Refused`]`: the range is not openable as a heap.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum NotOpenable {
    /// No view of title pages there, and not private memory committed read-write (reserved,
    /// decommitted, guarded, or memory of another kind).
    Unmapped,
    /// View memory whose pages are not one contiguous run of one section.
    Scattered,
    /// View memory with pages that are not mapped at all.
    Holes,
}

/// `[`Openability`]` of title memory `[start, start + len)`, as the view registry and Windows
/// report it now; no host object is created and the property is not reserved.
pub(crate) fn openability(start: u64, len: u64) -> Openability {
    let len = len.max(1);
    match cover(start as usize, len as usize) {
        Cover::Run(section, offset) => Openability::View { section, offset },
        Cover::Scattered => Openability::Refused(NotOpenable::Scattered),
        Cover::Holes => Openability::Refused(NotOpenable::Holes),
        Cover::None => {
            if private_whole(start as usize, len as usize) {
                Openability::Private
            } else {
                Openability::Refused(NotOpenable::Unmapped)
            }
        }
    }
}

/// In place now: windows and their bytes, title buffers and their bytes;
/// then, since the start: asks turned down because the memory is a view
/// or not private memory committed whole, because the host refused,
/// because of [`most`]; and what was let go because its memory changed.
static STATS: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];

/// Why the view route turned an ask down, since the start: the view registry's answer, so the
/// route can be judged (docs/research/direct-class-review.md section 4). The causes are the ones
/// `native_stretch` and the committed check can refuse for.
mod view_refused {
    use std::sync::atomic::{AtomicU64, Ordering};

    pub(super) const SCATTERED: usize = 0;
    pub(super) const HOLES: usize = 1;
    pub(super) const NO_VIEW: usize = 2;
    pub(super) const NOT_IMPORTABLE: usize = 3;
    pub(super) const NOT_COMMITTED: usize = 4;
    pub(super) const MIXED: usize = 5;
    pub(super) const HOST: usize = 6;
    pub(super) const CAUSES: usize = 7;

    static COUNTS: [AtomicU64; CAUSES] = [const { AtomicU64::new(0) }; CAUSES];

    pub(super) fn count(why: usize) {
        COUNTS[why].fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn counts() -> [u64; CAUSES] {
        std::array::from_fn(|i| COUNTS[i].load(Ordering::Relaxed))
    }
}

/// Why `native_stretch` would turn `[at, at + len)` down, by cause.
fn view_refusal_cause(at: usize, len: usize) -> usize {
    let v = views();
    let Some((first, bytes, section, _)) = stretch_in(&v.views, at, len) else {
        return match cover_in(&v.views, at, len) {
            Cover::Scattered => view_refused::SCATTERED,
            Cover::Holes => view_refused::HOLES,
            Cover::None => view_refused::NO_VIEW,
            Cover::Run(..) => view_refused::MIXED,
        };
    };
    let Some(identity) = v.identities.get(&first) else {
        return view_refused::NOT_IMPORTABLE;
    };
    if identity.handle != section || !identity.native_importable {
        return view_refused::NOT_IMPORTABLE;
    }
    if v.views.range(first..first.saturating_add(bytes)).any(|(&base, _)| v.identities.get(&base) != Some(identity)) {
        return view_refused::MIXED;
    }
    match v.sections.iter().find(|s| s.0 == section) {
        Some(s) if s.3 == identity.generation && s.2 => {}
        _ => return view_refused::NOT_IMPORTABLE,
    }
    view_refused::MIXED
}

/// A buffer placed over title memory, and its heap.
pub(crate) struct Placed {
    pub(crate) buffer: ID3D12Resource,
    pub(crate) heap: ID3D12Heap,
    /// The host GPU address of the title memory's first byte.
    pub(crate) gpu: u64,
    /// Bytes from the buffer's first byte to the title memory's first.
    pub(crate) bias: u64,
    /// Our own view of the section when the heap was opened on one (not on private memory):
    /// held for as long as the placed buffer lives, and unmapped after it. The heap is the field
    /// above, so it is released before the view.
    pub(crate) keep: Option<std::sync::Arc<SectionView>>,
    /// With the private route: the shared region heap this placement holds open. The last one out
    /// closes the heap, so the title can free the pages again (the pinning test below holds the
    /// rule).
    pub(crate) track: Option<RegionTrack>,
    /// The charge of the section/view region heap the placement sits in: held for as long as the
    /// heap is (the shadow keeps it), so the admission's figure is the heaps still open.
    pub(crate) charge: Option<std::sync::Arc<HeapCharge>>,
}

/// One placement's hold on a shared private region heap ([`PrivateRegion`]). Dropping it takes the
/// hold down; the last one out forgets the region, and its heap goes when the buffer's clone of it
/// does - after that the title can decommit or free those pages again.
pub(crate) struct RegionTrack {
    start: u64,
}

impl Drop for RegionTrack {
    fn drop(&mut self) {
        let mut regions = PRIVATE_REGIONS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = regions.iter().position(|r| r.start as u64 == self.start) {
            regions[i].live = regions[i].live.saturating_sub(1);
            if regions[i].live == 0 {
                regions.remove(i);
            }
        }
    }
}

/// Our own mapping of one run of a title section, kept so that a heap opened on it outlives the
/// title's own views of the same pages: the title may unmap, remap or reprotect those freely
/// while our view stands, and our heap reads the section's committed pages through it. The view
/// is unmapped when the last placed buffer that holds it is dropped, after that buffer's heap.
pub(crate) struct SectionView {
    base: usize,
}

impl SectionView {
    /// Maps `bytes` of `section` from `offset` at an address of ours. The pages must be
    /// committed (the caller checks it first); no heap is opened here.
    pub(crate) fn map(section: usize, offset: u64, bytes: usize) -> Option<std::sync::Arc<SectionView>> {
        // SAFETY: the handle of a section the runtime made and still has a view of; a view of
        // our own of a committed range (`crate::port::open_region` asks `committed` first).
        let base = unsafe { mem::MapViewOfFile(section as _, mem::FILE_MAP_WRITE, (offset >> 32) as u32, offset as u32, bytes) }.Value as usize;
        if base == 0 {
            tracing::warn!(section = format_args!("{section:#x}"), offset, bytes, error = %std::io::Error::last_os_error(), "no view of the title's pages beside its own");
            return None;
        }
        Some(std::sync::Arc::new(SectionView { base }))
    }

    pub(crate) fn base(&self) -> usize {
        self.base
    }
}

impl Drop for SectionView {
    fn drop(&mut self) {
        // SAFETY: our own view; every heap opened on it was released before this (the field
        // order of `Placed` and `Shadow::place` keeps the heap first).
        unsafe { mem::UnmapViewOfFile(mem::MEMORY_MAPPED_VIEW_ADDRESS { Value: self.base as *mut c_void }) };
    }
}

// SAFETY: a mapping may be made and unmapped on any thread.
unsafe impl Send for SectionView {}
// SAFETY: as above.
unsafe impl Sync for SectionView {}

/// The most private memory one region heap may pin, in bytes: a region is opened once and its
/// buffers are placed in it at their offsets, so the heaps the whole-window route makes number
/// dozens rather than one per window (section 27's thousands were one heap a stretch). Bounded so
/// an opened heap never pins a whole large allocation: opening locks every page of its range into
/// the PC's memory (docs section 10).
const PRIVATE_REGION_MOST: usize = 8 << 20;

/// A heap opened over one committed run of private title memory, shared by the placements whose
/// ranges fall in it: one heap per run, not per placed window.
struct PrivateRegion {
    start: usize,
    end: usize,
    heap: ID3D12Heap,
    /// Placements holding this heap open; the last dropping closes it.
    live: usize,
    /// The heap's charge to the shared budget, held while the heap lives.
    charge: std::sync::Arc<HeapCharge>,
}

static PRIVATE_REGIONS: std::sync::Mutex<Vec<PrivateRegion>> = std::sync::Mutex::new(Vec::new());

static PRIVATE_HEAPS: AtomicU64 = AtomicU64::new(0);

/// How many private region heaps are cached now (for the tests).
#[cfg(test)]
pub(crate) fn private_region_count() -> usize {
    PRIVATE_REGIONS.lock().unwrap_or_else(|e| e.into_inner()).len()
}

/// The heap over the committed private run that holds `[at, end)` (64 KiB lines), opened if no
/// cached region covers it; and the title address that run starts at. A region is bounded to
/// [`PRIVATE_REGION_MOST`]; a range that needs more than that is opened as several. The cached
/// vector only reuses heaps: dropping an entry is safe, the buffers placed in it keep the heap.
fn private_region_for(device: &ID3D12Device, at: usize, end: usize) -> Result<(ID3D12Heap, usize, std::sync::Arc<HeapCharge>), PartRefused> {
    let mut regions = PRIVATE_REGIONS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = regions.iter().position(|r| r.start <= at && end <= r.end) {
        regions[i].live += 1;
        return Ok((regions[i].heap.clone(), regions[i].start, regions[i].charge.clone()));
    }
    // The committed private run around the ask, bounded to one region's span: a heap is charged to
    // the shared budget by its whole size, so a window of 6 MiB gets a region of at most
    // `PRIVATE_REGION_MOST` around it (16 MiB before the review measured a 26 MiB heap for a 6 MiB
    // window), and the span is centred on the ask so the region covers what is beside it in either
    // direction.
    let ask = end.saturating_sub(at);
    let span = PRIVATE_REGION_MOST.max(ask);
    let low = at.saturating_sub(span.saturating_sub(ask) / 2);
    let high = low.saturating_add(span);
    let Some((from, to)) = private_stretch(at as u64, end as u64, (low as u64, high as u64)) else {
        return Err(PartRefused::NotOpenable);
    };
    let (from, to) = (from as usize, to as usize);
    if !private_whole(from, to - from) {
        return Err(PartRefused::NotOpenable);
    }
    let bytes = (to - from) as u64;
    if !heap_room(bytes) {
        return Err(PartRefused::Room);
    }
    let heap = match open(device, From::Part(from, to - from)) {
        Ok(heap) => heap,
        Err(e) => return Err(PartRefused::Host(e)),
    };
    let charge = charge_heap(bytes);
    let n = PRIVATE_HEAPS.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 8 || n.is_power_of_two() {
        tracing::info!(
            start = format_args!("{from:#x}"),
            bytes,
            "a run of private memory opened as one heap for the windows placed in it"
        );
    }
    // The cache only reuses heaps: dropping an entry never frees what a placed buffer holds, so
    // it is kept short by forgetting the entries when it has grown (bounded pinning).
    let full = regions.len() >= 64;
    if full {
        regions.clear();
    }
    regions.push(PrivateRegion { start: from, end: to, heap: heap.clone(), live: 1, charge: charge.clone() });
    Ok((heap, from, charge))
}

/// Title memory `[at, at + len)` is about to show something else: the region heaps there are
/// dropped from the cache (the buffers placed in them, if any, keep the heap until they go).
fn forget_private_regions(at: usize, len: usize) {
    let end = at.saturating_add(len);
    let mut regions = PRIVATE_REGIONS.lock().unwrap_or_else(|e| e.into_inner());
    regions.retain(|r| r.end <= at || r.start >= end);
}
/// Why [`place_part`] could not place a buffer.
#[derive(Debug)]
pub(crate) enum PartRefused {
    /// The memory is not private memory committed whole: nothing was asked of the host.
    NotOpenable,
    /// The shared budget's room (or the class's share of it) does not hold the heap it needs.
    Room,
    /// The host refused the heap or the placed buffer.
    Host(windows::core::Error),
}

/// Opens the 64 KiB pages that hold title memory `[start, start + len)`
/// as a heap of their own and places one buffer over all of them.
pub(crate) fn place_part(device: &ID3D12Device, start: u64, len: u64) -> Result<Placed, PartRefused> {
    let at = start & !(K64 as u64 - 1);
    let bytes = (start + len.max(1)).next_multiple_of(K64 as u64) - at;
    if !private_whole(at as usize, bytes as usize) {
        return Err(PartRefused::NotOpenable);
    }
    // A heap over the committed run around the ask, shared with the placements that fall in it.
    let (heap, region_start, charge) = private_region_for(device, at as usize, (at + bytes) as usize)?;
    let track = RegionTrack { start: region_start as u64 };
    let offset = at - region_start as u64;
    let buffer = match place(device, &heap, offset, bytes) {
        Ok(buffer) => buffer,
        Err(e) => {
            drop(track);
            return Err(PartRefused::Host(e));
        }
    };
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() } + (start - at);
    Ok(Placed { buffer, heap, gpu, bias: start - at, keep: None, track: Some(track), charge: Some(charge) })
}

/// Title memory `[start, start + len)` in place, for a window outside
/// buffers or a title buffer, if [`level`] asks for it and the memory can
/// be opened; `None` leaves the caller to make a copy, as before.
///
/// This is the first mechanism's policy (`VICTORY_INPLACE=1`, `=2`), which places a copy
/// wherever the memory can be opened. `=3` and more is the fallback policy
/// ([`place_fallback`]): it places only where the copy would otherwise stay in system memory,
/// so it must not also be taken by this path for a copy a device-local side would have served.
pub(crate) fn place_for(start: u64, len: u64, window: bool) -> Option<Placed> {
    let level = level();
    if level >= 3 || level < if window { 1 } else { 2 } {
        return None;
    }
    place_private(start, len, window)
}

/// Private title memory in place, if it can be opened; `None` leaves the caller to make a copy.
/// No switch here: the callers that ask it have done that ([`place_for`], [`place_fallback`]).
fn place_private(start: u64, len: u64, window: bool) -> Option<Placed> {
    // What the backing is, without opening anything. Only private memory is opened by this
    // stage; view memory is turned down here (a later stage opens a view of a section run) and
    // costs nothing to classify: the view registry already knows.
    match openability(start, len) {
        Openability::Private => {}
        Openability::View { section, offset } => {
            STATS[4].fetch_add(1, Ordering::Relaxed);
            crate::residency::direct_refused(len, crate::residency::NoDirect::NotOpenable);
            if STATS[4].load(Ordering::Relaxed) <= 8 {
                tracing::debug!(
                    start = format_args!("{start:#x}"),
                    len,
                    section = format_args!("{section:#x}"),
                    offset,
                    "title memory is a view of a section run: not opened by this stage"
                );
            }
            return None;
        }
        Openability::Refused(why) => {
            STATS[4].fetch_add(1, Ordering::Relaxed);
            crate::residency::direct_refused(len, crate::residency::NoDirect::NotOpenable);
            if STATS[4].load(Ordering::Relaxed) <= 8 {
                tracing::debug!(start = format_args!("{start:#x}"), len, ?why, "title memory cannot be opened: a copy instead");
            }
            return None;
        }
    }
    let placed = STATS[1].load(Ordering::Relaxed) + STATS[3].load(Ordering::Relaxed);
    if placed + len > most() {
        STATS[6].fetch_add(1, Ordering::Relaxed);
        crate::residency::direct_refused(len, crate::residency::NoDirect::Cap);
        return None;
    }
    if placed + len > admission_limit() {
        STATS[8].fetch_add(1, Ordering::Relaxed);
        crate::residency::direct_refused(len, crate::residency::NoDirect::Room);
        return None;
    }
    let Some(host) = crate::host::host() else {
        crate::residency::direct_refused(len, crate::residency::NoDirect::HostUnavailable);
        return None;
    };
    if !part_opening(&host.device) {
        crate::residency::direct_refused(len, crate::residency::NoDirect::HostUnavailable);
        return None;
    }
    match place_part(&host.device, start, len) {
        Ok(placed) => {
            counted(window, len);
            Some(placed)
        }
        Err(PartRefused::NotOpenable) => {
            STATS[4].fetch_add(1, Ordering::Relaxed);
            crate::residency::direct_refused(len, crate::residency::NoDirect::NotOpenable);
            None
        }
        Err(PartRefused::Room) => {
            STATS[8].fetch_add(1, Ordering::Relaxed);
            crate::residency::direct_refused(len, crate::residency::NoDirect::Room);
            None
        }
        Err(PartRefused::Host(e)) => {
            crate::residency::direct_refused(len, crate::residency::NoDirect::HostRefused);
            if STATS[5].fetch_add(1, Ordering::Relaxed) < 8 {
                tracing::warn!(start = format_args!("{start:#x}"), len, error = %e, "title memory not opened in place: a copy instead");
            }
            None
        }
    }
}

/// Whether the device has the part-opening call (`ID3D12Device13`,
/// `OpenExistingHeapFromAddress1`), asked once per process: without it every placement is refused
/// as `HostUnavailable` and the copy is made as before, without a failed host call per ask.
pub(crate) fn part_opening(device: &ID3D12Device) -> bool {
    static CAPABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CAPABLE.get_or_init(|| device.cast::<ID3D12Device13>().is_ok())
}

/// The most title memory one section/view region heap covers, in bytes (`VICTORY_INPLACE_HEAP_KB`
/// sets it): a heap opened on memory the process has is charged to the PC's shared budget by its
/// whole size, and a heap over a 512 MB run of the page pool for a 6 MB window took the class to
/// that line with a few dozen windows placed (measured 2026-11-30: 63 windows/406 MB placed, the
/// shared budget at 7,439 of 7,183 MB and a device removal). A heap is cut to the ask in 16 MiB
/// lines instead, so what it charges is what it serves.
fn heap_area_most() -> u64 {
    static MOST: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MOST.get_or_init(|| std::env::var("VICTORY_INPLACE_HEAP_KB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(16 << 10) << 10)
}

/// Bytes of section/view region heaps alive now: the charge they make to the PC's shared budget
/// (a heap is charged by its whole size, whatever part of it a buffer uses). Admission compares
/// this with the room the budget has left, so the class stops before the budget is spent, not
/// after (the measured overrun above).
static HEAP_CHARGE: AtomicU64 = AtomicU64::new(0);

/// One region heap's charge, counted while the heap lives: held by the region cache and by every
/// buffer placed in the heap, so the figure is the heaps the card still has.
pub(crate) struct HeapCharge {
    bytes: u64,
}

impl Drop for HeapCharge {
    fn drop(&mut self) {
        HEAP_CHARGE.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

/// Whether a section/view region heap of `bytes` still fits the room the shared budget leaves.
fn heap_room(bytes: u64) -> bool {
    HEAP_CHARGE.load(Ordering::Relaxed).saturating_add(bytes) <= admission_limit()
}

/// Counts a region heap of `bytes` as charged, handing back the charge with the heap.
fn charge_heap(bytes: u64) -> std::sync::Arc<HeapCharge> {
    HEAP_CHARGE.fetch_add(bytes, Ordering::Relaxed);
    std::sync::Arc::new(HeapCharge { bytes })
}

/// A section's size in bytes as the view registry recorded it (`title_memory_section`).
fn section_bytes(section: usize) -> Option<u64> {
    views().sections.iter().find(|s| s.0 == section).map(|s| s.1)
}

/// A heap over one run of a section, shared by the placements whose title addresses fall in it:
/// one heap per run, not per copy. It is opened either on the section itself (the section being
/// committed up front: `OpenExistingHeapFromFileMapping`, no view of ours and nothing locked) or on
/// our own view of the run (a reserved section, which that call refuses). The run is forgotten when
/// the title shows other pages there; a placed buffer keeps its heap, and the heap the section.
struct Region {
    /// The title addresses the heap's bytes are shown at, 64 KiB aligned.
    start: u64,
    end: u64,
    heap: ID3D12Heap,
    /// What the heap charges the shared budget while it lives.
    charge: std::sync::Arc<HeapCharge>,
    /// Our own view of the run, when the heap was opened on one (a reserved section).
    view: Option<std::sync::Arc<SectionView>>,
    /// The heap offset that `start`'s bytes are at: 0 on our own view (the heap starts at the
    /// run's first title address), the section offset of the run on the section itself.
    base: u64,
}

/// `VICTORY_INPLACE_SECTION=1`: a run of page-pool memory whose section is committed is opened as
/// a heap on the section itself, which locks no pages (the probe: 256 MiB in 0.2 ms and no working
/// set), instead of on our own view of it, which locks the pages it holds. Needs the page pool's
/// sections committed (`VICTORY_SECTION_COMMIT=1` in the runtime); a reserved section is refused
/// here and taken by the view path below as before.
fn section_heaps() -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("VICTORY_INPLACE_SECTION").is_some_and(|v| v == "1"));
    *ON
}

static SECTION_HEAPS: AtomicU64 = AtomicU64::new(0);

static REGIONS: std::sync::Mutex<Vec<Region>> = std::sync::Mutex::new(Vec::new());

/// How many section runs are open right now (for the tests).
#[cfg(test)]
pub(crate) fn region_count() -> usize {
    REGIONS.lock().unwrap_or_else(|e| e.into_inner()).len()
}

/// What [`region_for`] hands back.
struct RegionHeap {
    heap: ID3D12Heap,
    view: Option<std::sync::Arc<SectionView>>,
    start: u64,
    base: u64,
    charge: std::sync::Arc<HeapCharge>,
}

/// The heap over the section run that holds `[at, end)` (64 KiB aligned), opened if none does,
/// the title address the run starts at, and the heap offset of that address.
fn region_for(device: &ID3D12Device, at: u64, end: u64) -> Result<RegionHeap, (crate::residency::NoDirect, String)> {
    region_for_with(device, at, end, section_heaps())
}

fn region_for_with(device: &ID3D12Device, at: u64, end: u64, on_section: bool) -> Result<RegionHeap, (crate::residency::NoDirect, String)> {
    use crate::residency::NoDirect;
    let mut regions = REGIONS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(r) = regions.iter().find(|r| r.start <= at && end <= r.end) {
        return Ok(RegionHeap { heap: r.heap.clone(), view: r.view.clone(), start: r.start, base: r.base, charge: r.charge.clone() });
    }
    // The run of the title's views that holds the ask; the heap serves a part of it, never more
    // than [`heap_area_most`] - a heap is charged to the shared budget by its whole size, so a
    // heap sized to the run charged the class for the pages of a 512 MB run that one 6 MB window
    // used. The duplicated handle is alive until the heap is opened: it is the exact section
    // generation the eligibility check was made against.
    let Some(stretch) = native_stretch(at as usize, (end - at) as usize) else {
        view_refused::count(view_refusal_cause(at as usize, (end - at) as usize));
        return Err((NoDirect::NotOpenable, format!("not one run of one section: {:?}", cover(at as usize, (end - at) as usize))));
    };
    let (run_start, run_bytes, run_offset) = (stretch.first as u64, stretch.bytes as u64, stretch.offset);
    let run_section = stretch.section as usize;
    let registered = stretch.registered;
    let k = K64 as u64;
    let ask_start = at & !(k - 1);
    let ask_end = end.next_multiple_of(k);
    let run_end = run_start + run_bytes;
    if ask_start < run_start || ask_end > run_end {
        return Err((NoDirect::NotOpenable, "the ask is not one run of one section".to_owned()));
    }
    let span = heap_area_most().max(ask_end - ask_start);
    let area_start = ask_start;
    let area_end = (area_start + span).min(run_end);
    let area_bytes = area_end - area_start;
    let section_offset = run_offset + (area_start - run_start);
    // On the section itself when it is committed and charging the whole section is not waste (the
    // run is half of it or more): no view of ours, nothing locked. A reserved section is refused
    // by the host call and the view path below takes it as before.
    if on_section
        && let Some(bytes) = section_bytes(registered)
        && bytes <= heap_area_most().max(area_bytes)
        && area_bytes * 2 >= bytes
        && heap_room(bytes)
        && let Ok(heap) = open(device, From::Section(run_section))
    {
        let charge = charge_heap(bytes);
        let n = SECTION_HEAPS.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= 8 || n.is_power_of_two() {
            tracing::info!(
                first = format_args!("{area_start:#x}"),
                bytes,
                "a section opened as one heap (no view, nothing locked)"
            );
        }
        regions.push(Region { start: area_start, end: area_end, heap: heap.clone(), charge: charge.clone(), view: None, base: section_offset });
        // The heap holds the section; the duplicated handle goes with `stretch`.
        return Ok(RegionHeap { heap, view: None, start: area_start, base: section_offset, charge });
    }
    if !heap_room(area_bytes) {
        return Err((NoDirect::Room, format!("a heap of {area_bytes} bytes would pass the room left in the shared budget")));
    }
    let Some(view) = SectionView::map(run_section, section_offset, area_bytes as usize) else {
        return Err((NoDirect::HostRefused, "no view of the run".to_owned()));
    };
    if !committed(view.base(), area_bytes as usize) {
        view_refused::count(view_refused::NOT_COMMITTED);
        return Err((NoDirect::NotOpenable, "pages of the run are not committed".to_owned()));
    }
    let heap = match open(device, From::Part(view.base(), area_bytes as usize)) {
        Ok(heap) => heap,
        Err(e) => {
            view_refused::count(view_refused::HOST);
            return Err((NoDirect::HostRefused, format!("refused by the host: {e}")));
        }
    };
    let charge = charge_heap(area_bytes);
    regions.push(Region { start: area_start, end: area_end, heap: heap.clone(), charge: charge.clone(), view: Some(view.clone()), base: 0 });
    Ok(RegionHeap { heap, view: Some(view), start: area_start, base: 0, charge })
}

/// The title shows other pages at `[at, at + len)`: the region heaps there are dropped (what was
/// placed over them is let go by the caller); a view stays mapped while a placed buffer holds it.
fn forget_regions(at: usize, len: usize) {
    let (at, end) = (at as u64, (at as u64).saturating_add(len as u64));
    let mut regions = REGIONS.lock().unwrap_or_else(|e| e.into_inner());
    regions.retain(|r| r.end <= at || r.start >= end);
}

/// [`place_view_checked`]'s work: the shared heap of the section run that holds
/// `[start, start + len)`, and one buffer placed in it over the aligned range. `Err` is the
/// reason a copy must be made and what the registry said.
fn place_view_part(device: &ID3D12Device, start: u64, len: u64) -> Result<Placed, (crate::residency::NoDirect, String)> {
    place_view_part_with(device, start, len, section_heaps())
}

fn place_view_part_with(device: &ID3D12Device, start: u64, len: u64, on_section: bool) -> Result<Placed, (crate::residency::NoDirect, String)> {
    use crate::residency::NoDirect;
    let at = start & !(K64 as u64 - 1);
    let end = (start + len.max(1)).next_multiple_of(K64 as u64);
    let bytes = end - at;
    let region = region_for_with(device, at, end, on_section)?;
    let buffer = match place(device, &region.heap, region.base + (at - region.start), bytes) {
        Ok(buffer) => buffer,
        Err(e) => return Err((NoDirect::HostRefused, format!("no buffer placed in the heap: {e}"))),
    };
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() } + (start - at);
    Ok(Placed { buffer, heap: region.heap, gpu, bias: start - at, keep: region.view, track: None, charge: Some(region.charge) })
}

/// [`place_fallback`]'s view-memory path, without the switch: our own view
/// of the aligned run of the section that holds `[start, start + len)`, a heap on it and a buffer
/// placed over it, with the in-place byte cap and the refusals counted.
fn place_view_checked(start: u64, len: u64, window: bool) -> Option<Placed> {
    use crate::residency::NoDirect;
    let at = start & !(K64 as u64 - 1);
    let bytes = (start + len.max(1)).next_multiple_of(K64 as u64) - at;
    let placed = STATS[1].load(Ordering::Relaxed) + STATS[3].load(Ordering::Relaxed);
    if placed + bytes > most() {
        STATS[6].fetch_add(1, Ordering::Relaxed);
        crate::residency::direct_refused(bytes, NoDirect::Cap);
        return None;
    }
    if placed + bytes > admission_limit() {
        STATS[8].fetch_add(1, Ordering::Relaxed);
        crate::residency::direct_refused(bytes, NoDirect::Room);
        return None;
    }
    let Some(host) = crate::host::host() else {
        crate::residency::direct_refused(bytes, NoDirect::HostUnavailable);
        return None;
    };
    if !part_opening(&host.device) {
        crate::residency::direct_refused(bytes, NoDirect::HostUnavailable);
        return None;
    }
    match place_view_part(&host.device, start, len) {
        Ok(placed) => {
            counted(window, len);
            Some(placed)
        }
        Err((why, message)) => {
            let stat = if matches!(why, NoDirect::HostRefused) { 5 } else { 4 };
            let n = STATS[stat].fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 8 || n.is_power_of_two() {
                tracing::warn!(start = format_args!("{start:#x}"), len, window, %message, "title memory not in place: a copy instead");
            }
            crate::residency::direct_refused(len, why);
            None
        }
    }
}

/// The largest stretch of private memory committed read-write, in one allocation, that holds
/// `[start, end)` and lies inside `clamp` (on 64 KiB lines).
fn private_stretch(start: u64, end: u64, clamp: (u64, u64)) -> Option<(u64, u64)> {
    const K: u64 = K64 as u64;
    let mut from = (start & !(K - 1)).max(clamp.0);
    let mut to = end.max(start + 1).next_multiple_of(K).min(clamp.1);
    if from > start || to < end {
        return None;
    }
    let page = |at: u64| -> Option<mem::MEMORY_BASIC_INFORMATION> {
        // SAFETY: plain data filled in by the query.
        let mut info: mem::MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a valid out pointer of the right size.
        (unsafe { mem::VirtualQuery(at as *const c_void, &mut info, size_of_val(&info)) } != 0).then_some(info)
    };
    let first = page(from)?;
    if first.State != mem::MEM_COMMIT || first.Type != mem::MEM_PRIVATE || first.Protect != mem::PAGE_READWRITE {
        return None;
    }
    let allocation = first.AllocationBase as u64;
    let whole = |q: &mem::MEMORY_BASIC_INFORMATION| {
        q.AllocationBase as u64 == allocation
            && q.State == mem::MEM_COMMIT
            && q.Type == mem::MEM_PRIVATE
            && q.Protect == mem::PAGE_READWRITE
    };
    while from > clamp.0 {
        let Some(q) = page(from - K) else { break };
        if !whole(&q) {
            break;
        }
        from -= K;
    }
    while to < clamp.1 {
        let Some(q) = page(to) else { break };
        if !whole(&q) {
            break;
        }
        to += K;
    }
    (from <= start && to >= end && private_whole(from as usize, (to - from) as usize)).then_some((from, to))
}

/// The largest stretch of title view memory that is one run of one section and holds
/// `[start, end)`, clamped to `clamp` on 64 KiB lines.
fn view_stretch(start: u64, end: u64, clamp: (u64, u64)) -> Option<(u64, u64)> {
    let len = end.saturating_sub(start).max(1);
    let (first, bytes, _, _) = stretch_in(&views().views, start as usize, len as usize)?;
    let from = (first as u64).max(clamp.0);
    let to = (first as u64 + bytes as u64).min(clamp.1);
    (from <= start && to >= end).then_some((from, to))
}

/// A placed window over the largest openable stretch that holds the ask `[start, end)` and lies
/// inside `clamp`: the page pool's view memory first (`VICTORY_INPLACE_VIEW`), then private
/// memory (`VICTORY_INPLACE=3`), on the same terms as [`place_fallback`]. A window whose own
/// range is holed or scattered across sections cannot be one placed buffer; the stretch that
/// holds what a draw asked for can be, which is what this is for. `None` leaves the caller to
/// make a copy. Returns the placement and the title range it covers.
#[allow(dead_code)] // Not wired: ask-level stretches duplicate a window's coverage (docs section 30); kept for a whole-window multi-run design.
pub(crate) fn place_stretch(start: u64, end: u64, clamp: (u64, u64), window: bool) -> Option<(Placed, u64, u64)> {
    let made = place_stretch_paths(start, end, clamp, window, fallback_paths(level(), view_on(), window));
    if let Some((_, from, to)) = &made {
        tracing::info!(start = format_args!("{start:#x}"), end = format_args!("{end:#x}"), from = format_args!("{from:#x}"), to = format_args!("{to:#x}"), "a window's openable stretch placed");
    }
    made
}

/// [`place_stretch`] with the paths given, for the tests: `(view memory, private memory)`.
fn place_stretch_paths(start: u64, end: u64, clamp: (u64, u64), window: bool, (view, private): (bool, bool)) -> Option<(Placed, u64, u64)> {
    let sensible = |from: u64, to: u64| -> bool {
        if to <= from || to - from > 16 << 20 || from > start || to < end {
            tracing::error!(start = format_args!("{start:#x}"), end = format_args!("{end:#x}"), from = format_args!("{from:#x}"), to = format_args!("{to:#x}"), "in place stretch refused: not a sensible range for the ask");
            return false;
        }
        to - from >= stretch_least()
    };
    if view
        && let Some((from, to)) = view_stretch(start, end, clamp)
        && sensible(from, to)
        && let Some(placed) = place_view_checked(from, to - from, window)
    {
        return Some((placed, from, to));
    }
    if private
        && let Some((from, to)) = private_stretch(start, end, clamp)
        && sensible(from, to)
        && let Some(placed) = place_private(from, to - from, window)
    {
        return Some((placed, from, to));
    }
    None
}

/// Which direct-placement paths a copy that was refused a device-local side may take, in order:
/// the page pool's view memory (`VICTORY_INPLACE_VIEW`), then private memory
/// (`VICTORY_INPLACE=3` and more, the fallback substitution). Pure, so the policy can be tested
/// without a device or the environment.
fn fallback_paths(level: u8, view: u8, window: bool) -> (bool, bool) {
    let view = view >= if window { 1 } else { 2 };
    let private = level >= 3;
    (view, private)
}

/// A direct placement where the policy refused the copy a device-local side: first the page
/// pool's view memory, then private memory. Those are exactly the copies that would otherwise
/// stay in system memory, so the memory class does not change; a carded copy is never replaced.
///
/// `None` leaves the caller to make the copy as before, which is the behaviour with the switches
/// off. Every refusal of an asked-for path is counted with its reason.
pub(crate) fn place_fallback(start: u64, len: u64, window: bool) -> Option<Placed> {
    let (view, private) = fallback_paths(level(), view_on(), window);
    if view && let Some(placed) = place_view_checked(start, len, window) {
        return Some(placed);
    }
    if private && let Some(placed) = place_private(start, len, window) {
        return Some(placed);
    }
    None
}

/// `VICTORY_INPLACE_TRACE=1`: every count and every drop of a placed body is logged with its
/// bytes, so a place/drop pairing that does not balance (the live figure went negative once,
/// docs section 26) can be found in a run.
fn trace() -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("VICTORY_INPLACE_TRACE").is_some_and(|v| v == "1"));
    *ON
}

/// Something placed elsewhere (`crate::port`) in the same form: counted as
/// [`place_for`] counts, so that [`gone`] takes it off again.
pub(crate) fn counted(window: bool, bytes: u64) {
    let at = if window { 0 } else { 2 };
    STATS[at].fetch_add(1, Ordering::Relaxed);
    STATS[at + 1].fetch_add(bytes, Ordering::Relaxed);
    if trace() {
        tracing::info!(window, bytes, live = STATS[at + 1].load(Ordering::Relaxed), "in place: counted");
    }
}

/// What [`place_for`] gave is gone.
pub(crate) fn gone(window: bool, bytes: u64) {
    let at = if window { 0 } else { 2 };
    STATS[at].fetch_sub(1, Ordering::Relaxed);
    STATS[at + 1].fetch_sub(bytes, Ordering::Relaxed);
    if trace() {
        tracing::info!(window, bytes, live = STATS[at + 1].load(Ordering::Relaxed), "in place: gone");
    }
}

/// Bytes of region heaps alive now: the class's charge to the PC's shared budget, for the ledger
/// the texture queue plans with (`resource.rs`).
pub(crate) fn heap_charge() -> u64 {
    HEAP_CHARGE.load(Ordering::Relaxed)
}

/// `VICTORY_SEND_DIRECT=1` (off by default): the send bridge's title read is done by the GPU. A
/// copy-only placement is opened over the copy's title pages (heap + placed buffer, used only as a
/// `CopyBufferRegion` source, never bound to a shader and never transitioned out of COMMON, so the
/// pages do not pin - the probe, and the hardware test `copy_queue_reads_a_placed_heap`), and the
/// COPY queue reads the dirty runs from it into the submission's own send memory at `card_take`,
/// the CPU waiting for that copy before the submission continues. The bytes are therefore the
/// at-prepare bytes, as the CPU read made them, and the destination and every downstream invariant
/// are unchanged. The CPU read is skipped: the measured send take is 5.77-23.82 ms a frame.
pub(crate) fn send_direct_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_SEND_DIRECT").is_ok_and(|v| v.trim() == "1"))
}

/// The most bytes of title pages a send source may have open at once (`VICTORY_SEND_DIRECT_MB`,
/// 512 MB): the heaps charge the PC's shared budget while they stand.
fn send_source_most() -> u64 {
    static MOST: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MOST.get_or_init(|| {
        std::env::var("VICTORY_SEND_DIRECT_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(512) << 20
    })
}

/// A copy-only placement over one title buffer's pages, for the send bridge: the heap and the placed
/// buffer the COPY queue reads from. Dropped when the copy's memory is freed ([`release_send_sources`])
/// or let go as a whole; copy-only use never pins the pages, so the drop needs no coordination of its
/// own beyond the flights having been settled by the caller.
impl Drop for SendSource {
    fn drop(&mut self) {
        SEND_SOURCE_BYTES.fetch_sub(self.len as u64, Ordering::Relaxed);
        SEND_SOURCE_STATS[1].fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) struct SendSource {
    pub(crate) placed: Placed,
    pub(crate) start: usize,
    pub(crate) len: usize,
    /// The title memory under it is about to show something else (a remap): no send may use it
    /// again, and the next take drops it ([`invalidate_send_sources`]).
    pub(crate) dead: std::sync::atomic::AtomicBool,
}

// SAFETY: the placement's D3D12 objects are free-threaded, its section view and charge are Arcs, and
// the flag is atomic.
unsafe impl Send for SendSource {}
unsafe impl Sync for SendSource {}

/// Bytes of send sources open now, and their count, for the cap and the line.
static SEND_SOURCE_BYTES: AtomicU64 = AtomicU64::new(0);
pub(crate) static SEND_SOURCE_STATS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The copies whose send source exists, by title range, with the copy's own `Arc` (weak) so the
/// source is dropped when the copy's memory is freed.
static SEND_SOURCES: std::sync::Mutex<Vec<(usize, usize, std::sync::Weak<crate::shadow::Shadow>)>> = std::sync::Mutex::new(Vec::new());

/// Opens a copy-only placement over `[start, start + len)` of title memory for the send bridge, if
/// the memory can be opened whole (private committed whole; the same rule as the other placements)
/// and the source cap allows it. `None` leaves the send on the checked CPU read.
pub(crate) fn send_source(start: u64, len: u64) -> Option<std::sync::Arc<SendSource>> {
    let host = crate::host::host()?;
    if SEND_SOURCE_BYTES.load(Ordering::Relaxed) + len > send_source_most() {
        SEND_SOURCE_STATS[3].fetch_add(1, Ordering::Relaxed);
        return None;
    }
    if !private_whole(start as usize, len as usize) {
        SEND_SOURCE_STATS[3].fetch_add(1, Ordering::Relaxed);
        return None;
    }
    let placed = match place_part(&host.device, start, len) {
        Ok(placed) => placed,
        Err(why) => {
            SEND_SOURCE_STATS[3].fetch_add(1, Ordering::Relaxed);
            if trace() {
                tracing::debug!(start = format_args!("{start:#x}"), len, ?why, "no copy-only placement for a send source");
            }
            return None;
        }
    };
    SEND_SOURCE_BYTES.fetch_add(len, Ordering::Relaxed);
    SEND_SOURCE_STATS[0].fetch_add(1, Ordering::Relaxed);
    Some(std::sync::Arc::new(SendSource { placed, start: start as usize, len: len as usize, dead: std::sync::atomic::AtomicBool::new(false) }))
}

/// Notes `shadow` among the copies whose send source is live, so a title memory free can drop it.
pub(crate) fn register_send_source(shadow: &std::sync::Arc<crate::shadow::Shadow>) {
    let mut sources = SEND_SOURCES.lock().unwrap_or_else(|e| e.into_inner());
    sources.retain(|(_, _, weak)| weak.strong_count() > 0);
    let (start, len) = shadow.span();
    sources.push((start as usize, len as usize, std::sync::Arc::downgrade(shadow)));
}

/// Title memory `[at, at + len)` is about to be freed or decommitted: the send sources over it are
/// dropped by their copies (`Shadow::drop_send_source`) so the heaps close before the title's call.
/// The calls are made after the flights are settled ([`crate::host::release_at_rest`]).
pub(crate) fn release_send_sources(at: usize, len: usize) -> u64 {
    let end = at.saturating_add(len);
    let shadows: Vec<std::sync::Arc<crate::shadow::Shadow>> = {
        let mut sources = SEND_SOURCES.lock().unwrap_or_else(|e| e.into_inner());
        let mut live = Vec::new();
        let mut kept = Vec::new();
        for entry in sources.drain(..) {
            match entry.2.upgrade() {
                Some(shadow) => {
                    if entry.0 < end && entry.0.saturating_add(entry.1) > at {
                        live.push(shadow);
                    } else {
                        kept.push((entry.0, entry.1, entry.2));
                    }
                }
                None => {}
            }
        }
        *sources = kept;
        live
    };
    let mut released = 0u64;
    for shadow in shadows {
        if shadow.drop_send_source() {
            released += 1;
        }
    }
    released
}

/// Title memory `[at, at + len)` is being remapped (the non-blocking hook): a send source over it
/// must not be used again; it is marked dead and the next take (or a free) drops it.
pub(crate) fn invalidate_send_sources(at: usize, len: usize) {
    let end = at.saturating_add(len);
    let mut sources = SEND_SOURCES.lock().unwrap_or_else(|e| e.into_inner());
    sources.retain(|(start, n, weak)| {
        match weak.upgrade() {
            Some(shadow) => {
                if *start < end && start.saturating_add(*n) > at {
                    shadow.invalidate_send_source();
                }
                true
            }
            None => false,
        }
    });
}

/// The carded class's placement (`VICTORY_INPLACE_CARDED=1`): a big title buffer the card policy
/// would keep in the card's memory, placed in private title memory when it can be opened whole.
/// No level gate - the switch is the policy - but `VICTORY_INPLACE=0` still turns everything off,
/// and view memory is left to the window path (scattered pages).
pub(crate) fn place_carded(start: u64, len: u64) -> Option<Placed> {
    if !carded_on() || level() == 0 {
        return None;
    }
    place_private(start, len, false)
}

/// `VICTORY_INPLACE_CARDED=1` (off by default): the big title buffers the card policy puts in the
/// card's memory are placed in the title's own pages too - no copy, no send, no refresh, no merge.
/// The design's probe (pc-native-memory.md:217-235) says an opened heap whose resource ever takes a
/// barrier out of COMMON stays pinned until the process ends, so this is the class the runtime
/// coordination (`title_memory_release`) exists for; it is off by default and its A/B is the
/// open question.
pub(crate) fn carded_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_INPLACE_CARDED").is_ok_and(|v| v.trim() == "1"))
}

/// Whether anything is in place at all (a quick look, for callers that
/// would have to ask the system for a range first).
pub(crate) fn holds_any() -> bool {
    STATS[0].load(Ordering::Relaxed) + STATS[2].load(Ordering::Relaxed) != 0 || crate::port::holds_any()
}

/// Title memory `[at, at + len)` is about to show something else, or the
/// title is about to decommit, free or protect it: what is in place there
/// is let go (the tables forget it; its heap goes when the last list and
/// slot that hold it do). Called for memory the runtime maps anew, and
/// before the title's own `VirtualFree` (`crate::watch::title_memory_freed`).
/// The Direct runtime coordination (`VICTORY_INPLACE_RELEASE=1`, off by default): what is in place
/// over `[at, at + len)` is let go first - taken out of the tables, the flights in the air settled
/// and their lists recycled, every placed copy nothing else names freed now, which drops its buffer
/// and closes its heap and unpins the title's pages - so the title's `VirtualFree`/`VirtualProtect`
/// that is about to run can go through. A copy a slot or a list still names goes back to the
/// deferred retirement and the kernel call is left to fail as before (nothing unproven is destroyed).
/// `len` 0 means the whole allocation at `at`. Called from a thread of the title's before its kernel
/// call; returns how many placed copies were released.
pub fn title_memory_release(at: usize, len: usize) -> u64 {
    // The send bridge's copy-only placements (VICTORY_SEND_DIRECT) over the memory must close before
    // the title's call as well: their heaps are opened on the same pages, and copy-only use pins
    // nothing, so settling the flights and dropping them is enough. This part is not behind
    // VICTORY_INPLACE_RELEASE: it belongs to the send switch.
    if send_direct_on() {
        let bytes = if len != 0 { len } else { crate::watch::allocation_end(at, at).saturating_sub(at) };
        if bytes != 0 && SEND_SOURCES.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|entry| {
            entry.2.strong_count() > 0 && entry.0 < at.saturating_add(bytes) && entry.0.saturating_add(entry.1) > at
        }) {
            crate::host::release_at_rest();
            let released = release_send_sources(at, bytes);
            SEND_SOURCE_STATS[2].fetch_add(released, Ordering::Relaxed);
        }
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("VICTORY_INPLACE_RELEASE").is_ok_and(|v| v.trim() == "1")) {
        return 0;
    }
    if !holds_any() {
        return 0;
    }
    let bytes = if len != 0 { len } else { crate::watch::allocation_end(at, at).saturating_sub(at) };
    if bytes == 0 {
        return 0;
    }
    RELEASE[4].fetch_add(1, Ordering::Relaxed);
    forget_regions(at, bytes);
    forget_private_regions(at, bytes);
    crate::port::forget(at, bytes);
    let copies = crate::shadow::in_place_let_go_now(at as u64, bytes as u64);
    if copies.is_empty() {
        return 0;
    }
    let began = std::time::Instant::now();
    let (released, held) = crate::shadow::release_placed(copies);
    RELEASE[0].fetch_add(1, Ordering::Relaxed);
    RELEASE[1].fetch_add(released, Ordering::Relaxed);
    RELEASE[2].fetch_add(held, Ordering::Relaxed);
    RELEASE[3].fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
    if RELEASE[0].load(Ordering::Relaxed) <= 8 {
        tracing::info!(
            released,
            held,
            bytes,
            us = began.elapsed().as_micros() as u64,
            "title memory handed back: placed copies released before the title's call (VICTORY_INPLACE_RELEASE)"
        );
    }
    released
}

/// [`title_memory_release`] calls, reached, released, held, and the time they took (microseconds),
/// for the in-place line.
static RELEASE: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

pub fn title_memory_freeing(at: usize, len: usize) {
    // A send source over the range must not be used again (VICTORY_SEND_DIRECT): marked dead here,
    // which takes no lock a remap could block on; the next take or the free drops it.
    if send_direct_on() {
        invalidate_send_sources(at, len);
    }
    // Our shared region heaps there: the title's addresses show other pages now.
    forget_regions(at, len);
    forget_private_regions(at, len);
    // Renderer port 1's regions there: no longer what the title shows.
    crate::port::forget(at, len);
    if STATS[0].load(Ordering::Relaxed) + STATS[2].load(Ordering::Relaxed) == 0 {
        return;
    }
    let gone = crate::shadow::in_place_let_go(at as u64, len as u64);
    STATS[7].fetch_add(gone, Ordering::Relaxed);
}

/// The line of what is in place, every ten seconds while [`level`] is on.
fn say() {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = crate::host::now_ms();
    let last = LAST.load(Ordering::Relaxed);
    if now < last + 10_000 || LAST.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_err() {
        return;
    }
    let s: Vec<u64> = STATS.iter().map(|s| s.load(Ordering::Relaxed)).collect();
    let heap_mb = HEAP_CHARGE.load(Ordering::Relaxed) >> 20;
    if send_direct_on() {
        tracing::info!(
            sources_made = SEND_SOURCE_STATS[0].load(Ordering::Relaxed),
            sources_dropped = SEND_SOURCE_STATS[1].load(Ordering::Relaxed),
            sources_released_by_title = SEND_SOURCE_STATS[2].load(Ordering::Relaxed),
            refused = SEND_SOURCE_STATS[3].load(Ordering::Relaxed),
            open_bytes = SEND_SOURCE_BYTES.load(Ordering::Relaxed) >> 20,
            "the send bridge's copy-only sources over title memory (VICTORY_SEND_DIRECT)"
        );
    }
    if RELEASE[4].load(Ordering::Relaxed) != 0 {
        tracing::info!(
            calls = RELEASE[0].load(Ordering::Relaxed),
            reached = RELEASE[4].load(Ordering::Relaxed),
            released = RELEASE[1].load(Ordering::Relaxed),
            held = RELEASE[2].load(Ordering::Relaxed),
            waited_us = RELEASE[3].load(Ordering::Relaxed),
            "Direct runtime coordination (VICTORY_INPLACE_RELEASE): releases before the title's memory calls"
        );
    }
    let view = view_refused::counts();
    let views_line = if view.iter().any(|&n| n != 0) {
        format!(
            "; the view route turned down: {} scattered, {} with holes, {} in no view of a section, \
             {} not native-import eligible, {} pages not committed, {} views of mixed generations, {} refused by the host",
            view[view_refused::SCATTERED],
            view[view_refused::HOLES],
            view[view_refused::NO_VIEW],
            view[view_refused::NOT_IMPORTABLE],
            view[view_refused::NOT_COMMITTED],
            view[view_refused::MIXED],
            view[view_refused::HOST]
        )
    } else {
        String::new()
    };
    tracing::info!(
        "title memory in place: {} windows {} MB, {} title buffers {} MB (no copy, no refresh, no copy-back); their region heaps charge {} MB of the PC's shared memory; turned down: {} not private memory committed whole or not one section run, \
         {} refused by the host, {} over VICTORY_INPLACE_MB, {} over the room left in the PC's shared memory; \
         {} let go because their memory changed{}",
        s[0],
        s[1] >> 20,
        s[2],
        s[3] >> 20,
        heap_mb,
        s[4],
        s[5],
        s[6],
        s[8],
        s[7],
        views_line
    );
}

/// What a heap is opened on.
pub(crate) enum From {
    /// A whole `VirtualAlloc` allocation, by its base address.
    Region(usize),
    /// A committed part of one: address and bytes.
    Part(usize, usize),
    /// A section made with `SEC_COMMIT`, by its handle.
    Section(usize),
}

/// Opens a heap on memory the process has.
pub(crate) fn open(device: &ID3D12Device, from: From) -> windows::core::Result<ID3D12Heap> {
    // SAFETY: the calls take an address or a handle and check both
    // themselves; a refusal is an error code.
    unsafe {
        match from {
            From::Region(at) => device.cast::<ID3D12Device3>()?.OpenExistingHeapFromAddress(at as *const c_void),
            From::Part(at, bytes) => device.cast::<ID3D12Device13>()?.OpenExistingHeapFromAddress1(at as *const c_void, bytes),
            From::Section(handle) => device.cast::<ID3D12Device3>()?.OpenExistingHeapFromFileMapping(HANDLE(handle as *mut c_void)),
        }
    }
}

fn buffer_desc(size: u64, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size.max(1),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    }
}

/// A buffer of `size` bytes at `offset` (a multiple of 64 KiB) of an
/// opened heap, which shaders may read and write, in the common state.
pub(crate) fn place(device: &ID3D12Device, heap: &ID3D12Heap, offset: u64, size: u64) -> windows::core::Result<ID3D12Resource> {
    let mut placed: Option<ID3D12Resource> = None;
    // The heap is cross-adapter shared, so the buffer must say so too.
    let flags = D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    // SAFETY: plain creation in a live heap.
    unsafe { device.CreatePlacedResource(heap, offset, &buffer_desc(size, flags), D3D12_RESOURCE_STATE_COMMON, None, &mut placed)? };
    placed.ok_or_else(windows::core::Error::empty)
}

// The title's views of its physical pages, as the runtime maps them: the
// census needs them to say which view memory is one run of a section (one
// placed buffer could show it) and which is scattered pages.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SectionIdentity {
    handle: usize,
    generation: u64,
    native_importable: bool,
}

struct Views {
    /// By address: bytes, the section's handle, the offset in it.
    views: BTreeMap<usize, (usize, usize, u64)>,
    /// The exact section generation each view names. Kept separately so
    /// the existing alias bookkeeping remains keyed by the host handle.
    identities: BTreeMap<usize, SectionIdentity>,
    /// By section and byte offset of a 64 KiB page: the address of that
    /// page in every view that shows it. A write through one view of a
    /// page is a write of the bytes every other view shows
    /// (`crate::watch` guards them all).
    pages: BTreeMap<(usize, u64), Vec<usize>>,
    /// Of those, how many are shown more than once.
    pages_twice: usize,
    /// Sections by handle: bytes, whether native GPU imports are safe, and
    /// a generation that distinguishes a recycled numeric handle.
    sections: Vec<(usize, u64, bool, u64)>,
    next_generation: u64,
    /// Our own view of a whole section, by its handle (0: the host gave
    /// none), made when first asked for ([`beside`]) and kept.
    whole: Vec<(usize, usize)>,
}

/// Read by many threads at once (write faults, landings), changed when the
/// runtime maps or unmaps.
static VIEWS: std::sync::RwLock<Views> = std::sync::RwLock::new(Views {
    views: BTreeMap::new(),
    identities: BTreeMap::new(),
    pages: BTreeMap::new(),
    pages_twice: 0,
    sections: Vec::new(),
    next_generation: 0,
    whole: Vec::new(),
});

/// Whether any physical page is shown at more than one address at all, the cheap question the
/// scoped refresh invalidation asks before walking the view table. Kept up to date where
/// [`Views::pages_twice`] changes.
static ANY_TWICE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether any page is shown twice anywhere (a lock-free read of [`ANY_TWICE`]).
pub(crate) fn any_page_shown_twice() -> bool {
    ANY_TWICE.load(std::sync::atomic::Ordering::Relaxed)
}

fn views() -> std::sync::RwLockReadGuard<'static, Views> {
    VIEWS.read().unwrap_or_else(|e| e.into_inner())
}

fn views_mut() -> std::sync::RwLockWriteGuard<'static, Views> {
    VIEWS.write().unwrap_or_else(|e| e.into_inner())
}

/// The runtime made a section of `bytes` for physical pages;
/// `native_importable` says this exact backing may be opened as a host heap.
/// In particular, disk-backed mappings under Wine are never eligible even
/// when the host import API itself returns success.
pub fn title_memory_section(section: usize, bytes: u64, native_importable: bool) {
    let mut v = views_mut();
    v.sections.retain(|s| s.0 != section);
    // A handle's number given out again: keep old views tied to their old
    // generation so they cannot inherit this section's eligibility.
    v.whole.retain(|w| w.0 != section);
    v.next_generation = v.next_generation.wrapping_add(1).max(1);
    let generation = v.next_generation;
    v.sections.push((section, bytes, native_importable, generation));
}

/// The runtime lets go of a section, and of its handle: no view the title
/// sees is of it any more, and [`beside`]'s view goes.
pub fn title_memory_section_gone(section: usize) {
    crate::alias_rt::section_gone(section);
    // Nothing of ours may outlive the section: the port's regions over it are forgotten here
    // (their views stay mapped only while placed buffers hold them).
    crate::port::section_gone(section);
    let whole = {
        let mut v = views_mut();
        v.sections.retain(|s| s.0 != section);
        let at = v.whole.iter().position(|w| w.0 == section);
        at.map(|i| v.whole.swap_remove(i).1)
    };
    if let Some(base) = whole.filter(|&base| base != 0) {
        // SAFETY: a view of ours. Who writes through it found the section
        // in a view the title saw and holds off its unmapping
        // (`crate::watch::title_memory_reading`), which came before this.
        unsafe { mem::UnmapViewOfFile(mem::MEMORY_MAPPED_VIEW_ADDRESS { Value: base as *mut c_void }) };
    }
}

/// The runtime mapped `[at, at + len)` as a view of `section` from
/// `offset` on. Call after [`crate::title_memory_remapped`] of the range.
pub fn title_memory_view(at: usize, len: usize, section: usize, offset: u64) {
    {
        let mut v = views_mut();
        v.views.insert(at, (len, section, offset));
        let identity = v
            .sections
            .iter()
            .find(|s| s.0 == section)
            .map(|s| SectionIdentity {
                handle: section,
                generation: s.3,
                native_importable: s.2,
            })
            .unwrap_or(SectionIdentity {
                handle: section,
                generation: 0,
                native_importable: false,
            });
        v.identities.insert(at, identity);
        for k in 0..len.div_ceil(K64) {
            let shown = v.pages.entry((section, offset + (k * K64) as u64)).or_default();
            shown.push(at + k * K64);
            let twice = shown.len() == 2;
            v.pages_twice += usize::from(twice);
        ANY_TWICE.store(v.pages_twice != 0, std::sync::atomic::Ordering::Relaxed);
        }
    }
    // This view is writable from now on: a guard over the same bytes at
    // another view must look at them again, and the pages are noted written
    // there (`crate::watch`).
    crate::watch::views_mapped(section, offset, len);
}

/// What `[at, at + len)` showed is gone ([`crate::title_memory_remapped`]):
/// the views that touch it are forgotten (the runtime tells again those it
/// maps anew).
pub(crate) fn views_gone(at: usize, len: usize) {
    // The hooked view heap's way to our view there goes too.
    crate::heap_hooks::views_gone(at, len);
    let mut v = views_mut();
    if v.views.is_empty() {
        return;
    }
    let end = at.saturating_add(len);
    let first = v.views.range(..=at).next_back().filter(|(base, view)| *base + view.0 > at).map(|(base, _)| *base);
    let gone: Vec<usize> = first.into_iter().chain(v.views.range(at.saturating_add(1)..end).map(|(base, _)| *base)).collect();
    for base in gone {
        let Some((bytes, section, offset)) = v.views.remove(&base) else {
            continue;
        };
        v.identities.remove(&base);
        for k in 0..bytes.div_ceil(K64) {
            let key = (section, offset + (k * K64) as u64);
            if let Some(pages) = v.pages.get_mut(&key) {
                let page = base + k * K64;
                let before = pages.len();
                pages.retain(|&shown| shown != page);
                let after = pages.len();
                if after == 0 {
                    v.pages.remove(&key);
                }
                v.pages_twice = v.pages_twice.saturating_sub(usize::from(before >= 2 && after < 2));
        ANY_TWICE.store(v.pages_twice != 0, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }
}

/// The 64 KiB pages of `[start, end)` that the title shows at other
/// addresses too, in address order, each with those; not the ones it shows
/// in very many views (`crate::watch::MANY_VIEWS`).
pub(crate) fn shown_elsewhere(start: usize, end: usize) -> Vec<(usize, Vec<usize>)> {
    shown_elsewhere_in([(start, end)])
}

/// Resolves all of a landing job's spans under one view-table read lock.
pub(crate) fn shown_elsewhere_in(spans: impl IntoIterator<Item = (usize, usize)>) -> Vec<(usize, Vec<usize>)> {
    let v = views();
    let mut out = Vec::new();
    if v.pages_twice == 0 {
        return out;
    }
    for (start, end) in spans {
        if start >= end {
            continue;
        }
        let first = v.views.range(..=start).next_back().filter(|(base, view)| *base + view.0 > start).map(|(base, _)| *base);
        for (&base, &(bytes, section, offset)) in v.views.range(first.unwrap_or(start)..end) {
            let from = start.max(base) & !(K64 - 1);
            for page in (from..end.min(base + bytes)).step_by(K64) {
                let Some(shown) = v.pages.get(&(section, offset + (page - base) as u64)) else {
                    continue;
                };
                if (2..=crate::watch::MANY_VIEWS).contains(&shown.len()) {
                    out.push((page, shown.iter().copied().filter(|&at| at != page).collect()));
                }
            }
        }
    }
    out
}

/// Whether any page of the spans is shown in more than [`crate::watch::MANY_VIEWS`] views, which
/// [`shown_elsewhere_in`] leaves out: a scoped invalidation must then fall back to the full clear.
pub(crate) fn shown_in_too_many_views_in(spans: impl IntoIterator<Item = (usize, usize)>) -> bool {
    let v = views();
    if v.pages_twice == 0 {
        return false;
    }
    for (start, end) in spans {
        if start >= end {
            continue;
        }
        let first = v.views.range(..=start).next_back().filter(|(base, view)| *base + view.0 > start).map(|(base, _)| *base);
        for (&base, &(bytes, section, offset)) in v.views.range(first.unwrap_or(start)..end) {
            let from = start.max(base) & !(K64 - 1);
            for page in (from..end.min(base + bytes)).step_by(K64) {
                let Some(shown) = v.pages.get(&(section, offset + (page - base) as u64)) else {
                    continue;
                };
                if shown.len() > crate::watch::MANY_VIEWS {
                    return true;
                }
            }
        }
    }
    false
}

/// If `[start, start + len)` (rounded up to 64 KiB pages) is completely mapped
/// from one physical `Section` and at least one of its pages is currently
/// aliased at another virtual address (`shown.len() >= 2`), returns
/// `(section_handle, section_bytes, page_indices)`.
pub(crate) fn aliased_section_pages(start: usize, len: usize) -> Option<(usize, u64, Vec<u32>)> {
    if len == 0 {
        return None;
    }
    let v = views();
    if v.pages_twice == 0 {
        return None;
    }
    let page_start = start & !(K64 - 1);
    let page_end = start.checked_add(len)?.next_multiple_of(K64);
    let count = (page_end - page_start) / K64;
    let mut pages = Vec::with_capacity(count);
    let mut section_id: Option<usize> = None;
    let mut any_aliased = false;
    for at in (page_start..page_end).step_by(K64) {
        let (&base, &(_bytes, section, offset)) = v
            .views
            .range(..=at)
            .next_back()
            .filter(|(base, view)| at < *base + view.0)?;
        match section_id {
            None => section_id = Some(section),
            Some(prev) if prev != section => return None,
            Some(_) => {}
        }
        let page_off = offset + (at - base) as u64;
        if !any_aliased && v.pages.get(&(section, page_off)).is_some_and(|shown| shown.len() >= 2) {
            any_aliased = true;
        }
        pages.push((page_off / K64 as u64) as u32);
    }
    if !any_aliased {
        return None;
    }
    let section = section_id?;
    let section_bytes = v.sections.iter().find(|s| s.0 == section).map(|s| s.1)?;
    Some((section, section_bytes, pages))
}

/// The address of the 64 KiB page shown at `page` in every title view that
/// shows it, `page`'s own address included; empty if `page` is not a view.
pub(crate) fn pages_of(page: usize) -> Vec<usize> {
    let v = views();
    let Some((&base, &(bytes, section, offset))) = v.views.range(..=page).next_back() else {
        return Vec::new();
    };
    let within = page.wrapping_sub(base);
    if within >= bytes || !within.is_multiple_of(K64) {
        return Vec::new();
    }
    v.pages.get(&(section, offset + within as u64)).cloned().unwrap_or_default()
}

/// The title views that show any of the physical bytes `[offset, offset +
/// len)` of `section`, as `(address, bytes)` ranges in address order; not
/// those of a page shown in very many views (`MANY_VIEWS`).
pub(crate) fn views_of_section(section: usize, offset: u64, len: usize) -> Vec<(usize, usize)> {
    if len == 0 {
        return Vec::new();
    }
    let v = views();
    let end = offset.saturating_add(len as u64);
    let mut pages: Vec<usize> = Vec::new();
    let mut at = offset - offset % K64 as u64;
    while at < end {
        if let Some(shown) = v.pages.get(&(section, at))
            && shown.len() <= crate::watch::MANY_VIEWS
        {
            pages.extend(shown.iter().copied());
        }
        match at.checked_add(K64 as u64) {
            Some(next) => at = next,
            None => break,
        }
    }
    pages.sort_unstable();
    pages.dedup();
    let mut runs: Vec<(usize, usize)> = Vec::with_capacity(pages.len());
    for page in pages {
        match runs.last_mut() {
            Some((first, bytes)) if *first + *bytes == page => *bytes += K64,
            _ => runs.push((page, K64)),
        }
    }
    runs
}

/// How many bytes of `[at, at + len)` views of physical pages show; `None`
/// if no view touches it (nothing is mapped there, or memory of another
/// kind). The runtime's own record of what it mapped: no question to the
/// host.
pub(crate) fn shown_bytes(at: usize, len: usize) -> Option<u64> {
    let end = at.saturating_add(len);
    let v = views();
    let first = v.views.range(..=at).next_back();
    let rest = v.views.range(at.saturating_add(1)..end.max(at.saturating_add(1)));
    let (mut there, mut any) = (0u64, false);
    for (&base, view) in first.into_iter().chain(rest) {
        let (from, to) = (base.max(at), base.saturating_add(view.0).min(end));
        if from < to {
            there += (to - from) as u64;
            any = true;
        }
    }
    any.then_some(there)
}

/// What of `[at, at + len)` views of physical pages show, in order, pieces
/// that touch as one: (address, bytes). Empty: nothing, or memory of another
/// kind.
pub(crate) fn shown_runs(at: usize, len: usize) -> Vec<(usize, usize)> {
    let end = at.saturating_add(len);
    let v = views();
    let first = v.views.range(..=at).next_back();
    let rest = v.views.range(at.saturating_add(1)..end.max(at.saturating_add(1)));
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (&base, view) in first.into_iter().chain(rest) {
        let (from, to) = (base.max(at), base.saturating_add(view.0).min(end));
        if from >= to {
            continue;
        }
        match runs.last_mut() {
            Some((run, bytes)) if *run + *bytes == from => *bytes += to - from,
            _ => runs.push((from, to - from)),
        }
    }
    runs
}

/// How the views cover `[at, at + len)`.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Cover {
    /// No view holds its first byte.
    None,
    /// Views hold a part of it only.
    Holes,
    /// Views hold all of it, from more than one place.
    Scattered,
    /// All of it is one run of one section: the section and the offset of
    /// `at` in it.
    Run(usize, u64),
}

fn cover_in(views: &BTreeMap<usize, (usize, usize, u64)>, at: usize, len: usize) -> Cover {
    let end = at + len.max(1);
    let Some((&base, &(bytes, section, offset))) = views.range(..=at).next_back().filter(|(base, view)| *base + view.0 > at) else {
        return Cover::None;
    };
    let first = (section, offset + (at - base) as u64);
    let (mut reached, mut one) = (base + bytes, true);
    while reached < end {
        let Some(&(bytes, s, o)) = views.get(&reached) else {
            return Cover::Holes;
        };
        one &= s == first.0 && o == first.1 + (reached - at) as u64;
        reached += bytes;
    }
    if one { Cover::Run(first.0, first.1) } else { Cover::Scattered }
}

/// [`Cover`] of `[at, at + len)` by the title's views as they are now.
pub(crate) fn cover(at: usize, len: usize) -> Cover {
    cover_in(&views().views, at, len)
}

/// The whole stretch of views around `[at, at + len)` that follow one
/// another in memory and in one section alike, if the range is one run of a
/// section ([`Cover::Run`]): its first address, its bytes, the section and
/// the offset of its first byte in it.
fn stretch_in(views: &BTreeMap<usize, (usize, usize, u64)>, at: usize, len: usize) -> Option<(usize, usize, usize, u64)> {
    let Cover::Run(section, offset) = cover_in(views, at, len) else {
        return None;
    };
    // Every view of the stretch has the same address less section offset.
    let delta = at as i128 - offset as i128;
    let follows = |a: usize, s: usize, o: u64| s == section && a as i128 - o as i128 == delta;
    let (&first, &(n, _, _)) = views.range(..=at).next_back()?;
    let mut start = first;
    for (&a, &(n, s, o)) in views.range(..first).rev() {
        if a + n != start || !follows(a, s, o) {
            break;
        }
        start = a;
    }
    let mut stop = first + n;
    for (&a, &(n, s, o)) in views.range(first + 1..) {
        if a != stop || !follows(a, s, o) {
            break;
        }
        stop = a + n;
    }
    Some((start, stop - start, section, (start as i128 - delta) as u64))
}

/// A duplicated handle to one exact, native-import-eligible section
/// generation. Keeping the duplicate through the mapping call prevents
/// handle reuse between checking eligibility and importing the backing.
pub(crate) struct NativeStretch {
    pub(crate) first: usize,
    pub(crate) bytes: usize,
    /// A duplicate of the section's handle, tied to this generation: what a heap is opened on.
    pub(crate) section: windows_sys::Win32::Foundation::HANDLE,
    pub(crate) offset: u64,
    /// The section's handle as the view registry knows it: what its size is looked up by.
    pub(crate) registered: usize,
}

impl Drop for NativeStretch {
    fn drop(&mut self) {
        // SAFETY: the duplicate made by [`native_stretch`].
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.section) };
    }
}

fn importable_stretch_in(v: &Views, at: usize, len: usize) -> Option<(usize, usize, usize, u64)> {
    let found @ (first, bytes, section, _) = stretch_in(&v.views, at, len)?;
    let identity = *v.identities.get(&first)?;
    let current = v
        .sections
        .iter()
        .find(|s| s.0 == section && s.3 == identity.generation)?;
    if identity.handle != section || !identity.native_importable || !current.2 {
        return None;
    }
    let stop = first.checked_add(bytes)?;
    if v
        .views
        .range(first..stop)
        .any(|(&base, _)| v.identities.get(&base) != Some(&identity))
    {
        return None;
    }
    Some(found)
}

/// A whole stretch of views, only when every contributing view belongs to
/// the same currently registered, native-import-eligible section. The
/// returned section handle is a duplicate tied to that object, not merely
/// its recyclable numeric handle.
pub(crate) fn native_stretch(at: usize, len: usize) -> Option<NativeStretch> {
    let v = views();
    let (first, bytes, section, offset) = importable_stretch_in(&v, at, len)?;
    // SAFETY: a process pseudo-handle needs no closing.
    let process = unsafe { windows_sys::Win32::System::Threading::GetCurrentProcess() };
    let mut duplicate: windows_sys::Win32::Foundation::HANDLE = std::ptr::null_mut();
    // SAFETY: the registered handle remains open while its title view
    // exists; source and target are this process.
    let copied = unsafe {
        windows_sys::Win32::Foundation::DuplicateHandle(
            process,
            section as _,
            process,
            &mut duplicate,
            0,
            0,
            windows_sys::Win32::Foundation::DUPLICATE_SAME_ACCESS,
        )
    };
    if copied == 0 {
        return None;
    }
    Some(NativeStretch {
        first,
        bytes,
        section: duplicate,
        offset,
        registered: section,
    })
}

/// Another address of the title memory `[at, at + len)`, if it is a view of
/// the title's pages, all of it one run of a section: in a view of ours of
/// the whole section, which is never guarded (`crate::watch`) nor changed.
///
/// The section's pages are reserved and the runtime commits each before it
/// shows it, which holds for every view of the section. The caller holds
/// `crate::watch::title_memory_reading`: until it lets go the title sees
/// the same pages at `at`.
pub(crate) fn beside(at: usize, len: usize) -> Option<usize> {
    let known = {
        let v = views();
        let Cover::Run(section, offset) = cover_in(&v.views, at, len) else {
            return None;
        };
        v.whole.iter().find(|w| w.0 == section).map(|w| (w.1, offset))
    };
    if let Some((base, offset)) = known {
        return (base != 0).then(|| base + offset as usize);
    }
    let mut v = views_mut();
    let Cover::Run(section, offset) = cover_in(&v.views, at, len) else {
        return None;
    };
    let base = match v.whole.iter().find(|w| w.0 == section) {
        Some(w) => w.1,
        None => {
            let &(_, bytes, _, _) = v.sections.iter().find(|s| s.0 == section)?;
            // SAFETY: the whole of a section the runtime made; a view the
            // title sees is of it, so its handle is open.
            let base = unsafe { mem::MapViewOfFile(section as _, mem::FILE_MAP_WRITE, 0, 0, bytes as usize) }.Value as usize;
            if base == 0 {
                tracing::warn!(error = %std::io::Error::last_os_error(), "no view of the title's pages beside its own");
            }
            v.whole.push((section, base));
            base
        }
    };
    (base != 0).then(|| base + offset as usize)
}

/// Our own address of the 64 KiB page the title sees at `page` ([`beside`]),
/// and every address the title sees it at (0: no more); `None` if the page is
/// in no view of a section, or in very many. While the caller holds
/// `crate::watch::title_memory_reading`.
pub(crate) fn beside_page(page: usize) -> Option<(usize, [usize; 8])> {
    for asked in [false, true] {
        {
            let v = views();
            let (&base, &(bytes, section, offset)) = v.views.range(..=page).next_back()?;
            let within = page.wrapping_sub(base);
            if within >= bytes || !within.is_multiple_of(K64) {
                return None;
            }
            let offset = offset + within as u64;
            if let Some(whole) = v.whole.iter().find(|w| w.0 == section) {
                let mut shown = [0; 8];
                let all = v.pages.get(&(section, offset))?;
                shown.get_mut(..all.len())?.copy_from_slice(all);
                return (whole.1 != 0).then(|| (whole.1 + offset as usize, shown));
            }
        }
        if asked || beside(page, K64).is_none() {
            return None;
        }
    }
    None
}

/// Whether every page of `[at, at + len)` is committed. `at` may be an address of the title's or
/// of a view of ours: a view's pages are committed as a section's pages are.
pub(crate) fn committed(at: usize, len: usize) -> bool {
    let mut here = at;
    while here < at.saturating_add(len) {
        // SAFETY: plain data filled in by the query.
        let mut info: mem::MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a valid out pointer of the right size.
        if unsafe { mem::VirtualQuery(here as *const c_void, &mut info, size_of_val(&info)) } == 0 || info.State != mem::MEM_COMMIT {
            return false;
        }
        here = (info.BaseAddress as usize).saturating_add(info.RegionSize);
    }
    true
}

/// Whether `[at, at + len)` is private memory, all committed and
/// read-write: what [`From::Part`] takes. One question to Windows (it
/// walks the page tables to the end of the pages that share the first
/// one's state: a millisecond in the title's big blocks, so ask when a
/// copy is made, not when it is used).
pub(crate) fn private_whole(at: usize, len: usize) -> bool {
    // SAFETY: plain data filled in by the query.
    let mut info: mem::MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a valid out pointer of the right size.
    let n = unsafe { mem::VirtualQuery(at as *const c_void, &mut info, size_of_val(&info)) };
    n != 0
        && info.State == mem::MEM_COMMIT
        && info.Type == mem::MEM_PRIVATE
        && info.Protect == mem::PAGE_READWRITE
        && (info.BaseAddress as usize).saturating_add(info.RegionSize) >= at.saturating_add(len)
}

fn hr<T>(result: &windows::core::Result<T>) -> String {
    match result {
        Ok(_) => "ok".to_owned(),
        Err(e) => format!("REFUSED {:#010x} ({})", e.code().0, e.message().trim()),
    }
}

/// A queue, a list and a fence of the probe's own on `device`: nothing of
/// the host's submissions is touched.
pub(crate) struct Rig {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    done: u64,
    event: HANDLE,
}

impl Drop for Rig {
    fn drop(&mut self) {
        // SAFETY: our event.
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.event);
        }
    }
}

impl Rig {
    pub(crate) fn new(device: &ID3D12Device) -> windows::core::Result<Rig> {
        Rig::of_kind(device, D3D12_COMMAND_LIST_TYPE_DIRECT)
    }

    /// A rig on the COPY queue (`D3D12_COMMAND_LIST_TYPE_COPY`) of `device`: only copy commands run on
    /// it, as the VICTORY_SEND_DIRECT question needs the copy engine's read of a placed heap.
    fn new_copy(device: &ID3D12Device) -> windows::core::Result<Rig> {
        Rig::of_kind(device, D3D12_COMMAND_LIST_TYPE_COPY)
    }

    fn of_kind(device: &ID3D12Device, kind: D3D12_COMMAND_LIST_TYPE) -> windows::core::Result<Rig> {
        // SAFETY: plain creation of objects of our own.
        unsafe {
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: kind, ..Default::default() })?;
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(kind)?;
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, kind, &allocator, None)?;
            list.Close()?;
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            let event = CreateEventW(None, false, false, None)?;
            Ok(Rig { device: device.clone(), queue, allocator, list, fence, done: 0, event })
        }
    }

    /// Records with `record`, runs it and waits (ten seconds at most).
    fn run(&mut self, record: impl FnOnce(&ID3D12GraphicsCommandList)) -> windows::core::Result<()> {
        // SAFETY: our own list and queue, one run at a time.
        unsafe {
            self.allocator.Reset()?;
            self.list.Reset(&self.allocator, None)?;
            record(&self.list);
            self.list.Close()?;
            crate::host::before_send(&self.queue);
            self.queue.ExecuteCommandLists(&[Some(self.list.cast()?)]);
            self.done += 1;
            self.queue.Signal(&self.fence, self.done)?;
            self.fence.SetEventOnCompletion(self.done, self.event)?;
            if WaitForSingleObject(self.event, 10_000).0 != 0 {
                return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL));
            }
            self.device.GetDeviceRemovedReason()
        }
    }

    fn committed(&self, kind: D3D12_HEAP_TYPE, size: u64, state: D3D12_RESOURCE_STATES) -> windows::core::Result<ID3D12Resource> {
        let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
        let mut buffer: Option<ID3D12Resource> = None;
        // SAFETY: plain creation.
        unsafe {
            self.device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &buffer_desc(size, D3D12_RESOURCE_FLAG_NONE), state, None, &mut buffer)?
        };
        buffer.ok_or_else(windows::core::Error::empty)
    }

    /// What the GPU reads of `size` bytes of `resource` from `offset`.
    pub(crate) fn fetch(&mut self, resource: &ID3D12Resource, offset: u64, size: usize) -> windows::core::Result<Vec<u8>> {
        let back = self.committed(D3D12_HEAP_TYPE_READBACK, size as u64, D3D12_RESOURCE_STATE_COPY_DEST)?;
        // SAFETY: two live buffers, the range inside both.
        self.run(|list| unsafe { list.CopyBufferRegion(&back, 0, resource, offset, size as u64) })?;
        let mut data = std::ptr::null_mut();
        // SAFETY: the mapping holds `size` bytes until unmapped.
        unsafe {
            back.Map(0, None, Some(&mut data))?;
            let bytes = std::slice::from_raw_parts(data.cast::<u8>(), size).to_vec();
            back.Unmap(0, None);
            Ok(bytes)
        }
    }

    /// The GPU writes `bytes` at `offset` of `resource` (a copy).
    pub(crate) fn store(&mut self, resource: &ID3D12Resource, offset: u64, bytes: &[u8]) -> windows::core::Result<()> {
        let up = self.committed(D3D12_HEAP_TYPE_UPLOAD, bytes.len() as u64, D3D12_RESOURCE_STATE_GENERIC_READ)?;
        let mut data = std::ptr::null_mut();
        // SAFETY: the mapping holds the buffer's bytes until unmapped.
        unsafe {
            up.Map(0, None, Some(&mut data))?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), data.cast::<u8>(), bytes.len());
            up.Unmap(0, None);
        }
        // SAFETY: two live buffers, the range inside both.
        self.run(|list| unsafe { list.CopyBufferRegion(resource, offset, &up, 0, bytes.len() as u64) })
    }

    /// A compute shader stores, through a root unordered-access view at
    /// `gpu`, the sum of the buffer's first two words in its third.
    fn shade(&mut self, gpu: u64) -> windows::core::Result<()> {
        const SOURCE: &str = "#define RS \"UAV(u0)\"\nRWByteAddressBuffer b : register(u0);\n[RootSignature(RS)]\n[numthreads(1, 1, 1)]\nvoid main() { b.Store(8, b.Load(0) + b.Load(4)); }\n";
        let mut code: Option<ID3DBlob> = None;
        // SAFETY: the source and names live through the call; then the
        // blob's own bytes, which hold the root signature too.
        let (root, pso): (ID3D12RootSignature, ID3D12PipelineState) = unsafe {
            D3DCompile(SOURCE.as_ptr().cast(), SOURCE.len(), s!("inplace"), None, None, s!("main"), s!("cs_5_1"), 0, 0, &mut code, None)?;
            let code = code.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize());
            let root: ID3D12RootSignature = self.device.CreateRootSignature(0, bytes)?;
            let pso = self.device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: bytes.as_ptr().cast(), BytecodeLength: bytes.len() },
                ..Default::default()
            })?;
            (root, pso)
        };
        // SAFETY: an open list of ours; the view names a live buffer.
        self.run(|list| unsafe {
            list.SetComputeRootSignature(&root);
            list.SetPipelineState(&pso);
            list.SetComputeRootUnorderedAccessView(0, gpu);
            list.Dispatch(1, 1, 1);
        })
    }

    /// Milliseconds the card takes to copy `bytes` of `from` into its own
    /// memory, the best of three.
    fn copy_ms(&mut self, from: &ID3D12Resource, bytes: u64) -> windows::core::Result<f64> {
        self.copy_ms_from(from, 0, bytes)
    }

    /// [`Rig::copy_ms`] from `offset` of `from`: what a placed buffer's `bias` needs.
    fn copy_ms_from(&mut self, from: &ID3D12Resource, offset: u64, bytes: u64) -> windows::core::Result<f64> {
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let mut to: Option<ID3D12Resource> = None;
        // SAFETY: plain creation.
        unsafe {
            self.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &buffer_desc(bytes, D3D12_RESOURCE_FLAG_NONE), D3D12_RESOURCE_STATE_COMMON, None, &mut to)?
        };
        let to = to.ok_or_else(windows::core::Error::empty)?;
        let mut best = f64::MAX;
        for _ in 0..3 {
            let started = std::time::Instant::now();
            // SAFETY: two live buffers of `bytes` bytes or more.
            self.run(|list| unsafe { list.CopyBufferRegion(&to, 0, from, offset, bytes) })?;
            best = best.min(started.elapsed().as_secs_f64() * 1000.0);
        }
        Ok(best)
    }
}

fn fill(at: *mut u8, len: usize, seed: u8) {
    for i in 0..len {
        // SAFETY: the caller's own committed memory of `len` bytes.
        unsafe { at.add(i).write((i as u8).wrapping_mul(31).wrapping_add(seed)) };
    }
}

fn same(at: *const u8, bytes: &[u8]) -> bool {
    // SAFETY: the caller's own committed memory of that length.
    unsafe { std::slice::from_raw_parts(at, bytes.len()) == bytes }
}

/// The process's working set in MB.
fn working_set_mb() -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    let mut counters = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    // SAFETY: our own process and a sized structure.
    unsafe { K32GetProcessMemoryInfo(windows_sys::Win32::System::Threading::GetCurrentProcess(), &mut counters, counters.cb) };
    counters.WorkingSetSize as u64 >> 20
}

/// What the probe found. The lines are the whole account; the flags are
/// what the stages build on.
#[derive(Default)]
pub(crate) struct Probe {
    pub(crate) lines: Vec<String>,
    /// A part of private, write-watched memory opens, a buffer in it shows
    /// the memory's bytes to the GPU, also those the CPU wrote afterwards.
    pub(crate) part_reads: bool,
    /// What the GPU writes there (a copy, and a shader through unordered
    /// access) the CPU reads at the memory's address.
    pub(crate) part_writes: bool,
    /// The same two for a committed section, through a view of it.
    pub(crate) section_reads: bool,
    pub(crate) section_writes: bool,
    /// The section's heap outlives the view: the GPU's write with no view
    /// mapped shows in a view mapped afterwards.
    pub(crate) section_outlives_views: bool,
    /// A section made with `SEC_RESERVE` (as `xmem` makes the page pool)
    /// was refused.
    pub(crate) reserved_section_refused: bool,
}

/// Tries the openings on memory of the probe's own, made the way `xmem`
/// makes title memory, with a queue of its own on `device`; `memory`
/// gives the card's memory account (`Host::video_memory`) where there is
/// one. Nothing of the title's is touched. `mb` is the size of the cost
/// measurement (0 leaves it out).
pub(crate) fn probe(device: &ID3D12Device, memory: &dyn Fn() -> Option<[u64; 4]>, mb: usize) -> Probe {
    let mut p = Probe::default();
    let mut rig = match Rig::new(device) {
        Ok(rig) => rig,
        Err(e) => {
            p.lines.push(format!("no queue of its own: {e}"));
            return p;
        }
    };
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
    // SAFETY: a plain query that fills our structure.
    let _ = unsafe { device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS, (&raw mut options).cast(), size_of_val(&options) as u32) };
    p.lines.push(format!(
        "the device: ID3D12Device3 {}, ID3D12Device13 {} (parts of an allocation); cross-adapter row-major textures {}; heap tier {}",
        device.cast::<ID3D12Device3>().is_ok(),
        device.cast::<ID3D12Device13>().is_ok(),
        options.CrossAdapterRowMajorTextureSupported.as_bool(),
        options.ResourceHeapTier.0
    ));
    // SAFETY: memory of the probe's own, made and released here; every
    // address used lies inside it.
    unsafe {
        private(&mut p, &mut rig);
        section(&mut p, &mut rig);
        if mb > 0 {
            cost(&mut p, &mut rig, memory, mb);
        }
    }
    p.lines.push(format!(
        "VERDICT: private memory in place: reads {}, writes {}; the page pool's section in place: reads {}, writes {}, whatever the views do {}; \
         a reserved section is refused {} (the pool must be made committed to be opened)",
        p.part_reads, p.part_writes, p.section_reads, p.section_writes, p.section_outlives_views, p.reserved_section_refused
    ));
    p
}

fn describe(heap: &ID3D12Heap) -> String {
    // SAFETY: a plain query.
    let d = unsafe { heap.GetDesc() };
    format!(
        "heap of {} KiB: type {} (4 = custom), CPU pages {} (3 = write-back), pool {} (1 = the PC's memory), alignment {}, flags {:#x} (0x1 shared, 0x20 cross-adapter, 0x200 write watch, 0x400 shader atomics)",
        d.SizeInBytes >> 10,
        d.Properties.Type.0,
        d.Properties.CPUPageProperty.0,
        d.Properties.MemoryPoolPreference.0,
        d.Alignment,
        d.Flags.0
    )
}

/// Private memory, reserved as `xmem` reserves the title's heaps
/// (committed, read-write, write-watched): a part of it opened.
unsafe fn private(p: &mut Probe, rig: &mut Rig) {
    const SIZE: usize = 64 * K64;
    // SAFETY (the whole function): the allocation below, `SIZE` bytes.
    unsafe {
        let base = mem::VirtualAlloc(std::ptr::null(), SIZE, mem::MEM_RESERVE | mem::MEM_COMMIT | MEM_WRITE_WATCH, mem::PAGE_READWRITE).cast::<u8>();
        if base.is_null() {
            p.lines.push("private memory: none to try with".to_owned());
            return;
        }
        // The part: 16 pages from the 16th on.
        let (at, bytes) = (base.add(16 * K64), 16 * K64);
        let whole = open(&rig.device, From::Region(base as usize));
        p.lines.push(format!("private memory, the whole allocation (OpenExistingHeapFromAddress): {}", hr(&whole)));
        drop(whole);
        let opened = open(&rig.device, From::Part(at as usize, bytes));
        p.lines.push(format!("private memory, a part of it (OpenExistingHeapFromAddress1): {}", hr(&opened)));
        if let Ok(heap) = &opened {
            p.lines.push(format!("  {}", describe(heap)));
            let placed = place(&rig.device, heap, K64 as u64, 4 * K64 as u64);
            p.lines.push(format!("  a buffer placed in it (cross-adapter, unordered access): {}", hr(&placed)));
            if let Ok(buffer) = &placed {
                let memory = at.add(K64);
                fill(memory, 4 * K64, 1);
                let first = rig.fetch(buffer, 0, 4 * K64).is_ok_and(|got| same(memory, &got));
                fill(memory, 4 * K64, 77);
                let second = rig.fetch(buffer, 0, 4 * K64).is_ok_and(|got| same(memory, &got));
                p.part_reads = first && second;
                p.lines.push(format!("  the GPU reads the memory's bytes: {first}; and those the CPU wrote afterwards, with no call in between: {second}"));
                mem::ResetWriteWatch(base.cast(), SIZE);
                let new: Vec<u8> = (0..K64).map(|i| (i as u8) ^ 0x5a).collect();
                let copied = rig.store(buffer, 4096, &new).is_ok() && same(memory.add(4096), &new);
                let (mut found, mut count, mut granularity) = ([0usize; 64], 64usize, 0u32);
                let watched = mem::GetWriteWatch(0, base.cast(), SIZE, found.as_mut_ptr().cast(), &mut count, &mut granularity) == 0;
                memory.cast::<[u32; 3]>().write([40, 2, 0]);
                let shaded = rig.shade(buffer.GetGPUVirtualAddress());
                let shader = shaded.is_ok() && memory.cast::<[u32; 3]>().read()[2] == 42;
                p.part_writes = copied && shader;
                p.lines.push(format!(
                    "  the CPU reads at the memory's address what the GPU wrote: by a copy {copied}; by a shader through unordered access {shader} ({}); \
                     write watching saw {} of the copy's 16 pages{}",
                    hr(&shaded),
                    if watched { count } else { 0 },
                    if watched { "" } else { " (the asking failed)" }
                ));
            }
            // What the title can still do with the pages while the heap stands.
            let mut old = 0;
            let protect_in = mem::VirtualProtect(at.add(8 * K64).cast(), K64, mem::PAGE_READONLY, &mut old) != 0;
            if protect_in {
                mem::VirtualProtect(at.add(8 * K64).cast(), K64, mem::PAGE_READWRITE, &mut old);
            }
            let decommit_in = mem::VirtualFree(at.add(9 * K64).cast(), K64, mem::MEM_DECOMMIT) != 0;
            let decommit_out = mem::VirtualFree(base.add(40 * K64).cast(), K64, mem::MEM_DECOMMIT) != 0;
            p.lines.push(format!(
                "  with the heap standing, the title's own calls: read-only inside the part {protect_in}, decommit inside {decommit_in}, decommit outside {decommit_out} \
                 (false inside means the heap must go before the title frees or guards those pages)"
            ));
            drop(placed);
        }
        drop(opened);
        let freed = mem::VirtualFree(base.cast(), 0, mem::MEM_RELEASE) != 0;
        p.lines.push(format!("  released after the heap went: {freed}"));
    }
}

/// A section and a view of it in a placeholder, as `xmem` maps physical
/// pages: reserved (as it is made today) and committed.
unsafe fn section(p: &mut Probe, rig: &mut Rig) {
    const SIZE: usize = 32 * K64;
    // SAFETY (the whole function): the sections, placeholder and views
    // made below.
    unsafe {
        let process = windows_sys::Win32::System::Threading::GetCurrentProcess();
        let invalid = windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        let reserved = mem::CreateFileMappingW(invalid, std::ptr::null(), mem::PAGE_READWRITE | mem::SEC_RESERVE, 0, SIZE as u32, std::ptr::null());
        if !reserved.is_null() {
            let opened = open(&rig.device, From::Section(reserved as usize));
            p.reserved_section_refused = opened.is_err();
            p.lines.push(format!("a section made reserved, as the page pool is today (OpenExistingHeapFromFileMapping): {}", hr(&opened)));
            drop(opened);
            windows_sys::Win32::Foundation::CloseHandle(reserved);
        }
        let handle = mem::CreateFileMappingW(invalid, std::ptr::null(), mem::PAGE_READWRITE | mem::SEC_COMMIT, 0, SIZE as u32, std::ptr::null());
        let hole = mem::VirtualAlloc2(process, std::ptr::null(), SIZE, mem::MEM_RESERVE | mem::MEM_RESERVE_PLACEHOLDER, mem::PAGE_NOACCESS, std::ptr::null_mut(), 0).cast::<u8>();
        if handle.is_null() || hole.is_null() {
            p.lines.push("a committed section: none to try with".to_owned());
            return;
        }
        // Pages 4..12 of the section at the placeholder's start.
        mem::VirtualFree(hole.cast(), 8 * K64, mem::MEM_RELEASE | mem::MEM_PRESERVE_PLACEHOLDER);
        let view = mem::MapViewOfFile3(handle, process, hole.cast(), (4 * K64) as u64, 8 * K64, mem::MEM_REPLACE_PLACEHOLDER, mem::PAGE_READWRITE, std::ptr::null_mut(), 0);
        let opened = open(&rig.device, From::Section(handle as usize));
        p.lines.push(format!("a section made committed (OpenExistingHeapFromFileMapping): {}", hr(&opened)));
        let mut unmapped = false;
        if let (Ok(heap), false) = (&opened, view.Value.is_null()) {
            p.lines.push(format!("  {}", describe(heap)));
            // The section's page 5 is the view's second page.
            let placed = place(&rig.device, heap, 5 * K64 as u64, 2 * K64 as u64);
            p.lines.push(format!("  a buffer placed at the section's offset of a view's pages: {}", hr(&placed)));
            if let Ok(buffer) = &placed {
                let memory = hole.add(K64);
                fill(memory, 2 * K64, 3);
                p.section_reads = rig.fetch(buffer, 0, 2 * K64).is_ok_and(|got| same(memory, &got));
                let new: Vec<u8> = (0..K64).map(|i| (i as u8) ^ 0x33).collect();
                p.section_writes = rig.store(buffer, 0, &new).is_ok() && same(memory, &new);
                // The guard of `watch.rs`: the view read-only.
                let mut old = 0;
                let guarded = mem::VirtualProtect(memory.cast(), K64, mem::PAGE_READONLY, &mut old) != 0;
                let new: Vec<u8> = (0..K64).map(|i| (i as u8) ^ 0x44).collect();
                let through = rig.store(buffer, 0, &new).is_ok() && same(memory, &new);
                // The view goes; the GPU writes; another view shows it.
                unmapped = mem::UnmapViewOfFile2(process, view, mem::MEM_PRESERVE_PLACEHOLDER) != 0;
                let new: Vec<u8> = (0..K64).map(|i| (i as u8) ^ 0x55).collect();
                let stored = rig.store(buffer, 0, &new).is_ok();
                let other = mem::MapViewOfFile(handle, mem::FILE_MAP_WRITE, 0, (5 * K64) as u32, K64);
                p.section_outlives_views = unmapped && stored && !other.Value.is_null() && same(other.Value.cast(), &new);
                p.lines.push(format!(
                    "  the GPU reads the view's bytes {}; the CPU reads through the view what the GPU wrote {}; the view made read-only under the heap {guarded}, \
                     and the GPU writes it all the same {through}; the view unmapped under the heap {unmapped}, the GPU's write then shows in a view mapped afterwards {}",
                    p.section_reads, p.section_writes, p.section_outlives_views
                ));
                if !other.Value.is_null() {
                    mem::UnmapViewOfFile(other);
                }
            }
        }
        drop(opened);
        if !unmapped && !view.Value.is_null() {
            mem::UnmapViewOfFile2(process, view, mem::MEM_PRESERVE_PLACEHOLDER);
        }
        windows_sys::Win32::Foundation::CloseHandle(handle);
        // The placeholder was split in two: each half is released.
        mem::VirtualFree(hole.cast(), 0, mem::MEM_RELEASE);
        mem::VirtualFree(hole.add(8 * K64).cast(), 0, mem::MEM_RELEASE);
    }
}

/// What opening costs, on `mb` MB each of private memory never touched
/// and of a committed section never touched: the time, the working set,
/// the card's account of the PC's memory shared with it; and how fast the
/// card copies out of such a heap against a shared buffer of today's kind.
unsafe fn cost(p: &mut Probe, rig: &mut Rig, memory: &dyn Fn() -> Option<[u64; 4]>, mb: usize) {
    let bytes = mb << 20;
    let shared = || memory().map_or(0, |m| m[3] >> 20);
    let ms = |speed: Option<f64>| speed.map_or("?".to_owned(), |ms| format!("{ms:.1}"));
    // SAFETY (the whole function): the allocation and the section below.
    unsafe {
        let base = mem::VirtualAlloc(std::ptr::null(), bytes, mem::MEM_RESERVE | mem::MEM_COMMIT | MEM_WRITE_WATCH, mem::PAGE_READWRITE).cast::<u8>();
        if !base.is_null() {
            let (set, account, started) = (working_set_mb(), shared(), std::time::Instant::now());
            let opened = open(&rig.device, From::Part(base as usize, bytes));
            let took = started.elapsed().as_secs_f64() * 1000.0;
            let placed = opened.as_ref().ok().and_then(|heap| place(&rig.device, heap, 0, bytes as u64).ok());
            let speed = placed.as_ref().and_then(|buffer| rig.copy_ms(buffer, bytes as u64).ok());
            p.lines.push(format!(
                "cost, {mb} MB of private memory never touched: {}; opened in {took:.1} ms; working set {set} -> {} MB; shared with the card {account} -> {} MB; \
                 the card copies it out in {} ms",
                hr(&opened),
                working_set_mb(),
                shared(),
                ms(speed)
            ));
            drop((placed, opened));
            mem::VirtualFree(base.cast(), 0, mem::MEM_RELEASE);
        }
        let invalid = windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        let handle = mem::CreateFileMappingW(invalid, std::ptr::null(), mem::PAGE_READWRITE | mem::SEC_COMMIT, (bytes as u64 >> 32) as u32, bytes as u32, std::ptr::null());
        if !handle.is_null() {
            let (set, account, started) = (working_set_mb(), shared(), std::time::Instant::now());
            let opened = open(&rig.device, From::Section(handle as usize));
            let took = started.elapsed().as_secs_f64() * 1000.0;
            let (set_opened, account_opened) = (working_set_mb(), shared());
            let placed = opened.as_ref().ok().and_then(|heap| place(&rig.device, heap, 0, bytes as u64).ok());
            let speed = placed.as_ref().and_then(|buffer| rig.copy_ms(buffer, bytes as u64).ok());
            p.lines.push(format!(
                "cost, {mb} MB of a committed section never touched: {}; opened in {took:.1} ms; working set {set} -> {set_opened} -> after the card read all of it {} MB; \
                 shared with the card {account} -> {account_opened} -> {} MB; the card copies it out in {} ms",
                hr(&opened),
                working_set_mb(),
                shared(),
                ms(speed)
            ));
            drop((placed, opened));
            windows_sys::Win32::Foundation::CloseHandle(handle);
        }
        // Today's kind of host copy, for the comparison.
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
            MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
            ..Default::default()
        };
        let mut buffer: Option<ID3D12Resource> = None;
        let made = rig.device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &buffer_desc(bytes as u64, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS),
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut buffer,
        );
        if let (Ok(()), Some(buffer)) = (made, buffer) {
            let speed = rig.copy_ms(&buffer, bytes as u64).ok();
            p.lines.push(format!("cost, for comparison: the card copies {mb} MB out of a shared buffer of today's kind in {} ms", ms(speed)));
        }
    }
}

// The census: which of the title memory that has host copies today could
// be opened, and by which opening.

/// Counts and bytes by kind, in the order of [`KINDS`].
#[derive(Default, Clone, Copy)]
struct Tally([(u64, u64); 6]);

const KINDS: [&str; 6] = [
    "private, committed whole (a part can be opened)",
    "view memory, one run of a section (one placed buffer)",
    "view memory, scattered pages",
    "view memory with unmapped pages",
    "private but not committed whole, or guarded",
    "other",
];

fn kind_of(at: usize, len: usize, known: &mut Vec<(usize, usize)>) -> usize {
    match cover(at, len) {
        Cover::Run(..) => return 1,
        Cover::Scattered => return 2,
        Cover::Holes => return 3,
        Cover::None => {}
    }
    let end = at + len;
    if known.iter().any(|&(from, to)| from <= at && end <= to) {
        return 0;
    }
    // SAFETY: plain data filled in by the query.
    let mut info: mem::MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a valid out pointer of the right size.
    let n = unsafe { mem::VirtualQuery(at as *const c_void, &mut info, size_of_val(&info)) };
    if n == 0 {
        return 5;
    }
    let reach = (info.BaseAddress as usize).saturating_add(info.RegionSize);
    if info.Type == mem::MEM_PRIVATE && info.State == mem::MEM_COMMIT && info.Protect == mem::PAGE_READWRITE {
        known.push((info.BaseAddress as usize, reach));
        return if reach >= end { 0 } else { 4 };
    }
    match info.Type {
        mem::MEM_PRIVATE => 4,
        mem::MEM_MAPPED => 3,
        _ => 5,
    }
}

/// The census lines for `spans` (start, bytes, whether a window outside
/// buffers).
fn census_of(spans: &[(u64, u64, bool)]) -> Vec<String> {
    let mut known = Vec::new();
    let (mut buffers, mut windows) = (Tally::default(), Tally::default());
    for &(start, len, window) in spans {
        let kind = kind_of(start as usize, len as usize, &mut known);
        let tally = if window { &mut windows } else { &mut buffers };
        tally.0[kind].0 += 1;
        tally.0[kind].1 += len;
    }
    let mut lines = Vec::new();
    for (name, tally) in [("title buffers", buffers), ("windows outside buffers", windows)] {
        let all = tally.0.iter().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        lines.push(format!("census, {name}: {} of {} MB", all.0, all.1 >> 20));
        for (kind, &(n, bytes)) in KINDS.iter().zip(&tally.0) {
            if n > 0 {
                lines.push(format!("census,   {kind}: {n} of {} MB", bytes >> 20));
            }
        }
    }
    let v = views();
    let (count, bytes) = (v.views.len(), v.views.values().map(|view| view.0 as u64).sum::<u64>());
    let pages = v.views.values().filter(|view| view.0 == K64).count();
    let big = v.views.values().map(|view| view.0).max().unwrap_or(0);
    lines.push(format!(
        "census, the title's views of physical pages: {count} of {} MB; {pages} of them one 64 KiB page; the longest {} MB",
        bytes >> 20,
        big >> 20
    ));
    for &(_, bytes, native_importable, _) in &v.sections {
        lines.push(format!(
            "census, a section of {} MB, {}",
            bytes >> 20,
            if native_importable {
                "eligible to be opened as one native heap"
            } else {
                "excluded from native heap imports by its backing"
            }
        ));
    }
    lines
}

/// With [`probe_level`] 2: one part of the title's own private memory
/// (the start of the biggest such title buffer, 4 MiB at most) is opened
/// for a moment, a buffer placed, 64 KiB read by the GPU and compared
/// with what the CPU reads there (the title may be writing it meanwhile:
/// the count of equal bytes is given), and all of it released. While the
/// heap stands (milliseconds) a `VirtualFree` of the title's on those
/// pages would fail.
fn real_part(spans: &[(u64, u64, bool)]) -> Vec<String> {
    let Some(host) = crate::host::host() else {
        return Vec::new();
    };
    let mut known = Vec::new();
    let found = spans
        .iter()
        .filter(|s| !s.2 && s.1 >= 2 * K64 as u64)
        .filter(|s| kind_of(s.0 as usize, s.1 as usize, &mut known) == 0)
        .max_by_key(|s| s.1);
    let Some(&(start, len, _)) = found else {
        return vec!["the title's memory: no title buffer in private, committed memory to try".to_owned()];
    };
    let at = (start as usize).next_multiple_of(K64);
    let bytes = ((start + len) as usize).saturating_sub(at).min(4 << 20) & !(K64 - 1);
    if bytes == 0 || !private_whole(at, bytes) {
        return vec!["the title's memory: the buffer found holds no whole 64 KiB page that is still committed".to_owned()];
    }
    let mut lines = Vec::new();
    let (set, started) = (working_set_mb(), std::time::Instant::now());
    let opened = open(&host.device, From::Part(at, bytes));
    lines.push(format!(
        "the title's memory, {} KiB at {at:#x} (of the title buffer {start:#x}+{len:#x}): {}; in {:.1} ms; working set {set} -> {} MB",
        bytes >> 10,
        hr(&opened),
        started.elapsed().as_secs_f64() * 1000.0,
        working_set_mb()
    ));
    if let Ok(heap) = &opened {
        let placed = place(&host.device, heap, 0, bytes as u64);
        lines.push(format!("  a buffer placed over it: {}", hr(&placed)));
        if let (Ok(buffer), Ok(mut rig)) = (&placed, Rig::new(&host.device)) {
            let mut before = vec![0u8; K64];
            crate::host::copy_mapped(before.as_mut_ptr(), at as *const u8, K64, false);
            let got = rig.fetch(buffer, 0, K64);
            let mut after = vec![0u8; K64];
            crate::host::copy_mapped(after.as_mut_ptr(), at as *const u8, K64, false);
            match got {
                Ok(got) => {
                    let equal = (0..K64).filter(|&i| got[i] == before[i] || got[i] == after[i]).count();
                    let zeros = got.iter().filter(|&&b| b == 0).count();
                    lines.push(format!(
                        "  the GPU read 64 KiB of the title's own bytes: {equal} of {K64} equal to what the CPU read just before or just after ({zeros} of them zero)"
                    ));
                }
                Err(e) => lines.push(format!("  the GPU's read failed: {e}")),
            }
        }
    }
    lines
}

/// Called once a second by the thread that submits, before a submission
/// (`host::sweep`): with [`probe_level`], the probe at the first call, the
/// census (on a thread of its own: it asks Windows about every copy) 30
/// and 150 seconds later.
pub(crate) fn tick() {
    if level() > 0 {
        say();
    }
    if probe_level() == 0 {
        return;
    }
    static STARTED: AtomicU64 = AtomicU64::new(0);
    static DONE: AtomicU64 = AtomicU64::new(0);
    let now = crate::host::now_ms().max(1);
    let started = match STARTED.compare_exchange(0, now, Ordering::Relaxed, Ordering::Relaxed) {
        Ok(_) => {
            let Some(host) = crate::host::host() else {
                return;
            };
            let mb = std::env::var("VICTORY_INPLACE_PROBE_MB").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(64usize);
            let took = std::time::Instant::now();
            let probe = probe(&host.device, &|| host.video_memory(), mb.min(1024));
            for line in &probe.lines {
                tracing::info!("in place probe: {line}");
            }
            tracing::info!("in place probe: took {:.0} ms", took.elapsed().as_secs_f64() * 1000.0);
            now
        }
        Err(started) => started,
    };
    let due = match DONE.load(Ordering::Relaxed) {
        0 => now >= started + 30_000,
        1 => now >= started + 150_000,
        _ => false,
    };
    if due {
        let which = DONE.fetch_add(1, Ordering::Relaxed);
        std::thread::spawn(move || {
            let spans = crate::shadow::spans();
            for line in census_of(&spans) {
                tracing::info!("in place {line}");
            }
            if which == 0 && probe_level() >= 2 {
                for line in real_part(&spans) {
                    tracing::info!("in place probe: {line}");
                }
            }
        });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Views as the runtime tells them: a range inside one view, or over
    /// views that continue each other in one section, is one run; over
    /// views from elsewhere it is scattered; over a gap it has holes.
    #[test]
    fn the_views_say_how_much_of_a_range_is_there() {
        const K64: usize = 64 << 10;
        // Addresses nothing has: only the record is asked.
        let at = 0x7ff1_0000_0000_usize;
        for (block, blocks) in [(0, 1), (1, 1), (4, 2)] {
            super::title_memory_view(at + block * K64, blocks * K64, 7, 0);
        }
        let shown = |from: usize, len: usize| super::shown_bytes(at + from, len);
        assert_eq!(shown(0, 8 * K64), Some(4 * K64 as u64));
        assert_eq!(shown(100, K64), Some(K64 as u64));
        assert_eq!(shown(K64 + 100, 2 * K64), Some(K64 as u64 - 100));
        assert_eq!(shown(5 * K64 + 1, 10), Some(10));
        assert_eq!(shown(2 * K64, 2 * K64), None);
        assert_eq!(shown(6 * K64, 2 * K64), None);
        // The same as runs: views that touch are one, cut to the range.
        let runs = |from: usize, len: usize| super::shown_runs(at + from, len);
        assert_eq!(runs(0, 8 * K64), vec![(at, 2 * K64), (at + 4 * K64, 2 * K64)]);
        assert_eq!(runs(100, K64), vec![(at + 100, K64)]);
        assert_eq!(runs(5 * K64 + 1, 10), vec![(at + 5 * K64 + 1, 10)]);
        assert_eq!(runs(2 * K64, 2 * K64), vec![]);
        super::views_gone(at + K64, K64);
        assert_eq!(shown(0, 2 * K64), Some(K64 as u64));
        assert_eq!(runs(0, 2 * K64), vec![(at, K64)]);
        super::views_gone(at, 8 * K64);
        assert_eq!(shown(0, 8 * K64), None);
    }

    #[test]
    fn views_say_what_one_placed_buffer_could_show() {
        let mut views = BTreeMap::new();
        let at = 0x7_0000_0000usize;
        views.insert(at, (4 * K64, 9, 16 * K64 as u64));
        // Continues the first in the section.
        views.insert(at + 4 * K64, (2 * K64, 9, 20 * K64 as u64));
        // Follows in address, from elsewhere in the section.
        views.insert(at + 6 * K64, (K64, 9, 3 * K64 as u64));
        // After a gap of one page.
        views.insert(at + 8 * K64, (K64, 9, 4 * K64 as u64));
        assert_eq!(cover_in(&views, at + K64, 2 * K64), Cover::Run(9, 17 * K64 as u64));
        assert_eq!(cover_in(&views, at + K64, 5 * K64), Cover::Run(9, 17 * K64 as u64));
        assert_eq!(cover_in(&views, at, 7 * K64), Cover::Scattered);
        assert_eq!(cover_in(&views, at + 6 * K64, 3 * K64), Cover::Holes);
        assert_eq!(cover_in(&views, at + 7 * K64, K64), Cover::None);
        assert_eq!(cover_in(&views, at - K64, 2 * K64), Cover::None);
    }

    /// The stretch around a run: views on both sides that follow in memory
    /// and in the section, up to a view from elsewhere or a gap.
    #[test]
    fn a_stretch_is_the_views_around_a_run_that_follow_in_the_section() {
        let mut views = BTreeMap::new();
        let at = 0x7_2000_0000usize;
        // From elsewhere in the section, just below.
        views.insert(at - K64, (K64, 9, 40 * K64 as u64));
        for (k, n) in [(0usize, 2usize), (2, 3), (5, 1)] {
            views.insert(at + k * K64, (n * K64, 9, ((10 + k) * K64) as u64));
        }
        // Next in memory, of another section; then a gap.
        views.insert(at + 6 * K64, (K64, 8, 16 * K64 as u64));
        views.insert(at + 8 * K64, (K64, 9, 18 * K64 as u64));
        let whole = Some((at, 6 * K64, 9, 10 * K64 as u64));
        assert_eq!(stretch_in(&views, at + 3 * K64 + 5, 10), whole);
        assert_eq!(stretch_in(&views, at, 6 * K64), whole);
        assert_eq!(stretch_in(&views, at + 5 * K64, 2 * K64), None, "into the other section");
        assert_eq!(stretch_in(&views, at + 6 * K64, K64), Some((at + 6 * K64, K64, 8, 16 * K64 as u64)));
        assert_eq!(stretch_in(&views, at + 7 * K64, K64), None, "the gap");
    }

    /// What the runtime forgets when memory is mapped anew.
    #[test]
    fn remapped_memory_forgets_its_views() {
        let at = 0x7_4000_0000usize;
        title_memory_view(at, 4 * K64, 77, 0);
        title_memory_view(at + 4 * K64, K64, 77, 4 * K64 as u64);
        assert_eq!(cover(at, 5 * K64), Cover::Run(77, 0));
        // One page inside the first view goes: the whole view is forgotten
        // (the runtime maps and tells again what stays of it).
        views_gone(at + K64, K64);
        assert_eq!(cover(at, K64), Cover::None);
        assert_eq!(cover(at + 4 * K64, K64), Cover::Run(77, 4 * K64 as u64));
        views_gone(at + 4 * K64, K64);
        assert_eq!(cover(at + 4 * K64, K64), Cover::None);
    }

    #[test]
    fn native_import_requires_the_current_eligible_section_generation() {
        const AT: usize = 0x6d00_0000_0000;
        // SAFETY: a pagefile section owned and closed by this test.
        unsafe {
            let section = mem::CreateFileMappingW(
                windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE,
                std::ptr::null(),
                mem::PAGE_READWRITE | mem::SEC_COMMIT,
                0,
                (2 * K64) as u32,
                std::ptr::null(),
            );
            assert!(!section.is_null());
            let handle = section as usize;

            title_memory_section(handle, (2 * K64) as u64, false);
            title_memory_view(AT, K64, handle, 0);
            title_memory_view(AT + K64, K64, handle, K64 as u64);
            assert!(
                native_stretch(AT, 2 * K64).is_none(),
                "an ineligible backing must not reach a native import API"
            );

            // Reusing a numeric handle with different eligibility cannot
            // bless views that still identify the previous generation.
            title_memory_section(handle, (2 * K64) as u64, true);
            assert!(native_stretch(AT, 2 * K64).is_none());
            views_gone(AT, 2 * K64);

            // Independent eligible sections retain their existing import.
            title_memory_view(AT, 2 * K64, handle, 0);
            let duplicate = native_stretch(AT, 2 * K64).expect("eligible current section");
            assert!(!duplicate.section.is_null());
            drop(duplicate);

            // Once the section owner is gone, even an address record that
            // has not yet been retired cannot make a recycled handle valid.
            title_memory_section_gone(handle);
            assert!(native_stretch(AT, 2 * K64).is_none());
            views_gone(AT, 2 * K64);
            windows_sys::Win32::Foundation::CloseHandle(section);
        }
    }

    /// Only private memory committed whole, read-write, is taken for a part.
    #[test]
    fn only_private_memory_committed_whole_is_a_part() {
        // SAFETY: an allocation of the test's own.
        unsafe {
            let base = mem::VirtualAlloc(std::ptr::null(), 8 * K64, mem::MEM_RESERVE, mem::PAGE_NOACCESS).cast::<u8>();
            assert!(!base.is_null());
            assert!(!private_whole(base as usize, K64), "reserved only");
            mem::VirtualAlloc(base.cast(), 4 * K64, mem::MEM_COMMIT, mem::PAGE_READWRITE);
            assert!(private_whole(base as usize, 4 * K64));
            assert!(private_whole(base as usize + K64, 2 * K64));
            assert!(!private_whole(base as usize, 5 * K64), "reaches into the reserved half");
            let mut old = 0;
            mem::VirtualProtect(base.cast(), K64, mem::PAGE_READONLY, &mut old);
            assert!(!private_whole(base as usize, 2 * K64), "a guarded page");
            mem::VirtualFree(base.cast(), 0, mem::MEM_RELEASE);
        }
    }

    pub(crate) fn warp() -> Option<ID3D12Device> {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        use windows::Win32::Graphics::Dxgi::*;
        // SAFETY: plain DXGI queries and device creation on the software
        // adapter; a card is never opened.
        unsafe {
            let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
            let adapter: IDXGIAdapter = factory.EnumWarpAdapter().ok()?;
            let desc = adapter.cast::<IDXGIAdapter1>().ok()?.GetDesc1().ok()?;
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 {
                return None;
            }
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).ok()?;
            device
        }
    }

    /// The probe, whole, on the software adapter: the same calls the card
    /// gets. The runtime's and the kernel's rules hold there; the card's
    /// driver is what a run with `VICTORY_INPLACE_PROBE=1` adds.
    #[test]
    fn warp_probe_opens_title_like_memory_and_the_gpu_sees_its_bytes() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = warp() else { return };
        if device.cast::<ID3D12Device13>().is_err() {
            eprintln!("no ID3D12Device13 here: parts of an allocation cannot be opened");
            return;
        }
        let probe = probe(&device, &|| None, 4);
        for line in &probe.lines {
            eprintln!("in place probe: {line}");
        }
        assert!(probe.part_reads, "the GPU reads private memory in place");
        assert!(probe.part_writes, "GPU writes land in private memory");
        assert!(probe.section_reads && probe.section_writes, "a committed section in place");
        assert!(probe.section_outlives_views, "the section's heap does not depend on views");
        assert!(probe.reserved_section_refused, "a reserved section is refused");
    }


    /// A run of a committed page-pool section opens as a heap on the section itself (no view of
    /// ours, nothing locked): the GPU reads the bytes the title's own view shows, at the offset a
    /// placed buffer uses. This is the placement a file-backed section could not give (section 14):
    /// the section here is a committed pagefile one, which the host call takes.
    #[test]
    fn warp_a_committed_section_opens_as_a_heap_with_its_bytes() {
        const K: usize = 64 << 10;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = warp() else { return; };
        // SAFETY (the whole test): the section, the placeholder and the views made here.
        unsafe {
            use windows_sys::Win32::System::Memory as mem;
            let process = windows_sys::Win32::System::Threading::GetCurrentProcess();
            let section = mem::CreateFileMappingW(
                windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE,
                std::ptr::null(),
                mem::PAGE_READWRITE | mem::SEC_COMMIT,
                0,
                (2 * K) as u32,
                std::ptr::null(),
            );
            assert!(!section.is_null(), "a committed section: {}", std::io::Error::last_os_error());
            title_memory_section(section as usize, 2 * K as u64, true);
            let hole = mem::VirtualAlloc2(process, std::ptr::null(), 2 * K, mem::MEM_RESERVE | mem::MEM_RESERVE_PLACEHOLDER, mem::PAGE_NOACCESS, std::ptr::null_mut(), 0).cast::<u8>();
            assert!(!hole.is_null());
            let view = mem::MapViewOfFile3(section, process, hole.cast(), 0, 2 * K, mem::MEM_REPLACE_PLACEHOLDER, mem::PAGE_READWRITE, std::ptr::null_mut(), 0);
            assert!(!view.Value.is_null(), "a view of it: {}", std::io::Error::last_os_error());
            title_memory_view(view.Value as usize, 2 * K, section as usize, 0);
            let bytes: Vec<u8> = (0..0x100u32).map(|i| (i as u8).wrapping_mul(37)).collect();
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), hole.add(0x40), bytes.len());
            match place_view_part_with(&device, hole as u64 + 0x40, 0x100, true) {
                Ok(placed) => {
                    assert!(placed.keep.is_none(), "the heap is the section, not a view of it");
                    assert_eq!(placed.bias, 0x40);
                    let mut rig = Rig::new(&device).expect("a rig");
                    let got = rig.fetch(&placed.buffer, placed.bias, bytes.len()).expect("the GPU reads the section's pages");
                    assert_eq!(got, bytes, "the GPU reads what the title's view shows");
                }
                Err((why, message)) => {
                    // A host without the call: nothing to verify, as the other warps do.
                    eprintln!("a committed section not opened as a heap here ({why:?}): {message}");
                }
            }
            forget_regions(hole as usize, 2 * K);
            assert_ne!(mem::UnmapViewOfFile2(process, view, mem::MEM_PRESERVE_PLACEHOLDER), 0);
            title_memory_section_gone(section as usize);
            views_gone(hole as usize, 2 * K);
            mem::VirtualFree(hole.cast(), 0, mem::MEM_RELEASE);
            windows_sys::Win32::Foundation::CloseHandle(section);
        }
    }

    /// The V1' go/no-go measurement (docs/perf-goal.md sections 18.2 and 19.1): how fast the COPY
    /// queue reads a copy-only placed heap over title memory, against the DIRECT queue. Both copy the
    /// same placed buffer into a device-local destination; the source stays COMMON, is never bound to a
    /// shader and is never transitioned out of COMMON (the probe's no-pin case), and the memory is
    /// released at the end - so this also re-tests the copy-only pin rule on the hardware. Run:
    /// `cargo test -p victory-gpu --lib copy_queue_reads_a_placed_heap -- --ignored --nocapture`
    #[test]
    #[ignore = "measures the copy-queue read of a placed heap on the hardware"]
    fn copy_queue_reads_a_placed_heap() {
        use windows_sys::Win32::System::Memory as mem;
        let Some(host) = crate::host::host() else { return };
        let device = &host.device;
        const SIZE: u64 = 64 << 20;
        // SAFETY: an allocation of the test's own; the heap, the rigs and the destination are live
        // until they are dropped at the end.
        unsafe {
            let base = mem::VirtualAlloc(
                std::ptr::null(),
                SIZE as usize,
                mem::MEM_RESERVE | mem::MEM_COMMIT | MEM_WRITE_WATCH,
                mem::PAGE_READWRITE,
            )
            .cast::<u8>();
            assert!(!base.is_null(), "a 64 MiB allocation");
            fill(base, SIZE as usize, 11);
            let start = base as u64;
            let placed = match place_part(device, start, SIZE) {
                Ok(placed) => placed,
                Err(e) => {
                    eprintln!("not placed: {e:?}");
                    mem::VirtualFree(base.cast(), 0, mem::MEM_RELEASE);
                    return;
                }
            };
            let mut direct = Rig::new(device).expect("a direct rig");
            let mut copy = Rig::new_copy(device).expect("a copy rig");
            let d = direct.copy_ms_from(&placed.buffer, placed.bias, SIZE).expect("the direct queue reads it");
            let c = copy.copy_ms_from(&placed.buffer, placed.bias, SIZE).expect("the copy queue reads it");
            let mb = SIZE as f64 / 1e6;
            eprintln!(
                "placed heap read ({} MB): direct queue {:.2} ms ({:.1} GB/s), copy queue {:.2} ms ({:.1} GB/s)",
                SIZE >> 20,
                d,
                mb / d,
                c,
                mb / c
            );
            assert!(d.is_finite() && c.is_finite());
            drop(placed);
            drop(direct);
            drop(copy);
            let gone = (0..500).any(|_| {
                if mem::VirtualFree(base.cast(), 0, mem::MEM_RELEASE) != 0 {
                    true
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    false
                }
            });
            assert!(gone, "copy-only placed memory frees: {}", std::io::Error::last_os_error());
        }
    }
    /// The V1' source on the hardware: a copy-only placement over title memory, read by the COPY
    /// queue into a device-local buffer, carries exactly the title's bytes - and the memory frees
    /// after the source is dropped (copy-only use pins nothing). Run:
    /// `cargo test -p victory-gpu --lib a_copy_only_send_source -- --ignored --nocapture`
    #[test]
    #[ignore = "hardware: the copy-only send source carries the title's bytes and frees"]
    fn a_copy_only_send_source_carries_the_title_bytes_and_frees() {
        use windows_sys::Win32::System::Memory as mem;
        let Some(host) = crate::host::host() else { return };
        let device = &host.device;
        const SIZE: u64 = 2 << 20;
        // SAFETY: an allocation of the test's own; the heap, the rigs and the destination live
        // until they are dropped at the end.
        unsafe {
            let base = mem::VirtualAlloc(
                std::ptr::null(),
                SIZE as usize,
                mem::MEM_RESERVE | mem::MEM_COMMIT | MEM_WRITE_WATCH,
                mem::PAGE_READWRITE,
            )
            .cast::<u8>();
            assert!(!base.is_null(), "a 2 MiB allocation");
            fill(base, SIZE as usize, 5);
            let wanted: Vec<u8> = std::slice::from_raw_parts(base, SIZE as usize).to_vec();
            let source = match send_source(base as u64, SIZE) {
                Some(source) => source,
                None => {
                    eprintln!("not openable here");
                    mem::VirtualFree(base.cast(), 0, mem::MEM_RELEASE);
                    return;
                }
            };
            // The COPY queue reads the placed pages into a device-local buffer ...
            let mut copy = Rig::new_copy(device).expect("a copy rig");
            let to = copy.committed(D3D12_HEAP_TYPE_DEFAULT, SIZE, D3D12_RESOURCE_STATE_COPY_DEST).expect("a destination");
            // SAFETY: two live buffers, the range inside both.
            copy.run(|list| list.CopyBufferRegion(&to, 0, &source.placed.buffer, source.placed.bias, SIZE))
                .expect("the copy queue reads the placed pages");
            // ... and the bytes are the title's.
            let mut direct = Rig::new(device).expect("a direct rig");
            let got = direct.fetch(&to, 0, SIZE as usize).expect("the bytes come back");
            assert_eq!(got, wanted, "the copy-only source carries the title's bytes");
            drop(source);
            let gone = (0..500).any(|_| {
                if mem::VirtualFree(base.cast(), 0, mem::MEM_RELEASE) != 0 {
                    true
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    false
                }
            });
            assert!(gone, "copy-only source memory frees: {}", std::io::Error::last_os_error());
        }
    }
    /// Stage 1's own call on the software adapter: a title buffer that
    /// begins and ends off the 64 KiB lines is placed over its pages, the
    /// GPU reads the buffer's bytes at the offset the views use, and its
    /// write lands at the title's address. Memory that is not committed
    /// whole is turned down without asking the host.
    #[test]
    fn warp_a_title_buffer_in_place_shows_its_bytes_at_its_offset() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = warp() else { return };
        if device.cast::<ID3D12Device13>().is_err() {
            return;
        }
        // SAFETY: an allocation of the test's own.
        unsafe {
            let base = mem::VirtualAlloc(std::ptr::null(), 8 * K64, mem::MEM_RESERVE | mem::MEM_COMMIT | MEM_WRITE_WATCH, mem::PAGE_READWRITE).cast::<u8>();
            let (start, len) = (base as u64 + K64 as u64 + 0x1230, 2 * K64 as u64 + 5);
            let placed = place_part(&device, start, len).unwrap_or_else(|e| panic!("not placed: {e:?}"));
            assert_eq!(placed.bias, 0x1230);
            assert_eq!(placed.gpu, placed.buffer.GetGPUVirtualAddress() + 0x1230);
            assert_eq!(placed.buffer.GetDesc().Width, 3 * K64 as u64, "the pages that hold the buffer");
            let mut rig = Rig::new(&device).unwrap();
            fill(start as *mut u8, len as usize, 7);
            let got = rig.fetch(&placed.buffer, placed.bias, len as usize).unwrap();
            assert!(same(start as *const u8, &got), "the GPU reads the title buffer's bytes");
            rig.store(&placed.buffer, placed.bias + 16, &[0xa5; 64]).unwrap();
            assert!(same((start + 16) as *const u8, &[0xa5; 64]), "the GPU's write is at the title's address");
            drop(placed);
            // Half of it decommitted: turned down, the host not asked.
            // The heap lets go of the pages a moment after its last
            // reference, if the adapter is busy with other tests' work.
            let gone = (0..500).any(|_| {
                let done = mem::VirtualFree(base.add(2 * K64).cast(), K64, mem::MEM_DECOMMIT) != 0;
                if !done {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                done
            });
            assert!(gone, "the heap keeps the pages");
            assert!(matches!(place_part(&device, start, len), Err(PartRefused::NotOpenable)));
            mem::VirtualFree(base.cast(), 0, mem::MEM_RELEASE);
        }
    }

    /// The census names each kind of memory.
    #[test]
    fn census_tells_private_memory_from_views() {
        // SAFETY: an allocation of the test's own.
        unsafe {
            let base = mem::VirtualAlloc(std::ptr::null(), 8 * K64, mem::MEM_RESERVE | mem::MEM_COMMIT, mem::PAGE_READWRITE) as u64;
            let view = 0x7_8000_0000u64;
            title_memory_view(view as usize, 2 * K64, 5, 0);
            title_memory_view(view as usize + 2 * K64, K64, 5, 9 * K64 as u64);
            let lines = census_of(&[(base, 2 * K64 as u64, false), (base + 4 * K64 as u64, K64 as u64, true), (view, K64 as u64, true), (view, 3 * K64 as u64, false)]);
            let text = lines.join("\n");
            assert!(text.contains("census, title buffers: 2 of"), "{text}");
            assert!(text.contains("census,   private, committed whole (a part can be opened): 1 of"), "{text}");
            assert!(text.contains("census,   view memory, scattered pages: 1 of"), "{text}");
            assert!(text.contains("census,   view memory, one run of a section (one placed buffer): 1 of"), "{text}");
            views_gone(view as usize, 3 * K64);
            mem::VirtualFree(base as *mut c_void, 0, mem::MEM_RELEASE);
        }
    }

    /// The openability predicate names the two backing kinds a placement can use and the reasons
    /// the other ranges cannot be opened, without creating anything.
    #[test]
    fn openability_names_private_and_view_memory_and_the_refusals() {
        let _turn = crate::indirect::tests::warp_turn();
        const K: usize = 64 << 10;
        // SAFETY: allocations of the test's own.
        unsafe {
            let private = mem::VirtualAlloc(std::ptr::null(), 8 * K, mem::MEM_RESERVE | mem::MEM_COMMIT, mem::PAGE_READWRITE) as u64;
            assert_eq!(openability(private, 4 * K as u64), Openability::Private);
            let reserved = mem::VirtualAlloc(std::ptr::null(), 8 * K, mem::MEM_RESERVE, mem::PAGE_NOACCESS) as u64;
            assert_eq!(openability(reserved, K as u64), Openability::Refused(NotOpenable::Unmapped));
            mem::VirtualFree(private as *mut c_void, 0, mem::MEM_RELEASE);
            mem::VirtualFree(reserved as *mut c_void, 0, mem::MEM_RELEASE);
        }
        // A range only the view registry knows, at one section run; then adjacent views from
        // elsewhere (scattered) and a gap (holes).
        let at = 0x7_9000_0000usize;
        title_memory_view(at, 2 * K, 77, 8 * K as u64);
        assert_eq!(openability(at as u64, 2 * K as u64), Openability::View { section: 77, offset: 8 * K as u64 });
        title_memory_view(at + 2 * K, K, 78, 0);
        assert_eq!(openability(at as u64, 3 * K as u64), Openability::Refused(NotOpenable::Scattered));
        title_memory_view(at + 4 * K, K, 77, 9 * K as u64);
        assert_eq!(openability(at as u64, 5 * K as u64), Openability::Refused(NotOpenable::Holes));
        views_gone(at, 5 * K);
        assert_eq!(openability(at as u64, K as u64), Openability::Refused(NotOpenable::Unmapped));
    }

    /// Our own view of a section run is unmapped when the last placed buffer that holds it goes,
    /// and not before: a heap is opened on it, so it must outlive the heap.
    #[test]
    fn our_section_view_is_unmapped_with_its_last_holder() {
        let _turn = crate::indirect::tests::warp_turn();
        const K: usize = 64 << 10;
        // SAFETY (the whole test): the section, placeholder and views made here.
        unsafe {
            let process = windows_sys::Win32::System::Threading::GetCurrentProcess();
            let section = mem::CreateFileMappingW(
                windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE,
                std::ptr::null(),
                mem::PAGE_READWRITE | mem::SEC_RESERVE,
                0,
                8 * K as u32,
                std::ptr::null(),
            );
            assert!(!section.is_null());
            let hole = mem::VirtualAlloc2(
                process,
                std::ptr::null(),
                8 * K,
                mem::MEM_RESERVE | mem::MEM_RESERVE_PLACEHOLDER,
                mem::PAGE_NOACCESS,
                std::ptr::null_mut(),
                0,
            )
            .cast::<u8>();
            assert!(!hole.is_null());
            mem::VirtualFree(hole.cast(), 4 * K, mem::MEM_RELEASE | mem::MEM_PRESERVE_PLACEHOLDER);
            // A title view of the section's first four pages, committed as `xmem` commits them.
            let view = mem::MapViewOfFile3(
                section,
                process,
                hole.cast(),
                0,
                4 * K,
                mem::MEM_REPLACE_PLACEHOLDER,
                mem::PAGE_READWRITE,
                std::ptr::null_mut(),
                0,
            );
            assert!(!view.Value.is_null());
            assert!(!mem::VirtualAlloc(view.Value, 4 * K, mem::MEM_COMMIT, mem::PAGE_READWRITE).is_null());
            let state = |at: usize| {
                let mut info: mem::MEMORY_BASIC_INFORMATION = std::mem::zeroed();
                let n = mem::VirtualQuery(at as *const c_void, &mut info, std::mem::size_of_val(&info));
                if n == 0 { 0 } else { info.State }
            };
            let ours = super::SectionView::map(section as usize, 0, 2 * K).expect("a view of ours");
            let base = ours.base();
            assert_eq!(state(base), mem::MEM_COMMIT, "our view is a mapping");
            let second = ours.clone();
            drop(ours);
            assert_eq!(state(base), mem::MEM_COMMIT, "held by the second reference");
            drop(second);
            assert_ne!(state(base), mem::MEM_COMMIT, "unmapped with the last holder");
            assert_ne!(mem::UnmapViewOfFile2(process, view, mem::MEM_PRESERVE_PLACEHOLDER), 0);
            mem::VirtualFree(hole.cast(), 0, mem::MEM_RELEASE);
            mem::VirtualFree(hole.add(4 * K).cast(), 0, mem::MEM_RELEASE);
            windows_sys::Win32::Foundation::CloseHandle(section);
        }
    }

    /// A window of the page pool over more than one title view is placed through our own view of
    /// its run: the card reads and writes the title's bytes, the title's views stay free to
    /// change, and our view is unmapped with the last placed buffer.
    #[test]
    fn warp_a_page_pool_window_is_placed_over_our_view_of_its_run() {
        const K: usize = 64 << 10;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = warp() else { return; };
        if windows::core::Interface::cast::<ID3D12Device13>(&device).is_err() {
            return;
        }
        // SAFETY (the whole test): the section, placeholder and views made here.
        unsafe {
            let process = windows_sys::Win32::System::Threading::GetCurrentProcess();
            let section = mem::CreateFileMappingW(
                windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE,
                std::ptr::null(),
                mem::PAGE_READWRITE | mem::SEC_RESERVE,
                0,
                8 * K as u32,
                std::ptr::null(),
            );
            assert!(!section.is_null());
            // The runtime registers a section it makes with the in-place tables, with whether the
            // host may import this exact backing; a test makes its own and registers it so.
            title_memory_section(section as usize, 8 * K as u64, true);
            // Above 4 GiB where the host still has the address: the old port gate is not part
            // of this mechanism. Any free placeholder does if the hint is taken.
            let hint = 0x60_0000_0000usize as *const c_void;
            let mut hole = mem::VirtualAlloc2(process, hint, 8 * K, mem::MEM_RESERVE | mem::MEM_RESERVE_PLACEHOLDER, mem::PAGE_NOACCESS, std::ptr::null_mut(), 0).cast::<u8>();
            if hole.is_null() {
                hole = mem::VirtualAlloc2(process, std::ptr::null(), 8 * K, mem::MEM_RESERVE | mem::MEM_RESERVE_PLACEHOLDER, mem::PAGE_NOACCESS, std::ptr::null_mut(), 0).cast::<u8>();
            }
            assert!(!hole.is_null());
            let base = hole as u64;
            // Two title views that follow in memory and in the section: pages 0..3 and 3..8.
            mem::VirtualFree(hole.add(3 * K).cast(), 5 * K, mem::MEM_RELEASE | mem::MEM_PRESERVE_PLACEHOLDER);
            let mut views = Vec::new();
            for (page, n) in [(0usize, 3usize), (3, 5)] {
                let view = mem::MapViewOfFile3(
                    section,
                    process,
                    hole.add(page * K).cast(),
                    (page * K) as u64,
                    n * K,
                    mem::MEM_REPLACE_PLACEHOLDER,
                    mem::PAGE_READWRITE,
                    std::ptr::null_mut(),
                    0,
                );
                assert!(!view.Value.is_null(), "{}", std::io::Error::last_os_error());
                assert!(!mem::VirtualAlloc(view.Value, n * K, mem::MEM_COMMIT, mem::PAGE_READWRITE).is_null());
                title_memory_view(view.Value as usize, n * K, section as usize, (page * K) as u64);
                views.push(view);
            }
            let start = base + K as u64 + 0x40;
            let len = 5 * K as u64;
            let placed = place_view_part(&device, start, len).unwrap_or_else(|e| panic!("not placed: {e:?}"));
            assert_eq!(placed.bias, 0x40);
            let keep_base = placed.keep.as_ref().map(|view| view.base()).expect("our view is kept");
            // One region (one view and one heap) for the run, shared by the placements in it.
            assert_eq!(region_count(), 1);
            let mut rig = Rig::new(&device).unwrap();
            for (i, b) in std::slice::from_raw_parts_mut(start as *mut u8, len as usize).iter_mut().enumerate() {
                *b = (i * 7 + 3) as u8;
            }
            let got = rig.fetch(&placed.buffer, placed.bias, len as usize).unwrap();
            assert!(got == std::slice::from_raw_parts(start as *const u8, len as usize), "the card reads the title's bytes, across both views");
            rig.store(&placed.buffer, placed.bias + 3 * K as u64, &[0x5a; 256]).unwrap();
            assert!(std::slice::from_raw_parts((start + 3 * K as u64) as *const u8, 256).iter().all(|&b| b == 0x5a), "the card's write shows in the title's view");
            // The title's own views may change under the heap; ours is the section's.
            let mut old = 0;
            assert_ne!(mem::VirtualProtect(views[0].Value, 256, mem::PAGE_READONLY, &mut old), 0);
            assert_ne!(mem::VirtualProtect(views[0].Value, 256, mem::PAGE_READWRITE, &mut old), 0);
            let got = rig.fetch(&placed.buffer, placed.bias, len as usize).unwrap();
            assert!(got == std::slice::from_raw_parts(start as *const u8, len as usize), "the card still reads the section's pages");
            // A second placement in the same run shares its view and heap.
            let second = place_view_part(&device, base + 6 * K as u64, 100).unwrap_or_else(|e| panic!("not placed: {e:?}"));
            assert_eq!(region_count(), 1, "the second placement shares the run's heap");
            assert_eq!(rig.fetch(&second.buffer, second.bias, 100).unwrap().len(), 100);
            // The title showing other pages there forgets the region; what was placed keeps it
            // alive until it goes.
            crate::inplace::title_memory_freeing(base as usize, 8 * K);
            assert_eq!(region_count(), 0, "the run is forgotten");
            drop((placed, second));
            // Our view went with the last holder: the address is free again.
            let mut info: mem::MEMORY_BASIC_INFORMATION = std::mem::zeroed();
            let n = mem::VirtualQuery(keep_base as *const c_void, &mut info, std::mem::size_of_val(&info));
            assert!(n != 0 && info.State != mem::MEM_COMMIT, "our view is unmapped with the placed buffer");
            for view in views {
                assert_ne!(mem::UnmapViewOfFile2(process, view, mem::MEM_PRESERVE_PLACEHOLDER), 0);
            }
            crate::inplace::views_gone(base as usize, 8 * K);
            title_memory_section_gone(section as usize);
            mem::VirtualFree(hole.cast(), 0, mem::MEM_RELEASE);
            mem::VirtualFree(hole.add(3 * K).cast(), 0, mem::MEM_RELEASE);
            windows_sys::Win32::Foundation::CloseHandle(section);
        }
    }

    /// View memory that is not one run of one section, and private memory, are refused by the
    /// page-pool placement: the caller makes a copy as before.
    #[test]
    fn place_view_part_refuses_scattered_and_private_memory() {
        const K: usize = 64 << 10;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = warp() else { return; };
        if windows::core::Interface::cast::<ID3D12Device13>(&device).is_err() {
            return;
        }
        // SAFETY (the whole test): the sections, placeholder and views made here.
        unsafe {
            let process = windows_sys::Win32::System::Threading::GetCurrentProcess();
            let mut sections = Vec::new();
            for _ in 0..2 {
                let s = mem::CreateFileMappingW(
                    windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE,
                    std::ptr::null(),
                    mem::PAGE_READWRITE | mem::SEC_RESERVE,
                    0,
                    2 * K as u32,
                    std::ptr::null(),
                );
                assert!(!s.is_null());
                sections.push(s);
            }
            let hole = mem::VirtualAlloc2(process, std::ptr::null(), 4 * K, mem::MEM_RESERVE | mem::MEM_RESERVE_PLACEHOLDER, mem::PAGE_NOACCESS, std::ptr::null_mut(), 0).cast::<u8>();
            assert!(!hole.is_null());
            mem::VirtualFree(hole.cast(), 2 * K, mem::MEM_RELEASE | mem::MEM_PRESERVE_PLACEHOLDER);
            let mut views = Vec::new();
            for (i, section) in sections.iter().enumerate() {
                let view = mem::MapViewOfFile3(
                    *section,
                    process,
                    hole.add(i * 2 * K).cast(),
                    0,
                    2 * K,
                    mem::MEM_REPLACE_PLACEHOLDER,
                    mem::PAGE_READWRITE,
                    std::ptr::null_mut(),
                    0,
                );
                assert!(!view.Value.is_null(), "{}", std::io::Error::last_os_error());
                assert!(!mem::VirtualAlloc(view.Value, 2 * K, mem::MEM_COMMIT, mem::PAGE_READWRITE).is_null());
                title_memory_view(view.Value as usize, 2 * K, *section as usize, 0);
                views.push(view);
            }
            // Adjacent in address, from two sections: scattered.
            let refused = matches!(place_view_part(&device, hole as u64, 4 * K as u64), Err((crate::residency::NoDirect::NotOpenable, _)));
            assert!(refused, "a scattered range is refused");
            // Private memory is the other mechanism's; the page-pool placement refuses it too.
            let private = mem::VirtualAlloc(std::ptr::null(), 4 * K, mem::MEM_RESERVE | mem::MEM_COMMIT, mem::PAGE_READWRITE);
            assert!(!private.is_null());
            let refused = matches!(place_view_part(&device, private as u64, 2 * K as u64), Err((crate::residency::NoDirect::NotOpenable, _)));
            assert!(refused, "private memory is not page-pool memory");
            mem::VirtualFree(private, 0, mem::MEM_RELEASE);
            for view in views {
                assert_ne!(mem::UnmapViewOfFile2(process, view, mem::MEM_PRESERVE_PLACEHOLDER), 0);
            }
            crate::inplace::views_gone(hole as usize, 4 * K);
            mem::VirtualFree(hole.cast(), 0, mem::MEM_RELEASE);
            mem::VirtualFree(hole.add(2 * K).cast(), 0, mem::MEM_RELEASE);
            for section in sections {
                windows_sys::Win32::Foundation::CloseHandle(section);
            }
        }
    }

    /// Our view keeps a section's pages alive after the title's own view is unmapped and the
    /// section handle closed: a page-free or a section close cannot recycle the bytes under a
    /// placed heap.
    #[test]
    fn our_view_keeps_the_sections_pages_after_the_title_lets_go() {
        let _turn = crate::indirect::tests::warp_turn();
        const K: usize = 64 << 10;
        // SAFETY (the whole test): the section, placeholder and views made here.
        unsafe {
            let process = windows_sys::Win32::System::Threading::GetCurrentProcess();
            let section = mem::CreateFileMappingW(
                windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE,
                std::ptr::null(),
                mem::PAGE_READWRITE | mem::SEC_RESERVE,
                0,
                4 * K as u32,
                std::ptr::null(),
            );
            assert!(!section.is_null());
            let hole = mem::VirtualAlloc2(process, std::ptr::null(), 4 * K, mem::MEM_RESERVE | mem::MEM_RESERVE_PLACEHOLDER, mem::PAGE_NOACCESS, std::ptr::null_mut(), 0).cast::<u8>();
            assert!(!hole.is_null());
            let view = mem::MapViewOfFile3(section, process, hole.cast(), 0, 4 * K, mem::MEM_REPLACE_PLACEHOLDER, mem::PAGE_READWRITE, std::ptr::null_mut(), 0);
            assert!(!view.Value.is_null());
            assert!(!mem::VirtualAlloc(view.Value, 4 * K, mem::MEM_COMMIT, mem::PAGE_READWRITE).is_null());
            std::ptr::write_bytes(view.Value.cast::<u8>(), 0x5a, 4 * K);
            let ours = super::SectionView::map(section as usize, 0, 4 * K).expect("a view of ours");
            // The title lets go of its view, then of the section.
            assert_ne!(mem::UnmapViewOfFile2(process, view, mem::MEM_PRESERVE_PLACEHOLDER), 0);
            windows_sys::Win32::Foundation::CloseHandle(section);
            let bytes = std::slice::from_raw_parts(ours.base() as *const u8, 4 * K);
            assert!(bytes.iter().all(|&b| b == 0x5a), "the section's pages stay with our view");
            drop(ours);
            mem::VirtualFree(hole.cast(), 0, mem::MEM_RELEASE);
        }
    }

    /// The fallback policy: view memory first when its switch asks, private memory when
    /// `VICTORY_INPLACE=3` asks.
    #[test]
    fn the_fallback_paths_follow_the_switches() {
        // Nothing asked for: no path.
        assert_eq!(fallback_paths(0, 0, true), (false, false));
        assert_eq!(fallback_paths(2, 1, false), (false, false));
        // The legacy levels do not take the fallback path for a title buffer; =3 does, for both.
        assert_eq!(fallback_paths(2, 0, true), (false, false));
        assert_eq!(fallback_paths(2, 0, false), (false, false));
        assert_eq!(fallback_paths(3, 0, true), (false, true));
        assert_eq!(fallback_paths(3, 0, false), (false, true));
        // View memory: windows from level 1, title buffers from level 2.
        assert_eq!(fallback_paths(0, 1, true), (true, false));
        assert_eq!(fallback_paths(0, 1, false), (false, false));
        assert_eq!(fallback_paths(0, 2, false), (true, false));
        assert_eq!(fallback_paths(3, 2, false), (true, true));
    }
}


#[cfg(test)]
mod stretch_tests {
    use super::{place_stretch_paths, private_stretch};
    use std::ffi::c_void;

    const K: u64 = 64 << 10;

    /// The committed private allocation around an ask is the stretch; a range beyond it is not.
    #[test]
    fn private_stretch_is_the_committed_allocation_around_the_ask() {
        // SAFETY: memory of this test's own.
        let base = unsafe { windows_sys::Win32::System::Memory::VirtualAlloc(std::ptr::null(), 3 * K as usize, windows_sys::Win32::System::Memory::MEM_RESERVE | windows_sys::Win32::System::Memory::MEM_COMMIT, windows_sys::Win32::System::Memory::PAGE_READWRITE) } as u64;
        assert!(base != 0);
        // SAFETY: the allocation; three pages.
        unsafe { std::ptr::write_bytes(base as *mut u8, 0x5A, 3 * K as usize) };
        let (from, to) = private_stretch(base + 100, base + 400, (base, base + 3 * K)).expect("the allocation is one committed private stretch");
        assert_eq!((from, to), (base, base + 3 * K), "the whole allocation, 64 KiB lines");
        // A clamp inside the allocation cuts it: the ask still fits.
        let (from, to) = private_stretch(base + 100, base + 400, (base, base + K)).expect("the first page holds the ask");
        assert_eq!((from, to), (base, base + K));
        // An ask that reaches past the clamp cannot be covered: no placement.
        assert!(private_stretch(base + K + 100, base + 2 * K + 100, (base, base + K)).is_none());
        // SAFETY: our allocation.
        unsafe { windows_sys::Win32::System::Memory::VirtualFree(base as *mut c_void, 0, windows_sys::Win32::System::Memory::MEM_RELEASE) };
    }

    /// The stretch the decision picks is one the part opening takes, and the GPU reads its bytes.
    #[test]
    fn warp_a_private_stretch_opens_as_a_heap_and_the_gpu_reads_its_bytes() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return; };
        if windows::core::Interface::cast::<windows::Win32::Graphics::Direct3D12::ID3D12Device13>(&device).is_err() {
            return;
        }
        // SAFETY: memory of this test's own.
        let base = unsafe { windows_sys::Win32::System::Memory::VirtualAlloc(std::ptr::null(), 4 * K as usize, windows_sys::Win32::System::Memory::MEM_RESERVE | windows_sys::Win32::System::Memory::MEM_COMMIT, windows_sys::Win32::System::Memory::PAGE_READWRITE) } as u64;
        assert!(base != 0);
        let pattern: Vec<u8> = (0..4 * K as usize).map(|i| (i * 37 % 251) as u8).collect();
        // SAFETY: the allocation, four pages.
        unsafe { std::ptr::copy_nonoverlapping(pattern.as_ptr(), base as *mut u8, pattern.len()) };
        let (from, to) = private_stretch(base + 0x1000, base + 0x1000 + 256, (base, base + 4 * K)).expect("the allocation is one committed private stretch");
        assert_eq!((from, to), (base, base + 4 * K));
        // place_private asks the process's own device; the opening is the primitive, on the test's.
        let placed = super::place_part(&device, from, to - from).expect("the part opening takes the stretch");
        let mut rig = super::Rig::new(&device).expect("a rig on the software adapter");
        let got = rig.fetch(&placed.buffer, placed.bias + 0x1000, 256).expect("the GPU reads the placed bytes");
        assert!(got == &pattern[0x1000..0x1000 + 256], "the GPU reads what the title's memory holds");
        drop(placed);
        // SAFETY: our allocation.
        unsafe { windows_sys::Win32::System::Memory::VirtualFree(base as *mut c_void, 0, windows_sys::Win32::System::Memory::MEM_RELEASE) };
    }
}

#[cfg(test)]
mod budget_tests {
    use std::ffi::c_void;

    /// What the shared (non-local) and local budgets say, (budget, usage) each, on the real card.
    fn budget(adapter: &windows::Win32::Graphics::Dxgi::IDXGIAdapter3) -> Option<[(u64, u64); 2]> {
        use windows::Win32::Graphics::Dxgi::*;
        let mut local = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        let mut shared = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: plain queries that fill our structures.
        unsafe {
            adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut local).ok()?;
            adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, &mut shared).ok()?;
        }
        Some([(local.Budget, local.CurrentUsage), (shared.Budget, shared.CurrentUsage)])
    }

    /// The first real adapter with 2 GiB or more of its own memory, its device, and its adapter for
    /// the budget queries.
    fn card() -> Option<(windows::Win32::Graphics::Direct3D12::ID3D12Device, windows::Win32::Graphics::Dxgi::IDXGIAdapter3, String)> {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::*;
        use windows::core::Interface;
        // SAFETY: plain DXGI enumeration and device creation; the card is opened and released here.
        unsafe {
            let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
            let mut i = 0;
            while let Ok(adapter) = factory.EnumAdapters1(i) {
                i += 1;
                let Ok(desc) = adapter.GetDesc1() else { continue };
                if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 || (desc.DedicatedVideoMemory as u64) < (2 << 30) {
                    continue;
                }
                let name = String::from_utf16_lossy(&desc.Description).trim_end_matches(char::from(0)).to_string();
                let mut device: Option<ID3D12Device> = None;
                if D3D12CreateDevice(&adapter.cast::<IDXGIAdapter>().ok()?, D3D_FEATURE_LEVEL_12_0, &mut device).is_err() {
                    continue;
                }
                if let (Some(device), Ok(adapter3)) = (device, adapter.cast::<IDXGIAdapter3>()) {
                    return Some((device, adapter3, name));
                }
            }
            None
        }
    }

    /// A buffer the way the copy machinery's system side is made: a CUSTOM heap, write-back pages,
    /// pool L0 (host::shared_buffer_own), and its cost against the budgets.
    fn system_buffer(device: &windows::Win32::Graphics::Direct3D12::ID3D12Device, bytes: u64) -> Option<windows::Win32::Graphics::Direct3D12::ID3D12Resource> {
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
            MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes.max(1),
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut out: Option<windows::Win32::Graphics::Direct3D12::ID3D12Resource> = None;
        // SAFETY: a plain upload buffer; the resource is released by the caller.
        unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_GENERIC_READ, None, &mut out) }.ok()?;
        out
    }

    /// The measured question of section 28: what a placed heap over the title's own private memory
    /// costs against the GPU's memory budgets, next to a plain system-memory buffer of the same size.
    /// Run with --ignored --nocapture on the card.
    #[test]
    #[ignore = "needs the real card: measures the shared budget of placed heaps"]
    fn a_placed_heap_spends_the_shared_budget_like_a_system_buffer() {
        let Some((device, adapter, name)) = card() else {
            eprintln!("no real card here");
            return;
        };
        if windows::core::Interface::cast::<windows::Win32::Graphics::Direct3D12::ID3D12Device13>(&device).is_err() {
            eprintln!("the card has no part opening (ID3D12Device13)");
            return;
        }
        eprintln!("card: {name}");
        let before = budget(&adapter).expect("the card answers the budget question");
        eprintln!("budget before: local {}/{} MB, shared {}/{} MB", before[0].0 >> 20, before[0].1 >> 20, before[1].0 >> 20, before[1].1 >> 20);
        for mb in [4u64, 16, 64] {
            let bytes = mb << 20;
            let plain = system_buffer(&device, bytes);
            let after_plain = budget(&adapter).expect("budget");
            let plain_local = after_plain[0].1.saturating_sub(before[0].1) >> 20;
            let plain_shared = after_plain[1].1.saturating_sub(before[1].1) >> 20;
            drop(plain);
            std::thread::sleep(std::time::Duration::from_millis(100));
            let after_drop = budget(&adapter).expect("budget");
            // SAFETY: memory of this test's own.
            let base = unsafe { windows_sys::Win32::System::Memory::VirtualAlloc(std::ptr::null(), bytes as usize, windows_sys::Win32::System::Memory::MEM_RESERVE | windows_sys::Win32::System::Memory::MEM_COMMIT, windows_sys::Win32::System::Memory::PAGE_READWRITE) } as u64;
            assert!(base != 0);
            // SAFETY: the allocation, touched so it is resident.
            unsafe { std::ptr::write_bytes(base as *mut u8, 0x5A, bytes as usize) };
            let placed = super::place_part(&device, base, bytes).expect("the part opening takes a committed private allocation");
            let after_placed = budget(&adapter).expect("budget");
            let placed_local = after_placed[0].1.saturating_sub(after_drop[0].1) >> 20;
            let placed_shared = after_placed[1].1.saturating_sub(after_drop[1].1) >> 20;
            eprintln!("{mb} MB: plain system buffer: shared +{plain_shared} MB, local +{plain_local} MB; placed heap over private memory: shared +{placed_shared} MB, local +{placed_local} MB");
            drop(placed);
            std::thread::sleep(std::time::Duration::from_millis(100));
            // SAFETY: our allocation.
            unsafe { windows_sys::Win32::System::Memory::VirtualFree(base as *mut c_void, 0, windows_sys::Win32::System::Memory::MEM_RELEASE) };
        }
        let after = budget(&adapter).expect("budget");
        eprintln!("budget after: local {}/{} MB, shared {}/{} MB", after[0].0 >> 20, after[0].1 >> 20, after[1].0 >> 20, after[1].1 >> 20);
    }
}
#[cfg(test)]
mod region_tests {
    use std::ffi::c_void;
    const K: u64 = 64 << 10;

    /// Two placements in one committed private allocation share one region heap, the GPU reads each
    /// at its offset, and a mapping change over the range drops the cache entry.
    #[test]
    fn warp_placements_in_one_private_allocation_share_one_heap() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return; };
        if windows::core::Interface::cast::<windows::Win32::Graphics::Direct3D12::ID3D12Device13>(&device).is_err() {
            return;
        }
        // SAFETY: memory of this test's own.
        let base = unsafe { windows_sys::Win32::System::Memory::VirtualAlloc(std::ptr::null(), 4 * K as usize, windows_sys::Win32::System::Memory::MEM_RESERVE | windows_sys::Win32::System::Memory::MEM_COMMIT, windows_sys::Win32::System::Memory::PAGE_READWRITE) } as u64;
        assert!(base != 0);
        let pattern: Vec<u8> = (0..4 * K as usize).map(|i| (i * 29 % 251) as u8).collect();
        // SAFETY: the allocation, four pages.
        unsafe { std::ptr::copy_nonoverlapping(pattern.as_ptr(), base as *mut u8, pattern.len()) };
        let first = super::place_part(&device, base, K).expect("the first placement");
        assert_eq!(super::private_region_count(), 1, "one region heap for the run");
        let second = super::place_part(&device, base + 2 * K, K).expect("the second placement");
        assert_eq!(super::private_region_count(), 1, "the second placement shares the region's heap");
        let mut rig = super::Rig::new(&device).expect("a rig on the software adapter");
        let got = rig.fetch(&second.buffer, second.bias, 256).expect("the GPU reads the second placement");
        assert!(got == &pattern[2 * K as usize..2 * K as usize + 256], "at its offset in the heap");
        // A mapping change over the range drops the cache entry (the placed buffers keep the heap).
        super::forget_private_regions(base as usize, K as usize);
        assert_eq!(super::private_region_count(), 0, "the cache entry goes");
        drop((first, second));
        // SAFETY: our allocation.
        unsafe { windows_sys::Win32::System::Memory::VirtualFree(base as *mut c_void, 0, windows_sys::Win32::System::Memory::MEM_RELEASE) };
    }
}
#[cfg(test)]
mod admission_tests {
    /// The placement budget never exceeds the switch's ceiling and keeps a third of the shared
    /// budget's free bytes for the title (docs section 31: placed heaps charge that budget).
    #[test]
    fn placement_room_keeps_a_third_of_the_shared_budget() {
        use super::room_limit;
        const GIB: u64 = 1 << 30;
        const MIB: u64 = 1 << 20;
        // No groups known: the switch's ceiling, as before.
        assert_eq!(room_limit(4 * GIB, None), 4 * GIB);
        // The ceiling binds while the budget has room for more than it.
        assert_eq!(room_limit(4 * GIB, Some((7 * GIB, 1 * GIB))), 4 * GIB);
        // The room binds when the budget is nearly full: two thirds of what is left.
        let two_thirds_of_a_gib = (GIB / 3) * 2;
        assert_eq!(room_limit(4 * GIB, Some((7 * GIB, 6 * GIB))), two_thirds_of_a_gib);
        assert_eq!(room_limit(1 * GIB, Some((7 * GIB, 6 * GIB))), two_thirds_of_a_gib);
        // Nothing left, or the figures inconsistent: nothing is admitted by room.
        assert_eq!(room_limit(4 * GIB, Some((7 * GIB, 7 * GIB))), 0);
        assert_eq!(room_limit(4 * GIB, Some((7 * GIB, 99 * GIB))), 0);
        // Integer arithmetic keeps the third: 3 MiB free admits 2.
        assert_eq!(room_limit(4 * GIB, Some((10 * MIB, 7 * MIB))), 2 * MIB);
    }
}