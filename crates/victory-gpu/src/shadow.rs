//! Host copies of title buffers (decision 0007, step 3 and "Copies of title
//! memory"). Title buffers are title memory, which the host GPU cannot
//! read, so a buffer a draw uses gets a persistent host buffer of its size
//! on first use (system memory shaders may also write), and the ranges each
//! submission reads (vertex, index and constant data, buffer views) are
//! brought up to date from title memory before it runs: the 64 KiB pages
//! the title wrote since they were last copied ([`crate::watch`]: write
//! watching, or read-only guards on physical-page views), all of it where
//! neither works. A title GPU address inside the buffer is the same offset
//! in its copy. Ranges shaders write go back to title memory after the
//! submission ([`Shadow::gpu_writes`]).
//!
//! shortcut: only the ranges draws are known to read are brought up to
//! date (vertex and index buffer views, constant buffers in tables, root
//! descriptors, buffer views in tables); buffers read through directly
//! indexed heaps keep what their first use copied.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use crate::host::{HostList, host};
use crate::watch::PAGE;

/// A title buffer's host copy.
pub(crate) struct Shadow {
    /// The bytes of `buffer`, once asked.
    width: std::sync::OnceLock<u64>,
    pub(crate) buffer: ID3D12Resource,
    /// What the merge compares a fetched card byte against (see [`PreState`]): for a copy in
    /// the card's memory, the sparse pieces of its declared shader-write ranges (made at its
    /// first declaration, stage S4.2) or - for the rare copy whose pieces could not be made -
    /// a dense stock fallback allocated at that moment; nothing before the first declaration.
    /// For a one-sided copy, its own buffer's mapping.
    pre_state: PreState,
    gpu: u64,
    /// Where the title buffer starts and how long it is.
    start: u64,
    len: u64,
    /// Serializes writers updating `copied` and `ranged` (`copy_stale`, `merge_under_writes`, `landed`).
    copy_lock: Mutex<()>,
    /// Per page of title memory from `start`'s on: the write-watch asking
    /// after which it was last copied (0: never). Written under `copy_lock`,
    /// read lock-free by [`Shadow::nothing_new_with`].
    copied: Box<[AtomicU64]>,
    /// Two ranges of title memory taken whole, the last one and the longest,
    /// and the asking after which each was ([`Shadow::copy_stale`]). A page
    /// a range holds in part cannot say so in `copied`. Written under
    /// `copy_lock`, read lock-free via SeqLock (`ranged_seq`).
    ranged_seq: AtomicU64,
    ranged: [(AtomicUsize, AtomicUsize, AtomicU64); 2],
    /// Whether the memory is write-watched: unknown, yes, no.
    watched: AtomicU8,
    /// Ranges shaders of a submission not yet copied back may be writing:
    /// title memory there is older than the copy.
    pending: Mutex<Vec<(usize, usize)>>,
    /// Whether any of the copy's bytes ever went up to the card (a send took a non-empty range): the
    /// up-copy check's history instrument (design section 83). Set where `card_dirty` takes ranges.
    sent_once: std::sync::atomic::AtomicBool,
    /// Whether the title told the card its contents are undefined (a `DiscardResource` on the copy's
    /// buffer, design section 94): the at-rest equality no longer holds for it.
    undefined: std::sync::atomic::AtomicBool,
    /// Lock-free fast-path mirror of `!pending.is_empty()`, updated under `pending`'s lock.
    has_pending: std::sync::atomic::AtomicBool,
    /// With the sparse race witness ([`SPARSE_RACE`], `VICTORY_SPARSE_RACE_CHECK=1`): how many
    /// merge bodies are reading or writing the pre-state holder's pieces on this copy right now. A
    /// declaration fill reads it to count a fill under a merge that takes no `merging` lock
    /// ([`Shadow::card_merge`]); 0, and never touched, without the switch.
    ref_writing: AtomicU32,
    /// With [`relay`]: how many submissions not yet copied back declared
    /// each range of `pending` ([`Flights`]). Locked inside `pending`'s
    /// lock.
    flights: Mutex<Flights>,
    /// The copy's bytes before the submission ran, for the ranges its
    /// shaders write (`pending`), each at its offset in the copy: what the
    /// GPU wrote differs. Room for the whole copy; only those ranges' bytes
    /// are set (and read).
    before: Mutex<Option<Vec<u8>>>,
    /// Held shared while pieces of the copy are landed (`crate::land`), each
    /// its own bytes of it on several threads, and alone while title bytes
    /// go in under shader writes ([`Shadow::merge_under_writes`]), which
    /// takes `before`'s lock too. Taken ahead of that one.
    merging: RwLock<()>,
    /// With snapshots kept ([`keeps`]): which 64 KiB pieces of the snapshot
    /// hold the copy's bytes as they are now, and whether the snapshot is
    /// counted in [`KEPT_BYTES`].
    kept: Mutex<(Vec<bool>, bool)>,
    /// When the copy was last asked for (`crate::host::moment`): a window
    /// outside buffers nothing asked for in a while, and nothing holds, is
    /// let go ([`let_go_idle`]).
    used: AtomicU64,
    /// The lowest and highest title address asked for in the copy (a
    /// window is 4 MiB whatever was asked: measured for the memory line).
    asked: [AtomicU64; 2],
    /// Asks for the copy that gave no length (root views: they read from
    /// their address to the copy's end, whatever lies there).
    unsized_asks: AtomicU64,
    /// Whether shaders were ever declared to write it.
    written: std::sync::atomic::AtomicBool,
    /// A number no other copy has had. Its address is no name for a copy:
    /// one let go and another made may share it.
    id: u64,
    /// With [`cards`], for a big title buffer: `buffer` is in the card's
    /// own memory, and this is the rest of the copy.
    card: Option<Card>,
    /// Of a by-address arena in the one-buffer path (`VICTORY_ARENA_ONE`): where its one
    /// host-visible buffer lives, and that this copy has none of the two-sided send path.
    /// [`Arena::No`] for every other copy. (Its bytes are in the placement ledger through the
    /// buffer's heap class, and in [`ARENA_CARD_BYTES`]/[`ARENA_SPILLED_BYTES`] for the memory
    /// report line.)
    arena_one: Arena,
    /// A window of title memory outside buffers, not a title buffer's copy.
    window: bool,
    /// Of a by-address arena's copy (`VICTORY_ARENA_ONE=0`): only the dwords the title changed go
    /// up ([`Shadow::keep_stores`]). History/scope: the dwords-only send is unreachable in the
    /// shipping title-send path (`Shadow::take` returns through its title branch first); the flag
    /// is the source-classification marker `host::place::owned` reads under the off-by-default
    /// `VICTORY_BVH_SIZE_COPY` control, its only live reader.
    changes_only: std::sync::atomic::AtomicBool,
    /// Whether its title memory is write-combined ([`Shadow::write_combined`]):
    /// 0 not known yet, 1 no, 2 yes.
    wc: AtomicU8,
    /// A window in card memory the CPU maps ([`window_mapped_for`]).
    mapped: bool,
    /// Bytes this copy holds in the read-only mapped class ([mapped_readonly_for]), 0 otherwise:
    /// what the class's budget is counted with and given back when the copy goes.
    mapped_own: u64,
    /// With `VICTORY_MAPPED_BUFFERS`: the copy's host buffer is in the card's memory and the CPU
    /// maps it - the refresh writes the mapping, no send list is made, and (with a `card`) the
    /// stock pre-state/compare/fetch/merge is the copy-back. The mapping itself, and the bytes the
    /// class charged the card budget ([`MAPPED_CARD_BUFFERS`]).
    mapped_card: Option<MappedCard>,
    /// With `crate::inplace`: not a copy at all. `buffer` is placed in a
    /// heap opened on the title memory itself, so shaders read and write
    /// the title's own bytes and nothing is copied either way. The heap,
    /// and the bytes from the buffer's first byte to `start` (the heap
    /// begins on a 64 KiB line; a title buffer need not).
    place: Option<(windows::Win32::Graphics::Direct3D12::ID3D12Heap, u64)>,
    /// With `place`: the view of ours the heap was opened on, held so the section's pages stay
    /// alive while a placed buffer does ([`crate::inplace::SectionView`]).
    place_keep: Option<std::sync::Arc<crate::inplace::SectionView>>,
    /// With `place`: the charge the placed copy's region heap makes to the PC's shared budget,
    /// held while the heap is (so the admission's figure is the heaps still open).
    place_charge: Option<std::sync::Arc<crate::inplace::HeapCharge>>,
    /// Bytes of this copy whose GPU-visible side is system memory because no device-local side
    /// was made, and why ([`crate::residency::Fallback`]); counted in [`crate::residency`] while
    /// the copy lives. 0 when the GPU-visible side is device-local (or the copy is placed).
    fallback: (u64, crate::residency::Fallback),
    /// The copy-only placement the send bridge reads this copy's dirty runs from
    /// (`VICTORY_SEND_DIRECT`, `crate::inplace::send_source`): made at its first send when the title
    /// memory can be opened whole, or at the first send`; dropped when the title frees the memory.
    send_source: Mutex<Option<std::sync::Arc<crate::inplace::SendSource>>>,
    /// With [`grow`]: the windows of the same memory this one took the place
    /// of, while anything still holds them (a descriptor slot made before, a
    /// pass's kept range, a list): what is brought up to date or written
    /// through this one is through them too, so whatever reads them reads
    /// the same bytes ([`Shadow::forward`]).
    before_me: Mutex<Vec<std::sync::Weak<Shadow>>>,
    /// With [`grow`]: a longer window took this one's place ([`TAKEN_OVER`]).
    taken_over: std::sync::atomic::AtomicBool,
}

/// From crossducking/RAZDA4A-XEN 76b58130 via vix0e0e/VIctory-LITE e66dcc25
/// and advantyx/VIctyx 7f5497c8. The GPU reads the submission's snapshot, so a dense CPU side
/// can use pageable process memory. Single-sided buffers and the upload checker still need a
/// D3D12 resource.
///
/// Stage S4.2: a copy in the card's memory no longer gets one eagerly. The two allocations left
/// are the **lazy dense stock fallback** of a promoted carded copy whose sparse pre-state pieces
/// could not be made (`Shadow::promote`, the H4 rule of design section 155; allocated at that
/// moment and counted as `fell back whole`), and the two-sided by-address arena's own CPU side
/// while `VICTORY_ARENA_ONE=0` keeps that path.
enum CardCpu {
    Shared(ID3D12Resource, u64),
    Private { address: usize, size: u64 },
    /// File-backed pages ([pre_state_take]): a pre-state side that is not system commit, so a PC
    /// whose commit is what the driver's compiles wait for keeps the room. The view is one
    /// allocation of the arena at offset at; size is the rounded allocation.
    File { view: *mut u8, at: u64, size: u64 },
}

pub(crate) static PRIVATE_CPU_BYTES: AtomicU64 = AtomicU64::new(0);
/// Live bytes of the dense CPU sides left after S4.2 (lazy H4 stock fallbacks and the two-sided
/// by-address arenas), by where they live ([pre_state_line]). The sparse pre-state pieces are
/// counted by [`PRE_PIECE_BYTES`], not here.
pub(crate) static PRE_STATE_SHARED_BYTES: AtomicU64 = AtomicU64::new(0);
pub(crate) static PRE_STATE_FILE_BYTES: AtomicU64 = AtomicU64::new(0);
static PRE_STATE_FILE_REFUSED: AtomicU64 = AtomicU64::new(0);
static PRE_STATE_FILE_CAPACITY: AtomicU64 = AtomicU64::new(0);
/// Dense stock fallbacks taken since the start, and their bytes: a promoted carded copy whose
/// sparse pre-state pieces could not be made (the H4 rule of design section 155). The pre-state
/// line's "fell back whole".
static PRE_STATE_FALLBACK: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The unit the pre-state arena hands out: a file mapping's views must start on the allocation
/// granularity, 64 KiB on every Windows it runs on.
const PRE_STATE_PAGE: u64 = 64 << 10;

/// One sparse file whose ranges hold the pre-state (the sparse pieces of the declared
/// shader-write ranges, and what is left of dense CPU sides) when VICTORY_PRE_STATE_FILE_MB asks
/// for it.
///
/// Why: a copy in the card's memory used to be committed three times (title pages, CPU side,
/// card side). The reference is written and read every frame, but the PC's commit is what the
/// driver's shader compiles need, and on a 16 GB PC the compiles were held back with the CPU
/// sides at some 3-6 GB (docs/unified-memory-audit.md 3.2, and the run of 2026-11-30 that ran out of
/// commit in the opening cutscene). File-backed pages are the system's cache, not commit, so the
/// reference costs the commit nothing while it is resident. The file is opened with
/// FILE_FLAG_DELETE_ON_CLOSE and removed when the process's last handle to it closes, a crash
/// included.
struct PreStateArena {
    mapping: windows_sys::Win32::Foundation::HANDLE,
    /// Kept open: the mapping lives as long as the file behind it.
    _file: std::fs::File,
    size: u64,
    /// First byte never handed out.
    next: u64,
    /// Ranges given back, by start and length.
    free: Vec<(u64, u64)>,
}

static PRE_STATE_ARENA: std::sync::OnceLock<Option<Mutex<PreStateArena>>> = std::sync::OnceLock::new();

// SAFETY: the arena is a file mapping and its handles: plain numbers the system owns. Every use is
// under the Mutex it is stored in, and a file mapping's pages may be read and written by any
// thread; the pre-state views they hold are handed to one copy each.
unsafe impl Send for PreStateArena {}

/// The arena's two switches, by their stage-S4.3 names: `VICTORY_PRE_STATE_FILE_*` wins, and the
/// old `VICTORY_MIRROR_FILE_*` names are read as one-release aliases so the S2/S3 logs stay
/// readable (design section 155, S4.3). **Removal boundary:** the aliases stay for the release
/// after the 2026-12-02 A/B release and are removed in the first release after it (they are
/// documented, not removed, while the S2/S3 logs are still the evidence base). Pure over the reads,
/// for the test.
fn pre_state_file_switch(now: Option<std::ffi::OsString>, old: Option<std::ffi::OsString>) -> Option<std::ffi::OsString> {
    now.or(old)
}

/// The arena, made on first use from [`pre_state_budget_mb`]: a file's pages for the pre-state (the
/// sparse pieces and the dense CPU sides), by default on a host of 20 GB of RAM or less (the stock
/// D3D12 system-memory sides on a larger one, which has the commit to keep them).
/// `VICTORY_PRE_STATE_FILE_DIR` names the folder, the process's temp folder by default; the old
/// `VICTORY_MIRROR_FILE_*` names are read as one-release aliases (stage S4.3; the dated removal
/// boundary is on [`pre_state_file_switch`]).
fn pre_state_arena() -> Option<&'static Mutex<PreStateArena>> {
    PRE_STATE_ARENA
        .get_or_init(|| {
            // History: the old names are one-release aliases; the dated removal boundary is on
            // [`pre_state_file_switch`].
            let asked = pre_state_file_switch(
                std::env::var_os("VICTORY_PRE_STATE_FILE_MB"),
                std::env::var_os("VICTORY_MIRROR_FILE_MB"),
            );
            let small = crate::residency::small_host_ram();
            let dir = pre_state_file_switch(
                std::env::var_os("VICTORY_PRE_STATE_FILE_DIR"),
                std::env::var_os("VICTORY_MIRROR_FILE_DIR"),
            )
            .map_or_else(std::env::temp_dir, std::path::PathBuf::from);
            let volume_free_mb = crate::residency::volume_free_mb(&dir);
            let mb = pre_state_budget_mb(asked.as_deref(), small, volume_free_mb);
            // A test run is not a host: a six-gigabyte sparse file made for every test binary
            // would only make the tests about copies slower and stranger. The file-backed arenas
            // are tested where they are asked for by name.
            if mb == 0 || (cfg!(test) && asked.is_none()) {
                return None;
            }
            let size = mb.saturating_mul(1 << 20).next_multiple_of(PRE_STATE_PAGE);
            match pre_state_arena_make(size) {
                Some(arena) => {
                    PRE_STATE_FILE_CAPACITY.store(size, Ordering::Relaxed);
                    tracing::info!(
                        mb = size >> 20,
                        small_host = small,
                        "the pre-state is file-backed (VICTORY_PRE_STATE_FILE_MB; on by default on a small host): its pages are the file cache, not commit"
                    );
                    Some(Mutex::new(arena))
                }
                None => {
                    tracing::warn!(
                        mb,
                        "VICTORY_PRE_STATE_FILE_MB asked for a file-backed pre-state and the file could not be made: the stock CPU sides stay"
                    );
                    None
                }
            }
        })
        .as_ref()
}


/// How many MB of file pages the pre-state may use: `VICTORY_PRE_STATE_FILE_MB` when named (0: the
/// stock D3D12 system-memory CPU sides; the old `VICTORY_MIRROR_FILE_MB` is a one-release alias -
/// its dated removal boundary is on [`pre_state_file_switch`]);
/// else 12288 MB on a small host - the repo's one classification of one,
/// `crate::residency::small_host_ram` - and 0 on a larger one. A two-sided copy is committed three
/// times - title pages, CPU side, card side - and the CPU side is the one that is only ever
/// written and read by the CPU, so on the small hosts whose commit is what the driver's compiles
/// need its pages are the file cache, not commit (sections 11 and 18 of
/// docs/pc-native-memory.md). A larger host has the commit to keep the stock CPU side, which is
/// faster than a file's pages.
///
/// The reserve is virtual on NTFS (the file is sparse-flagged, section 40): only the pages handed
/// out and written cost clusters. A filesystem that does not keep the flag allocates it whole, and
/// the reserve would then be as real as the disk is: so the resolver never asks for more than half
/// of what the volume holding the pre-state file has free above 4 GiB, and keeps the measured 6144 MB
/// where the volume's free space cannot be read.
fn pre_state_budget_mb(asked: Option<&std::ffi::OsStr>, small_host: bool, volume_free_mb: Option<u64>) -> u64 {
    if let Some(asked) = asked {
        return asked.to_str().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0);
    }
    if !small_host {
        return 0;
    }
    /// The reserve a small host gets when the disk can carry it.
    const WANT_MB: u64 = 12288;
    /// Left on the volume whatever the pre-state reserve asks for.
    const KEEP_MB: u64 = 4096;
    /// Below this a file-backed pre-state saves little and can fail at the first large copy; the
    /// stock CPU side is the safer one there.
    const LEAST_MB: u64 = 1024;
    match volume_free_mb {
        Some(free) => WANT_MB.min((free.saturating_sub(KEEP_MB) / 2).max(LEAST_MB)),
        None => 6144,
    }
}

#[cfg(test)]
mod pre_state_budget_tests {
    use super::pre_state_budget_mb;
    use std::ffi::OsStr;

    #[test]
    fn the_pre_state_budget_is_the_switch_else_twelve_gigabytes_on_a_small_host() {
        assert_eq!(pre_state_budget_mb(None, true, Some(200_000)), 12288, "a small host's pre-state is file pages by default");
        assert_eq!(pre_state_budget_mb(None, true, Some(8192)), 2048, "a small volume halves what it has above 4 GiB");
        assert_eq!(pre_state_budget_mb(None, true, Some(5000)), 1024, "the least reserve is 1024 MB");
        assert_eq!(pre_state_budget_mb(None, true, None), 6144, "an unknown volume keeps the measured reserve");
        assert_eq!(pre_state_budget_mb(None, false, Some(200_000)), 0, "a large host keeps the stock CPU sides");
        assert_eq!(pre_state_budget_mb(Some(OsStr::new("0")), true, Some(200_000)), 0, "the switch turns it off");
        assert_eq!(pre_state_budget_mb(Some(OsStr::new("2048")), false, Some(1)), 2048, "and sets its size anywhere");
        assert_eq!(
            pre_state_budget_mb(Some(OsStr::new("not a number")), true, Some(200_000)),
            0,
            "a value that is not a number is the stock CPU side"
        );
    }

    /// Stage S4.3: the new switch name wins over the old `VICTORY_MIRROR_FILE_*` alias, and the
    /// alias is still read when the new name is absent (one release).
    #[test]
    fn the_new_pre_state_file_switch_name_wins_over_the_old_alias() {
        use super::pre_state_file_switch;
        use std::ffi::OsString;
        assert_eq!(
            pre_state_file_switch(Some(OsString::from("2048")), Some(OsString::from("0"))),
            Some(OsString::from("2048"))
        );
        assert_eq!(pre_state_file_switch(None, Some(OsString::from("0"))), Some(OsString::from("0")));
        assert_eq!(pre_state_file_switch(None, None), None);
    }

    /// The handed-out bytes are `next` minus what the free list gave back, never negative.
    #[test]
    fn handed_out_is_what_the_allocator_gave_over_the_free_list() {
        use super::arena_occupancy;
        assert_eq!(arena_occupancy(1024, 600, &[(512, 100)]), (1024, 500));
        assert_eq!(arena_occupancy(1024, 600, &[]), (1024, 600));
        assert_eq!(arena_occupancy(1024, 0, &[(0, 64)]), (1024, 0));
        // Inconsistent state never wraps: the line would print a giant number otherwise.
        assert_eq!(arena_occupancy(1024, 100, &[(0, 200)]), (1024, 0));
    }
}

/// Marks the pre-state file sparse (`FSCTL_SET_SPARSE`): the arena's clusters then follow the
/// written pre-state pages, not the virtual reserve (measured without the flag: 6144 MB allocated against 995 MB
/// handed out, section 40). Filesystems without sparse support ignore it; the allocation line in
/// [`pre_state_line`] shows the result.
fn set_sparse(file: &std::fs::File) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::IO::DeviceIoControl;
    const FSCTL_SET_SPARSE: u32 = 0x0009_00C4;
    let mut returned = 0u32;
    // SAFETY: a plain ioctl on the file's handle, no buffers, its return ignored on purpose.
    unsafe {
        DeviceIoControl(
            file.as_raw_handle() as _,
            FSCTL_SET_SPARSE,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        );
    }
}

fn pre_state_arena_make(size: u64) -> Option<PreStateArena> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_DELETE_ON_CLOSE, FILE_SHARE_READ, FILE_SHARE_WRITE};
    use windows_sys::Win32::System::Memory::{CreateFileMappingW, PAGE_READWRITE};
    // History: the old names are one-release aliases; the dated removal boundary is on
    // [`pre_state_file_switch`].
    let dir = pre_state_file_switch(
        std::env::var_os("VICTORY_PRE_STATE_FILE_DIR"),
        std::env::var_os("VICTORY_MIRROR_FILE_DIR"),
    )
    .map_or_else(std::env::temp_dir, std::path::PathBuf::from);
    let path = dir.join(format!("victory-pre-state-{}.bin", std::process::id()));
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(&path)
        .ok()?;
    set_sparse(&file);
    file.set_len(size).ok()?;
    // SAFETY: a writable file of at least size bytes, kept open by the arena; the section is unnamed.
    let mapping: HANDLE = unsafe {
        CreateFileMappingW(file.as_raw_handle().cast(), std::ptr::null(), PAGE_READWRITE, (size >> 32) as u32, size as u32, std::ptr::null())
    };
    if mapping.is_null() {
        return None;
    }
    Some(PreStateArena { mapping, _file: file, size, next: 0, free: Vec::new() })
}

/// One pre-state allocation from the arena: its offset in the file and the view of it. None: not
/// asked for, or the arena is full or the view was refused (`PRE_STATE_FILE_REFUSED`); the caller
/// then makes the stock D3D12 CPU side.
fn pre_state_take(size: u64) -> Option<(u64, *mut u8)> {
    use windows_sys::Win32::System::Memory::{FILE_MAP_READ, FILE_MAP_WRITE, MapViewOfFile};
    let arena = pre_state_arena()?;
    let mut arena = arena.lock().unwrap_or_else(|e| e.into_inner());
    let size = size.max(1).next_multiple_of(PRE_STATE_PAGE);
    let at = if let Some(i) = arena.free.iter().position(|&(_, len)| len >= size) {
        let (start, len) = arena.free[i];
        if len == size {
            arena.free.swap_remove(i);
        } else {
            arena.free[i] = (start + size, len - size);
        }
        start
    } else if arena.next.saturating_add(size) <= arena.size {
        let at = arena.next;
        arena.next += size;
        at
    } else {
        PRE_STATE_FILE_REFUSED.fetch_add(1, Ordering::Relaxed);
        return None;
    };
    // SAFETY: inside the arena's file, at a 64 KiB-aligned offset, for size bytes.
    let view = unsafe { MapViewOfFile(arena.mapping, FILE_MAP_READ | FILE_MAP_WRITE, (at >> 32) as u32, at as u32, size as usize) };
    if view.Value.is_null() {
        PRE_STATE_FILE_REFUSED.fetch_add(1, Ordering::Relaxed);
        arena.free.push((at, size));
        return None;
    }
    PRE_STATE_FILE_BYTES.fetch_add(size, Ordering::Relaxed);
    Some((at, view.Value.cast()))
}

/// A pre-state allocation back to the arena.
fn pre_state_give(view: *mut u8, at: u64, size: u64) {
    use windows_sys::Win32::System::Memory::{MEMORY_MAPPED_VIEW_ADDRESS, UnmapViewOfFile};
    let size = size.max(1).next_multiple_of(PRE_STATE_PAGE);
    // SAFETY: the view of an arena allocation, given back once.
    unsafe { UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: view.cast() }) };
    PRE_STATE_FILE_BYTES.fetch_sub(size, Ordering::Relaxed);
    if let Some(arena) = pre_state_arena() {
        let mut arena = arena.lock().unwrap_or_else(|e| e.into_inner());
        arena.free.push((at, size));
    }
}

impl CardCpu {
    /// `VICTORY_CARD_CPU_HEAP`: a dense CPU side in private pages of ours, gated on
    /// `VICTORY_SEND_OWN` (and not the up-copy check). That is only the **two-sided by-address
    /// arena's dense CPU side** (`VICTORY_ARENA_ONE=0`, the documented A/B control path): the
    /// `own_sends()` coupling is from the send-from-the-CPU-side era. The shipping one-buffer
    /// path's pre-state is sparse pieces (or the lazy dense H4 fallback), so this switch never asks
    /// for a dense CPU side there - leave the gate as the control path's arm.
    fn private_enabled() -> bool {
        crate::asked_for!("VICTORY_CARD_CPU_HEAP") && crate::host::own_sends() && !crate::host::upcheck::on()
    }

    fn allocate(size: u64) -> Option<(Self, *mut u8)> {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
        if let Some((at, view)) = pre_state_take(size) {
            return Some((Self::File { view, at, size }, view));
        }
        if Self::private_enabled() {
            // SAFETY: fresh, zero-filled process pages owned until this CPU side drops.
            let data = unsafe { VirtualAlloc(std::ptr::null(), usize::try_from(size).ok()?, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
            if !data.is_null() {
                PRIVATE_CPU_BYTES.fetch_add(size, Ordering::Relaxed);
                return Some((Self::Private { address: data as usize, size }, data.cast()));
            }
        }
        let (buffer, data) = host()?.shared_buffer(size)?;
        PRE_STATE_SHARED_BYTES.fetch_add(size, Ordering::Relaxed);
        Some((Self::Shared(buffer, size), data))
    }

    fn shared(&self) -> Option<&ID3D12Resource> {
        match self {
            Self::Shared(buffer, _) => Some(buffer),
            Self::Private { .. } | Self::File { .. } => None,
        }
    }
}

impl Drop for CardCpu {
    fn drop(&mut self) {
        match self {
            Self::Private { address, size } => {
                use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
                // SAFETY: the base of this CPU side's VirtualAlloc reservation, released once.
                unsafe { VirtualFree(*address as *mut _, 0, MEM_RELEASE) };
                PRIVATE_CPU_BYTES.fetch_sub(*size, Ordering::Relaxed);
            }
            Self::Shared(_, size) => {
                PRE_STATE_SHARED_BYTES.fetch_sub(*size, Ordering::Relaxed);
            }
            Self::File { view, at, size } => pre_state_give(*view, *at, *size),
        }
    }
}

/// One dense CPU side for the lazy H4 fallback ([`Shadow::dense_fallback`]): [`CardCpu::allocate`],
/// or the test seam below, so a device-less test can drive the fallback deterministically.
fn dense_fallback_allocate(size: u64) -> Option<(CardCpu, *mut u8)> {
    #[cfg(test)]
    if fallback_seams().1 {
        return dense_pages_for_test(size);
    }
    CardCpu::allocate(size)
}

// A test's seam for the H4 fallback (`fallback_seams_for_test`): (refuse the sparse pieces,
// allocate the dense fallback in private pages). Thread-local, so a test that sets it cannot
// steer a copy another test's thread promotes.
#[cfg(test)]
thread_local! {
    static FALLBACK_SEAM: std::cell::Cell<(bool, bool)> = const { std::cell::Cell::new((false, false)) };
}

#[cfg(test)]
pub(crate) fn fallback_seams_for_test(refuse_pieces: bool, dense_pages: bool) {
    FALLBACK_SEAM.with(|seam| seam.set((refuse_pieces, dense_pages)));
}

#[cfg(test)]
fn fallback_seams() -> (bool, bool) {
    FALLBACK_SEAM.with(std::cell::Cell::get)
}

/// The fallback's storage in a test: private pages of ours, owned by the returned [`CardCpu`].
#[cfg(test)]
fn dense_pages_for_test(size: u64) -> Option<(CardCpu, *mut u8)> {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
    // SAFETY: fresh, zero-filled process pages owned by this fallback until it drops.
    let data = unsafe { VirtualAlloc(std::ptr::null(), usize::try_from(size).ok()?, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
    if data.is_null() {
        return None;
    }
    PRIVATE_CPU_BYTES.fetch_add(size, Ordering::Relaxed);
    Some((CardCpu::Private { address: data as usize, size }, data.cast()))
}

/// The pre-state store as the ledger reports it: the dense CPU sides that still live - the lazy
/// H4 stock fallbacks of promoted copies whose sparse pieces could not be made, and the two-sided
/// by-address arenas of `VICTORY_ARENA_ONE=0` - by where they live, the sparse pre-state pieces,
/// and the figures on the file-backed storage the design is about: the *virtual reserve* of the arena, the *handed-out* bytes and the file's
/// *allocation* on disk. The resident set is the system's page cache while the pages are only
/// written and read; this line is what the design can save.
pub(crate) fn pre_state_line() -> String {
    let offered = PRE_STATE_FILE_CAPACITY.load(Ordering::Relaxed);
    let (reserved, handed) = match pre_state_arena() {
        Some(arena) => {
            let arena = arena.lock().unwrap_or_else(|e| e.into_inner());
            arena_occupancy(arena.size, arena.next, &arena.free)
        }
        None => (offered, PRE_STATE_FILE_BYTES.load(Ordering::Relaxed)),
    };
    let allocated = pre_state_file_allocation();
    format!(
        "dense CPU sides alive (lazy H4 fallbacks and the two-sided by-address arenas): shared {} MB, private {} MB, file-backed {} MB of {} MB offered ({} MB handed out of {} MB reserved, file allocation {}; {} allocations refused the file); copies with no pre-state yet: {} copies {} MB, {} promoted ({} MB), {} fell back whole ({} MB)",
        PRE_STATE_SHARED_BYTES.load(Ordering::Relaxed) >> 20,
        PRIVATE_CPU_BYTES.load(Ordering::Relaxed) >> 20,
        PRE_STATE_FILE_BYTES.load(Ordering::Relaxed) >> 20,
        offered >> 20,
        handed >> 20,
        reserved >> 20,
        allocated.map_or_else(|| "not known".to_string(), |bytes| format!("{} MB", bytes >> 20)),
        PRE_STATE_FILE_REFUSED.load(Ordering::Relaxed),
        PRE_STATE_NONE_COPIES.load(Ordering::Relaxed),
        PRE_STATE_NONE_BYTES.load(Ordering::Relaxed) >> 20,
        PROMOTIONS.load(Ordering::Relaxed),
        PROMOTED_BYTES.load(Ordering::Relaxed) >> 20,
        PRE_STATE_FALLBACK[0].load(Ordering::Relaxed),
        PRE_STATE_FALLBACK[1].load(Ordering::Relaxed) >> 20,
    ) + &format!(
        "; pre-state pieces (VICTORY_PRE_STATE; the shipping holder): {} pieces {} MB in {} copies, {} misses",
        pre_state_stats()[0],
        pre_state_stats()[1] >> 20,
        pre_state_stats()[2],
        pre_state_stats()[3],
    ) + &if sparse_decl_check() {
        let d = sparse_decl_stats();
        format!(
            "; sparse declarations (VICTORY_SPARSE_DECL_CHECK): {} declaration passes, {} pieces already there, {} of them in an earlier flight's range, {} of those whose bytes were not title memory's ({} bytes), {} declarations under a flight's in-flight write",
            d[0], d[1], d[2], d[3], d[4], d[5]
        )
    } else {
        String::new()
    } + &if sparse_echo_stats_on() {
        // Printed even with every figure at zero: a run's report then says the check was armed.
        let e = sparse_echo_stats();
        format!(
            "; sparse pre-state fallbacks (VICTORY_SPARSE_ECHO_STATS): unsynchronized sparse writers: {} declaration fills while merging was locked, {} merges while a declaration fill was in progress; {} private pre-state pieces made",
            e[0], e[1], e[2]
        )
    } else {
        String::new()
    } + &if sparse_race_check() {
        // Printed even with every figure at zero: a run's report then says the witness was armed.
        sparse_race_line()
    } else {
        String::new()
    }
}

/// Bytes the arena's file has allocated on disk (an NTFS non-sparse file keeps its clusters whether
/// the pages are touched or not), for [`pre_state_line`]. None when the arena was never made or the
/// query fails.
fn pre_state_file_allocation() -> Option<u64> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{FILE_STANDARD_INFO, FileStandardInfo, GetFileInformationByHandleEx};
    let arena = pre_state_arena()?;
    let arena = arena.lock().unwrap_or_else(|e| e.into_inner());
    let mut info = FILE_STANDARD_INFO::default();
    // SAFETY: a handle the arena keeps open, and a struct of the class the call fills.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            arena._file.as_raw_handle() as _,
            FileStandardInfo,
            (&raw mut info).cast(),
            std::mem::size_of::<FILE_STANDARD_INFO>() as u32,
        )
    };
    (ok != 0).then_some(info.AllocationSize as u64)
}

/// (reserved, handed out) of the arena: its size, and what the allocator has given out - `next`
/// grown minus the byte ranges given back. The logical use the design would replace with the
/// declared pieces; the file's allocation is a separate number ([`pre_state_file_allocation`]).
fn arena_occupancy(size: u64, next: u64, free: &[(u64, u64)]) -> (u64, u64) {
    let free_sum: u64 = free.iter().map(|&(_, len)| len).sum();
    (size, next.saturating_sub(free_sum))
}


/// The read-only title buffers' class: one buffer in card memory the CPU maps, no CPU side, no
/// send, and (shaders cannot write it) no copy-back (`VICTORY_MAPPED_READONLY=1`; budget
/// `VICTORY_MAPPED_READONLY_MB`, 4096 MB by default).
///
/// Why: a buffer shaders only read is copied title -> CPU side -> card today, two host buffers and a
/// GPU copy after the CPU's. In card memory the CPU maps the refresh is one CPU copy into the
/// mapping and the card side is the buffer itself. The class is for resources the title made
/// without ALLOW_UNORDERED_ACCESS, which D3D12 keeps shaders from writing; the layer's own copies
/// into one still go through the stock snapshot path (counted in the ledger when they happen).
static MAPPED_READONLY_BYTES: AtomicU64 = AtomicU64::new(0);
static MAPPED_READONLY_REFUSED: AtomicU64 = AtomicU64::new(0);
static MAPPED_READONLY_WRITTEN: AtomicU64 = AtomicU64::new(0);

fn mapped_readonly_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // On by default: a buffer shaders only read is one host buffer in card memory the CPU maps,
    // instead of a CPU side, a send, and a copy-back class that never has anything to copy back.
    // `VICTORY_MAPPED_READONLY=0` turns it off; hosts whose card cannot take it are refused by
    // `mapped_readonly_for` and fall through to the stock copy.
    *ON.get_or_init(|| crate::toggled!("VICTORY_MAPPED_READONLY"))
}

fn mapped_readonly_most() -> u64 {
    static MOST: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MOST.get_or_init(|| {
        std::env::var("VICTORY_MAPPED_READONLY_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(4096) << 20
    })
}

fn mapped_readonly_for(size: u64) -> Option<(ID3D12Resource, *mut u8)> {
    let most = mapped_readonly_most();
    if most == 0 {
        return None;
    }
    let host = host()?;
    if let Some([budget, used, ..]) = host.video_memory()
        && used + size > budget / 10 * 8
    {
        return None;
    }
    if MAPPED_READONLY_BYTES.fetch_add(size, Ordering::Relaxed) + size > most {
        MAPPED_READONLY_BYTES.fetch_sub(size, Ordering::Relaxed);
        MAPPED_READONLY_REFUSED.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    let made = host.mapped_card_buffer(size, true);
    if made.is_none() {
        MAPPED_READONLY_BYTES.fetch_sub(size, Ordering::Relaxed);
        MAPPED_READONLY_REFUSED.fetch_add(1, Ordering::Relaxed);
    }
    made
}

/// The ledger's line for the mapped-card class (`VICTORY_MAPPED_BUFFERS`): copies, the bytes they
/// hold, the buffers the policy kept on the card copy path, and the writable share (whose copy-back
/// is the stock compare/merge).
pub(crate) fn mapped_card_line() -> Option<String> {
    if mapped_buffers() == 0 {
        return None;
    }
    Some(format!(
        "buffers in card memory the CPU maps: {} copies ({} MB, {} MB writable), {} MB kept on the card copy path",
        MAPPED_CARD_BUFFERS[0].load(Ordering::Relaxed),
        MAPPED_CARD_BUFFERS[1].load(Ordering::Relaxed) >> 20,
        MAPPED_CARD_BUFFERS[3].load(Ordering::Relaxed) >> 20,
        MAPPED_CARD_BUFFERS[2].load(Ordering::Relaxed) >> 20,
    ))
}

/// The ledger's line for the read-only mapped class.
pub(crate) fn mapped_readonly_line() -> String {
    format!(
        "read-only buffers mapped in card memory: {} MB of {} MB offered ({} refused the card), {} MB the layer itself declared written",
        MAPPED_READONLY_BYTES.load(Ordering::Relaxed) >> 20,
        mapped_readonly_most() >> 20,
        MAPPED_READONLY_REFUSED.load(Ordering::Relaxed),
        MAPPED_READONLY_WRITTEN.load(Ordering::Relaxed) >> 20,
    )
}

/// Live bytes and copies of the copies in the card's memory that have no pre-state yet, and the
/// holders installed since the start (`PROMOTIONS`/`PROMOTED_BYTES`): every promotion moves a copy
/// out of the no-pre-state figures, whether it got the sparse pieces or the lazy dense fallback.
pub(crate) static PRE_STATE_NONE_BYTES: AtomicU64 = AtomicU64::new(0);
static PRE_STATE_NONE_COPIES: AtomicU64 = AtomicU64::new(0);
static PROMOTIONS: AtomicU64 = AtomicU64::new(0);
static PROMOTED_BYTES: AtomicU64 = AtomicU64::new(0);

/// Those figures, for the memory report: copies and bytes that have no pre-state yet (alive), and
/// the holders installed since the start: how many and their bytes.
pub(crate) fn pre_state_none_stats() -> [u64; 4] {
    [
        PRE_STATE_NONE_COPIES.load(Ordering::Relaxed),
        PRE_STATE_NONE_BYTES.load(Ordering::Relaxed),
        PROMOTIONS.load(Ordering::Relaxed),
        PROMOTED_BYTES.load(Ordering::Relaxed),
    ]
}

/// Whether a promoted copy keeps its pre-state as sparse 64 KiB pieces (the shipping holder since
/// stage S4.2) instead of taking the lazy dense stock fallback. Read when the first shader write is
/// declared, so it takes a fresh start.
///
/// **Shipping shape: sparse, in a title build and under test alike.** S4.2 deleted the eager dense
/// mirror from the carded-copy path (design section 155), so this is the holder a carded copy gets;
/// `VICTORY_PRE_STATE=full|dense|0` still names the dense fallback explicitly, a review/test arm,
/// and that allocation is lazy too - it happens at the first declaration, never at the copy.
static PRE_STATE_SPARSE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

fn pre_state_sparse() -> bool {
    // The test-shape change of S4.2: no `cfg!(test)` dense default any more, the suite pins the
    // shipping shape. A test that needs the dense holder forces it per copy, or runs the whole
    // binary with VICTORY_PRE_STATE=full as a review arm.
    *PRE_STATE_SPARSE.get_or_init(|| pre_state_sparse_choice(std::env::var("VICTORY_PRE_STATE").ok().as_deref(), true))
}

/// The switch's decision from what `VICTORY_PRE_STATE` holds, with `sparse_when_unset` choosing the
/// unset default (always `true` now: the shipping shape). `full`, `dense` and `0` opt out.
fn pre_state_sparse_choice(asked: Option<&str>, sparse_when_unset: bool) -> bool {
    match asked.map(str::trim) {
        None | Some("") => sparse_when_unset,
        Some(v) => !(v.eq_ignore_ascii_case("full") || v.eq_ignore_ascii_case("dense") || v == "0"),
    }
}

#[cfg(test)]
mod pre_state_switch_tests {
    use super::pre_state_sparse_choice;

    /// S4.2: the shipping shape is the sparse holder, with `full`, `dense` and `0` as the explicit
    /// opt-out to the dense fallback. The unset default is the same in a title build and under test
    /// now, so the suite pins the shape a run has.
    #[test]
    fn the_pre_state_default_is_sparse_with_full_and_dense_as_opt_outs() {
        assert!(pre_state_sparse_choice(None, true), "the shipping default is sparse");
        for ask in ["sparse", " sparse ", "SPARSE"] {
            assert!(pre_state_sparse_choice(Some(ask), true), "{ask}");
        }
        for ask in ["full", " dense ", "DENSE", "0"] {
            assert!(!pre_state_sparse_choice(Some(ask), true), "{ask}");
        }
    }
}

/// A test takes the sparse holder (the shipping shape; the switch is read once per process).
#[cfg(test)]
pub(crate) fn sparse_pre_state_for_test() {
    let _ = PRE_STATE_SPARSE.set(true);
}

/// Whether the by-address arenas keep one host-visible buffer per arena
/// (`VICTORY_ARENA_ONE`): on by default since the stage-S4.1 A/B (design section 155: two-sided
/// control 0/2 removals and one-buffer 0/2 in the same window, one-buffer arena in the mapped
/// class, the arena report line's look/bring-up figures not pathological); `VICTORY_ARENA_ONE=0`
/// keeps the two-sided path (house style, as `toggled!`). Read once, at the first arena.
static ARENA_ONE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

pub(crate) fn arena_one() -> bool {
    *ARENA_ONE.get_or_init(|| arena_one_switch(std::env::var("VICTORY_ARENA_ONE").ok().as_deref()))
}

/// The switch's decision from what `VICTORY_ARENA_ONE` holds: on unless it is exactly `0`, the
/// house `toggled!` style (unset and every other value are on; the A/B ran on `=1` before the
/// default flipped). Pure, for testing.
fn arena_one_switch(asked: Option<&str>) -> bool {
    asked.is_none_or(|v| v.trim() != "0")
}

/// Where a one-buffer arena's one buffer lives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ArenaOne {
    /// The card's own memory the CPU maps (a `GPU_UPLOAD` heap): the BAR and room allow it.
    Mapped,
    /// The PC's shared memory: what shaders read over the bus, and what the CPU writes.
    Shared,
}

/// Which one buffer an arena takes ([ArenaOne]) from what the host offers: the mapped VRAM class
/// only when the device supports GPU upload heaps, the card's budget has the room, and
/// [`ARENA_CARD_BYTES`] has the room for it; the PC's shared memory otherwise. Pure, for testing.
fn arena_one_where(mapped_supported: bool, room: bool, under_cap: bool) -> ArenaOne {
    if mapped_supported && room && under_cap {
        ArenaOne::Mapped
    } else {
        ArenaOne::Shared
    }
}

#[cfg(test)]
mod arena_one_switch_tests {
    use super::{ArenaOne, arena_one_switch, arena_one_where, mapped_card_wanted};

    /// The S4.1 switch is on by default: unset and every value but exactly `0` take the one
    /// buffer; `0` keeps the two-sided path (the A/B control).
    #[test]
    fn the_arena_one_switch_is_on_unless_zero() {
        for on in [None, Some(""), Some("1"), Some(" 1 "), Some("true"), Some("on"), Some("yes"), Some("2")] {
            assert!(arena_one_switch(on), "{on:?} takes the one buffer");
        }
        for off in [Some("0"), Some(" 0 ")] {
            assert!(!arena_one_switch(off), "{off:?} keeps the two-sided path");
        }
    }

    /// The one buffer is the card's mapped memory only when the BAR, the card's room and the
    /// arena budget all allow it; every other case takes the PC's shared memory.
    #[test]
    fn the_one_buffer_is_mapped_only_when_the_bar_the_room_and_the_cap_allow() {
        assert_eq!(arena_one_where(true, true, true), ArenaOne::Mapped);
        assert_eq!(arena_one_where(false, true, true), ArenaOne::Shared, "no GPU upload heaps");
        assert_eq!(arena_one_where(true, false, true), ArenaOne::Shared, "no room on the card");
        assert_eq!(arena_one_where(true, true, false), ArenaOne::Shared, "the arena budget is full");
    }

    #[test]
    fn the_mapped_class_takes_read_only_buffers_at_mode_one_and_writable_only_at_mode_two() {
        assert!(!mapped_card_wanted(0, false) && !mapped_card_wanted(0, true), "off: both stay on the card copy path");
        assert!(mapped_card_wanted(1, false), "mode 1: read-only buffers are mapped");
        assert!(!mapped_card_wanted(1, true), "mode 1: writable buffers keep the card copy path");
        assert!(mapped_card_wanted(2, false) && mapped_card_wanted(2, true), "mode 2: both classes");
    }
}

/// What a new copy's host side is ([buffer_sides]).
enum Sides {
    /// The card's own buffer only: shaders see the copy there, and the CPU's side is the
    /// pre-state, made at the copy's first declared shader write (or never).
    Card(ID3D12Resource),
    /// One host buffer in the PC's memory, which the GPU reads over the bus: a copy whose card
    /// side was refused or not wanted.
    One(ID3D12Resource, *mut u8),
}

/// The host sides of a new copy in the card's memory (stage S4.2): one buffer - the card's own
/// when the policy allows it (plus a [`Card`], and no CPU side: the pre-state is made lazily at
/// the first declared shader write), else one system-memory buffer which is both sides. The eager
/// dense CPU mirror is gone from this path; only a promoted copy whose sparse pieces could not be
/// made gets a dense fallback, at that moment ([`Shadow::promote`]).
fn buffer_sides(size: u64, make_card: fn(u64) -> Option<ID3D12Resource>) -> Option<Sides> {
    let host = host()?;
    if let Some(gpu) = make_card(size) {
        return Some(Sides::Card(gpu));
    }
    let (buffer, data) = host.shared_buffer(size)?;
    Some(Sides::One(buffer, data))
}

/// A title buffer's copy in the card's memory the CPU maps (`VICTORY_MAPPED_BUFFERS`, the Mapped
/// class): one host buffer (`Host::mapped_card_buffer`: GPU_UPLOAD, CPU-mapped, shader read and -
/// with `writable` - write), with no Card for a read-only copy (its refresh writes the mapping and
/// nothing can write it back) and the stock `Card` for a writable one, whose pre-state, compare,
/// fetch and merge are the existing machinery. The whole copy is uploaded once through the mapping
/// at creation, so bytes the title never rewrites since the copy was made are right from the first
/// ask. `None` leaves the caller to the card copy path (the switch off does).
fn mapped_card_copy(start: u64, len: u64, size: u64, writable: bool) -> Option<Arc<Shadow>> {
    if !mapped_card_wanted(mapped_buffers(), writable) {
        return None;
    }
    let Some(host) = host() else {
        MAPPED_CARD_BUFFERS[2].fetch_add(size, Ordering::Relaxed);
        return None;
    };
    if !host.mapped_card_memory() {
        MAPPED_CARD_BUFFERS[2].fetch_add(size, Ordering::Relaxed);
        return None;
    }
    let most = card_limits().1;
    if !reserve_card_copy_bytes(&CARD_BYTES[0], size, most) {
        MAPPED_CARD_BUFFERS[2].fetch_add(size, Ordering::Relaxed);
        return None;
    }
    let Some((buffer, data)) = host.mapped_card_buffer(size, writable) else {
        CARD_BYTES[0].fetch_sub(size, Ordering::Relaxed);
        MAPPED_CARD_BUFFERS[2].fetch_add(size, Ordering::Relaxed);
        return None;
    };
    crate::host::name(&buffer, || {
        format!("title buffer {start:#x}+{len:#x} in card memory the CPU maps")
    });
    tracing::info!(
        start = format_args!("{start:#x}"),
        len,
        writable,
        "a title buffer's host copy is card memory the CPU maps: the refresh writes the mapping, no send list is made"
    );
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() };
    // A read-only copy's CPU side is the mapping itself (its refresh writes it there); a writable one
    // has no CPU side pointer - the pre-state is its reference, and the mapping is written by the
    // refresh's mapped-card branch.
    let mut shadow = Shadow::new(buffer, if writable { std::ptr::null_mut() } else { data }, gpu, start, len);
    shadow.mapped = true;
    shadow.mapped_card = Some(MappedCard { data, bytes: size });
    if writable {
        PRE_STATE_NONE_BYTES.fetch_add(size, Ordering::Relaxed);
        PRE_STATE_NONE_COPIES.fetch_add(1, Ordering::Relaxed);
        shadow.card = Some(Card {
            dense_side: std::sync::OnceLock::new(),
            before: std::sync::OnceLock::new(),
            before_lock: Mutex::new(()),
            dirty: Mutex::default(),
            sent: Mutex::default(),
            touched: Default::default(),
            me: std::sync::OnceLock::new(),
            size,
            arena: Arena::No,
        });
    }
    // The whole copy once: the first refresh only covers what is asked for, and a shader may read
    // bytes the title has not rewritten since the copy was made.
    // SAFETY: inside the mapping (the copy's `len` bytes) and title memory is read fault-safe.
    unsafe { crate::host::copy_mapped(data, start as *const u8, len as usize, false) };
    read_site(READ_SITE_COPY, len as usize);
    MAPPED_CARD_BUFFERS[0].fetch_add(1, Ordering::Relaxed);
    MAPPED_CARD_BUFFERS[1].fetch_add(len, Ordering::Relaxed);
    if writable {
        MAPPED_CARD_BUFFERS[3].fetch_add(len, Ordering::Relaxed);
    }
    let shadow = Arc::new(shadow);
    if shadow.card.is_some() {
        carded(&shadow);
        crate::host::upcheck::check_overlap(&shadow);
    }
    Some(shadow)
}

/// The sparse pre-state's figures are process-wide: the test modules that assert on them - and on
/// the H4 fallback counters - hold this for their whole test, so a sparse holder another test makes
/// meanwhile cannot blur the deltas.
#[cfg(test)]
pub(crate) static SPARSE_SERIAL: Mutex<()> = Mutex::new(());

/// Stats for the sparse pre-state: pieces alive, their bytes, and copies holding one.
static PRE_PIECES: AtomicU64 = AtomicU64::new(0);
static PRE_PIECE_BYTES: AtomicU64 = AtomicU64::new(0);
static PRE_SPARSE_COPIES: AtomicU64 = AtomicU64::new(0);
/// Pieces a fetch asked the pre-state for and it did not have: the merge leaves the title's bytes
/// (never takes) and counts it. With the sparse holder every declared piece must exist, so a
/// non-zero figure is a defect to report, not a normal path.
static PRE_STATE_MISSES: AtomicU64 = AtomicU64::new(0);

/// The merge asked the pre-state for bytes it does not have: count it, say it a few times, and
/// leave the title's bytes (the fetched bytes are never taken without a reference). The sparse
/// holder creates a piece when a write to it is declared, so a miss is a defect to report, not a
/// normal path.
fn note_pre_state_miss(shadow: &Shadow, at: usize, n: usize, which: &str) {
    PRE_STATE_MISSES.fetch_add(1, Ordering::Relaxed);
    static SAID: AtomicU64 = AtomicU64::new(0);
    let said = SAID.fetch_add(1, Ordering::Relaxed) + 1;
    if said <= 8 || said.is_power_of_two() {
        tracing::warn!(
            copy = shadow.id,
            at,
            n,
            which,
            "the pre-state has no bytes for a fetched piece: the title's bytes stay"
        );
    }
}

/// Declarations over flights in the air (`VICTORY_SPARSE_DECL_CHECK=1`; design section 148): a
/// sparse copy's declaration used to fill its pieces from title memory even for ranges an earlier
/// flight had declared and not landed, replacing that flight's merge reference with the title's
/// bytes. The counters say whether the path is walked: declaration passes seen, pieces a declaration
/// covered that the holder already had, of those the pieces that lie in an **earlier** flight's
/// range (the relay's per-range flight counts unioned with `pending` minus this declaration), the
/// pieces whose bytes differed from title memory (the reference the old refill replaced), the bytes
/// that differed, and declarations whose range lies under a flight's in-flight write (its own or an
/// earlier one's: where the pre-fix refill ran at all).
static DECL_CHECK: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// Whether the declaration-over-flight counts are taken, and their pieces compared with title
/// memory (`VICTORY_SPARSE_DECL_CHECK=1`; off by default: the comparison is not free).
fn sparse_decl_check() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    #[cfg(test)]
    if DECL_CHECK_FOR_TEST.load(Ordering::Relaxed) {
        return true;
    }
    *ON.get_or_init(|| std::env::var_os("VICTORY_SPARSE_DECL_CHECK").is_some_and(|v| v == "1"))
}

/// A test takes the counts without an environment (the switch is read once, and tests run in
/// parallel: the counters are deltas, so another test's figures cannot pass a test that takes none).
#[cfg(test)]
static DECL_CHECK_FOR_TEST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a declaration refills the pieces the holder already had from title memory
/// (`VICTORY_SPARSE_DECL_REFILL=1`): the behavior before design section 148, kept as the control arm
/// for its A/B. Off by default: that fill replaces the merge reference of a flight in the air.
fn sparse_decl_refill() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_SPARSE_DECL_REFILL").is_some_and(|v| v == "1"))
}

#[cfg(test)]
pub(crate) fn sparse_decl_check_for_test(on: bool) {
    DECL_CHECK_FOR_TEST.store(on, Ordering::Relaxed);
}

/// The declaration-over-flight counts, for the memory line and the tests.
pub(crate) fn sparse_decl_stats() -> [u64; 6] {
    [
        DECL_CHECK[0].load(Ordering::Relaxed),
        DECL_CHECK[1].load(Ordering::Relaxed),
        DECL_CHECK[2].load(Ordering::Relaxed),
        DECL_CHECK[3].load(Ordering::Relaxed),
        DECL_CHECK[4].load(Ordering::Relaxed),
        DECL_CHECK[5].load(Ordering::Relaxed),
    ]
}

/// The class's figures for one line: holders installed, their bytes, copies still with no pre-state
/// yet, their bytes.
pub(crate) fn promotion_stats() -> [u64; 4] {
    [
        PROMOTIONS.load(Ordering::Relaxed),
        PROMOTED_BYTES.load(Ordering::Relaxed),
        PRE_STATE_NONE_COPIES.load(Ordering::Relaxed),
        PRE_STATE_NONE_BYTES.load(Ordering::Relaxed),
    ]
}

/// The sparse holder's figures: pieces alive, their bytes, copies holding one, misses.
pub(crate) fn pre_state_stats() -> [u64; 4] {
    [
        PRE_PIECES.load(Ordering::Relaxed),
        PRE_PIECE_BYTES.load(Ordering::Relaxed),
        PRE_SPARSE_COPIES.load(Ordering::Relaxed),
        PRE_STATE_MISSES.load(Ordering::Relaxed),
    ]
}

/// The copies whose pre-state fell back whole to the lazy dense holder since the start, and their
/// bytes (the H4 rule's figure, the pre-state line's "fell back whole").
pub(crate) fn pre_state_fallback_stats() -> [u64; 2] {
    [PRE_STATE_FALLBACK[0].load(Ordering::Relaxed), PRE_STATE_FALLBACK[1].load(Ordering::Relaxed)]
}

/// One 64 KiB piece of a sparse pre-state: a view of the pre-state arena's file (section 11/18), and
/// in a test process, where the arena is not made, private pages of ours.
struct PrePiece {
    at: u64,
    view: *mut u8,
    bytes: usize,
    private: bool,
    /// The sparse race witness's generation of the piece's bytes: writer tag in the top byte and a
    /// process-wide sequence below it ([`next_gen`]); 0 means never stamped. Only ever written or
    /// read with `VICTORY_SPARSE_RACE_CHECK=1` ([`Sparse::stamp`]).
    generation: AtomicU64,
}

// SAFETY: the mapping belongs to this piece; every use is under its Sparse's Mutex, and the
// merge's own locking keeps read and write ranges apart.
unsafe impl Send for PrePiece {}

impl PrePiece {
    fn new() -> Option<PrePiece> {
        // The test seam for the H4 fallback: a test forces the pieces to be refused so
        // `Shadow::promote` takes the lazy dense path deterministically (`fallback_seams_for_test`).
        #[cfg(test)]
        if fallback_seams().0 {
            return None;
        }
        // Views of the pre-state arena's file by default; a piece the arena refuses (full, file
        // refused, no commit) falls back to private pages of ours below.
        if let Some((at, view)) = pre_state_take(PIECE as u64) {
            PRE_PIECES.fetch_add(1, Ordering::Relaxed);
            PRE_PIECE_BYTES.fetch_add(PIECE as u64, Ordering::Relaxed);
            return Some(PrePiece { at, view, bytes: PIECE, private: false, generation: AtomicU64::new(0) });
        }
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
            // SAFETY: fresh, zero-filled process pages owned by this piece until it drops.
            let view = unsafe { VirtualAlloc(std::ptr::null(), PIECE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) }.cast::<u8>();
            if !view.is_null() {
                PRE_PIECES.fetch_add(1, Ordering::Relaxed);
                PRE_PIECE_BYTES.fetch_add(PIECE as u64, Ordering::Relaxed);
                // A private piece: the arena refused this one. Counted so the memory line says how
                // much of the sparse holder is not file-backed ([`SPARSE_ECHO`]'s last figure).
                SPARSE_ECHO[2].fetch_add(1, Ordering::Relaxed);
                return Some(PrePiece { at: 0, view, bytes: PIECE, private: true, generation: AtomicU64::new(0) });
            }
        }
        None
    }
}

impl Drop for PrePiece {
    fn drop(&mut self) {
        PRE_PIECES.fetch_sub(1, Ordering::Relaxed);
        PRE_PIECE_BYTES.fetch_sub(self.bytes as u64, Ordering::Relaxed);
        if self.private {
            #[cfg(windows)]
            {
                use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
                // SAFETY: base of this piece's VirtualAlloc reservation, released once.
                unsafe { VirtualFree(self.view.cast(), 0, MEM_RELEASE) };
            }
            return;
        }
        pre_state_give(self.view, self.at, PIECE as u64);
    }
}

/// Time the sparse holder's operations cost, for the preparing time the sparse pre-state was
/// measured to add (design section 70): (calls, microseconds) for bytes/bytes_mut and the
/// refresh's fill from title memory - the busy wait-free dense holder has none of this.
pub(crate) static SPARSE_TIME: [std::sync::atomic::AtomicU64; 4] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 4];

/// Adds one sparse operation's time to [`SPARSE_TIME`].
fn sparse_took(slot: usize, began: std::time::Instant) {
    SPARSE_TIME[slot].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    SPARSE_TIME[slot + 1].fetch_add(began.elapsed().as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
}


/// The writer tags of the sparse race witness's per-piece generation stamp ([`Sparse::stamp`]): the
/// top byte of a stamp names the path that last wrote the piece's bytes, the low 56 bits are a
/// process-wide sequence, and 0 means the piece was never stamped. A writer stamps after it writes
/// the bytes, so a reader that reads the stamp before and after its own read or merge sees a writer
/// that stamped it meanwhile.
const W_DECL: u64 = 1;
const W_REFRESH: u64 = 2;
const W_WRITE: u64 = 3;
// (4 was the send-reference fill's `W_FILL`, removed with the S4.3 residual cleanup; 5 was the
// landing echo's writer tag, `W_TAKE_LANDED`, removed with the echo's read site in stage S4.3 -
// the tags only need to differ, so the gaps stay.)
const W_CARD_MERGE: u64 = 6;
const W_RELAY: u64 = 7;
const W_LAND_CARD: u64 = 8;
const W_UNDER: u64 = 9;

/// The low bits of a generation ([`next_gen`]): a process-wide sequence of stamps.
const GEN_SEQ_MASK: u64 = (1 << 56) - 1;

/// The last sequence handed out to a stamp: any stamp with a higher sequence was made after the
/// reader that saw this value began (the declaration fill's "after a newer declaration" test).
static GEN_SEQ: AtomicU64 = AtomicU64::new(0);

/// The generation of a piece a writer stamps next: `writer` in the top byte, a fresh sequence below
/// it (never 0).
fn next_gen(writer: u64) -> u64 {
    ((writer & 0xff) << 56) | ((GEN_SEQ.fetch_add(1, Ordering::Relaxed) + 1) & GEN_SEQ_MASK)
}

/// The writer tag and the sequence a generation packs.
fn gen_writer(generation: u64) -> u64 {
    generation >> 56
}
fn gen_seq(generation: u64) -> u64 {
    generation & GEN_SEQ_MASK
}

/// The sparse holder: only the 64 KiB pieces a copy ever declares shader-written
/// (docs/research/pre-state-and-one-buffer.md H2; docs/pc-native-memory.md section 45). The
/// merge's fetched piece is exactly one piece, so `bytes_mut` of a piece is contiguous.
struct Sparse {
    /// The copy's title address of offset 0: pieces are cut at 64 KiB of title memory, as the
    /// compare cuts them.
    start: u64,
    len: usize,
    pieces: Mutex<BTreeMap<usize, PrePiece>>,
}

impl Drop for Sparse {
    fn drop(&mut self) {
        PRE_SPARSE_COPIES.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Sparse {
    fn new(start: u64, len: usize) -> Sparse {
        PRE_SPARSE_COPIES.fetch_add(1, Ordering::Relaxed);
        Sparse { start, len, pieces: Mutex::new(BTreeMap::new()) }
    }

    /// The offsets of piece `index` of this copy.
    fn span(&self, index: usize) -> (usize, usize) {
        piece_at(self.start as usize, self.len, index)
    }

    /// The piece that holds offset `at`.
    fn index(&self, at: usize) -> usize {
        pieces_of(self.start as usize, at, at + 1).start
    }

    /// The race witness's stamp of the piece holding `at`: None when the piece does not exist or was
    /// never stamped. Read under the pieces' mutex, so the answer is a piece that exists now.
    fn stamp_of(&self, at: usize) -> Option<u64> {
        let index = self.index(at);
        let pieces = self.pieces.lock().unwrap_or_else(|e| e.into_inner());
        let generation = pieces.get(&index)?.generation.load(Ordering::Acquire);
        (generation != 0).then_some(generation)
    }

    /// Stamps every existing piece holding `[at, at + n)` with a fresh generation of `writer`'s,
    /// after the caller wrote the bytes ([`next_gen`]). Returns the generation.
    fn stamp(&self, at: usize, n: usize, writer: u64) -> u64 {
        let generation = next_gen(writer);
        if n == 0 {
            return generation;
        }
        let (first, last) = (self.index(at), self.index(at + n - 1));
        let pieces = self.pieces.lock().unwrap_or_else(|e| e.into_inner());
        for index in first..=last {
            if let Some(piece) = pieces.get(&index) {
                piece.generation.store(generation, Ordering::Release);
            }
        }
        generation
    }

    /// Whether the piece holding `at` exists (the holder has bytes there).
    fn has(&self, at: usize) -> bool {
        let index = self.index(at);
        self.pieces.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&index)
    }

    /// Makes every piece holding `[at, at + n)` exist. False when the arena refused one.
    fn ensure(&self, at: usize, n: usize) -> bool {
        if n == 0 {
            return true;
        }
        let (first, last) = (self.index(at), self.index(at + n - 1));
        let mut pieces = self.pieces.lock().unwrap_or_else(|e| e.into_inner());
        for index in first..=last {
            if let std::collections::btree_map::Entry::Vacant(place) = pieces.entry(index) {
                match PrePiece::new() {
                    Some(piece) => {
                        place.insert(piece);
                    }
                    None => return false,
                }
            }
        }
        true
    }

    fn bytes_mut(&self, at: usize, n: usize) -> Option<&mut [u8]> {
        let index = self.index(at);
        let (lo, hi) = self.span(index);
        if at < lo || at.saturating_add(n) > hi {
            return None;
        }
        let mut pieces = self.pieces.lock().unwrap_or_else(|e| e.into_inner());
        let piece = pieces.get_mut(&index)?;
        // SAFETY: inside the piece's mapping (`at - lo + n <= piece bytes`, the piece's span checked
        // above), and the caller's locks keep what else writes it out.
        Some(unsafe { std::slice::from_raw_parts_mut(piece.view.add(at - lo), n) })
    }

    fn bytes(&self, at: usize, n: usize) -> Option<&[u8]> {
        let began = std::time::Instant::now();
        let index = self.index(at);
        let (lo, hi) = self.span(index);
        if at < lo || at.saturating_add(n) > hi {
            return None;
        }
        let pieces = self.pieces.lock().unwrap_or_else(|e| e.into_inner());
        let piece = pieces.get(&index)?;
        sparse_took(0, began);
        // SAFETY: inside the piece's mapping, as above.
        Some(unsafe { std::slice::from_raw_parts(piece.view.add(at - lo).cast_const(), n) })
    }

    fn ptr(&self, at: usize) -> Option<*mut u8> {
        let index = self.index(at);
        let (lo, _) = self.span(index);
        let pieces = self.pieces.lock().unwrap_or_else(|e| e.into_inner());
        let piece = pieces.get(&index)?;
        // SAFETY: inside the piece's mapping.
        Some(unsafe { piece.view.add(at - lo) })
    }

    /// Puts `bytes` at `at`, making its pieces if they are not there.
    fn write(&self, at: usize, bytes: &[u8]) -> bool {
        let mut done = 0;
        while done < bytes.len() {
            let index = self.index(at + done);
            let (lo, hi) = self.span(index);
            let n = (hi - (at + done)).min(bytes.len() - done);
            if !self.ensure(at + done, n) {
                return false;
            }
            let mut pieces = self.pieces.lock().unwrap_or_else(|e| e.into_inner());
            let Some(piece) = pieces.get_mut(&index) else {
                return false;
            };
            // SAFETY: the destination is inside this piece's mapping; the source has `n` bytes.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr().add(done), piece.view.add(at + done - lo), n) };
            done += n;
        }
        // (The race witness's stamp of this write is taken by the caller, `Shadow::placed_copy`,
        // after it has read the piece's generation: a writer must not count its own stamp.)
        true
    }

    /// Fills the existing pieces of `[at, at + n)` from title memory at the copy's own addresses:
    /// the refresh's copy of title bytes into the pieces (design section 71). (The race witness's
    /// stamp of this write, `W_REFRESH`, is taken by the caller [`Shadow::copy`] after it has read
    /// the piece's generation, so the witness never counts the refresh's own write.)
    fn fill_from_title(&self, at: usize, n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        let began = std::time::Instant::now();
        let (first, last) = (self.index(at), self.index(at + n - 1));
        let mut pieces = self.pieces.lock().unwrap_or_else(|e| e.into_inner());
        let mut copied = 0;
        for index in first..=last {
            let (lo, hi) = self.span(index);
            let (from, end) = (at.max(lo), (at + n).min(hi));
            if from >= end {
                continue;
            }
            let Some(piece) = pieces.get_mut(&index) else {
                continue;
            };
            // SAFETY: inside the piece's mapping, and title memory is read fault-safe.
            unsafe {
                crate::host::copy_mapped(piece.view.add(from - lo), (self.start as usize + from) as *const u8, end - from, false)
            };
            copied += end - from;
        }
        sparse_took(2, began);
        copied
    }
    /// The existing pieces' copy offsets, for the up-copy check's sparse adapter (design section 78).
    fn spans(&self) -> Vec<(usize, usize)> {
        let pieces = self.pieces.lock().unwrap_or_else(|e| e.into_inner());
        pieces.keys().map(|&index| self.span(index)).collect()
    }
    fn clear(&self) {
        self.pieces.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Where a carded copy keeps the bytes the merge compares a fetched card byte against: the state
/// the copy sent, which the card's side held when the flight's shaders started
/// (docs/pc-native-memory.md section 21). Two holders: dense - the whole copy in the lazy H4
/// fallback's storage (`Card::dense_side`; `Shadow::data` has no pointer for a carded copy) - or
/// sparse, only the 64 KiB pieces the copy's shaders were ever declared to write (the shipping
/// holder, docs section 45). One holder at a time; a copy with neither has no pre-state yet (a copy
/// in the card's memory before its first declared shader write, or one that never declares).
struct PreState {
    /// The dense reference: `len` bytes of ours; null while a copy has no dense side.
    dense: std::sync::atomic::AtomicPtr<u8>,
    /// The sparse holder, once a copy is given one. Never both with a non-null dense pointer.
    sparse: std::sync::OnceLock<Sparse>,
    len: usize,
}

impl PreState {
    fn dense(dense: *mut u8, len: u64) -> PreState {
        PreState {
            dense: std::sync::atomic::AtomicPtr::new(dense),
            sparse: std::sync::OnceLock::new(),
            len: usize::try_from(len).unwrap_or(usize::MAX),
        }
    }

    /// The dense storage's first byte: the whole copy's reference; null while there is none or
    /// while the sparse holder is the one.
    fn base(&self) -> *mut u8 {
        self.dense.load(Ordering::Acquire)
    }

    /// Whether the dense holder has a store (a promoted copy's lazy H4 fallback, or a two-sided
    /// by-address arena's CPU side).
    fn has_dense(&self) -> bool {
        !self.base().is_null()
    }

    /// Whether the copy has no CPU side yet (neither dense nor sparse).
    fn is_none(&self) -> bool {
        self.base().is_null() && self.sparse.get().is_none()
    }

    /// Whether the holder has bytes at offset `at` now: the dense side, or the sparse piece.
    fn has_bytes(&self, at: usize) -> bool {
        if !self.base().is_null() {
            return true;
        }
        self.sparse.get().is_some_and(|sparse| sparse.has(at))
    }

    /// Whether the sparse holder is the one.
    fn is_sparse(&self) -> bool {
        self.base().is_null() && self.sparse.get().is_some()
    }

    /// The race witness's generation of the sparse piece holding offset `at` ([`Sparse::stamp_of`]):
    /// None for a dense holder, which has no pieces to stamp - so the witness's counters only fire
    /// for the sparse holder - or for a piece that was never stamped.
    fn stamp_of(&self, at: usize) -> Option<u64> {
        if !self.base().is_null() {
            return None;
        }
        self.sparse.get().and_then(|sparse| sparse.stamp_of(at))
    }

    /// Stamps the sparse pieces holding `[at, at + n)` with a fresh generation of `writer`'s
    /// ([`Sparse::stamp`]): None for a dense holder.
    fn stamp(&self, at: usize, n: usize, writer: u64) -> Option<u64> {
        if !self.base().is_null() {
            return None;
        }
        self.sparse.get().map(|sparse| sparse.stamp(at, n, writer))
    }

    /// The sparse holder's existing piece spans (copy offsets), for the up-copy check's sparse
    /// adapter (design section 78). None for a copy whose holder is the dense fallback: its
    /// bytes are the whole copy and the adapter reads them through [`PreState::bytes`].
    fn sparse_pieces(&self) -> Option<Vec<(usize, usize)>> {
        if self.has_dense() {
            return None;
        }
        self.sparse.get().map(|sparse| sparse.spans())
    }
    /// Publishes the dense store a promoted copy was given: its bytes are in place before this.
    /// (Only the tests install a dense holder directly since S4.2; the runtime path is
    /// [`Shadow::dense_fallback`], through `demote_to_dense`.)
    #[cfg(test)]
    fn set(&self, dense: *mut u8) {
        self.dense.store(dense, Ordering::Release);
    }

    /// Installs the sparse holder for a copy of `len` bytes starting at title address `start`.
    /// False if the copy already has a dense side (one holder at a time).
    fn install_sparse(&self, start: u64) -> bool {
        if !self.base().is_null() {
            return false;
        }
        self.sparse.set(Sparse::new(start, self.len)).is_ok()
    }

    /// Makes every piece holding `[at, at + n)` exist: the pieces a declaration covers.
    fn ensure(&self, at: usize, n: usize) -> bool {
        if !self.base().is_null() {
            return true;
        }
        match self.sparse.get() {
            Some(sparse) => sparse.ensure(at, n),
            None => false,
        }
    }

    /// Fills the holder's bytes of `[at, at + n)` from title memory (the refresh, design section
    /// 71): the sparse holder's existing pieces, or the dense fallback's whole copy. The bytes a
    /// send is about to read from title memory are exactly what the merge must compare the card's
    /// bytes against, so both holders take the refresh the same way.
    /// `title` points at the copy's byte 0 of offset `at`'s title memory (`at` bytes before it is
    /// `title - at`); the caller has it as the refresh's own address.
    fn fill_from_title(&self, title: *const u8, at: usize, n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        let dense = self.base();
        if !dense.is_null() {
            // SAFETY: inside the dense reference (the copy's `len` bytes) and title memory is read
            // fault-safe, as the refresh reads it.
            unsafe { crate::host::copy_mapped(dense.add(at), title, n, false) };
            return n;
        }
        match self.sparse.get() {
            Some(sparse) => sparse.fill_from_title(at, n),
            None => 0,
        }
    }
    /// Gives the dense holder back to a copy whose sparse pieces could not be made: the sparse
    /// holder's pieces go to the arena and the dense bytes become the reference.
    fn demote_to_dense(&self, dense: *mut u8) {
        if let Some(sparse) = self.sparse.get() {
            sparse.clear();
        }
        self.dense.store(dense, Ordering::Release);
    }

    /// The bytes at offsets `[at, at + n)` of the copy, when the holder has them (the tests' reader,
    /// and the up-copy check's sparse adapter, design section 78).
    fn bytes(&self, at: usize, n: usize) -> Option<&[u8]> {
        debug_assert!(at.saturating_add(n) <= self.len, "pre-state {at}+{n} of {}", self.len);
        let dense = self.base();
        if !dense.is_null() {
            // SAFETY: inside the dense reference (the caller's bounds, debug-checked above).
            return Some(unsafe { std::slice::from_raw_parts(dense.add(at).cast_const(), n) });
        }
        self.sparse.get().and_then(|sparse| sparse.bytes(at, n))
    }

    /// The same, writable, when the holder has it: the merge's fetched piece must be one piece of
    /// the sparse holder, and its bytes are the reference; None means the piece has no pre-state
    /// and the caller must not take the card's bytes.
    fn bytes_mut(&self, at: usize, n: usize) -> Option<&mut [u8]> {
        debug_assert!(at.saturating_add(n) <= self.len, "pre-state {at}+{n} of {}", self.len);
        let dense = self.base();
        if !dense.is_null() {
            // SAFETY: inside the dense reference (the caller's bounds, debug-checked above); the
            // caller's locks keep what else writes it out (the merge code's arguments).
            return Some(unsafe { std::slice::from_raw_parts_mut(dense.add(at), n) });
        }
        self.sparse.get().and_then(|sparse| sparse.bytes_mut(at, n))
    }

    /// The pointer the landing writes the merged bytes through, when the holder has the piece.
    fn ptr(&self, at: usize) -> Option<*mut u8> {
        debug_assert!(at <= self.len, "pre-state offset {at} of {}", self.len);
        let dense = self.base();
        if !dense.is_null() {
            // SAFETY: inside the dense reference (debug-checked above).
            return Some(unsafe { dense.add(at) });
        }
        self.sparse.get().and_then(|sparse| sparse.ptr(at))
    }

    /// Puts `bytes` at `at` (inside the reference), making sparse pieces if their range is not
    /// declared yet. False when the holder cannot take them.
    fn write(&self, at: usize, bytes: &[u8]) -> bool {
        debug_assert!(at.saturating_add(bytes.len()) <= self.len, "pre-state write {at}+{} of {}", bytes.len(), self.len);
        let dense = self.base();
        if !dense.is_null() {
            // SAFETY: inside the dense reference (debug-checked above).
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), dense.add(at), bytes.len()) };
            return true;
        }
        match self.sparse.get() {
            Some(sparse) => sparse.write(at, bytes),
            None => false,
        }
    }

    #[allow(dead_code)] // (the tests)
    fn len(&self) -> usize {
        self.len
    }
}

/// What a copy in the card's memory ([`cards`]) has beside the buffer
/// shaders see.
struct Card {
    /// The lazy dense H4 fallback's storage: a promoted copy's whole CPU side, allocated at its
    /// first declared shader write when its sparse pre-state pieces could not be made (never eagerly
    /// with the copy), and also the two-sided by-address arena's own CPU side while
    /// `VICTORY_ARENA_ONE=0` keeps that path. Those are the only two uses: [`Shadow::data`] has no
    /// pointer for a carded copy, and every other copy's pre-state is the sparse holder, or nothing
    /// before its first declaration.
    dense_side: std::sync::OnceLock<CardCpu>,
    /// What the card's side held when the submission's shaders started, as
    /// a hash of each 64 KiB piece ([`card_hash_bytes`]: 16 bytes a piece,
    /// not the bytes themselves), in the card's memory too, with its cached
    /// GPU virtual address: set once when shader writes are first declared
    /// for the copy, and compared with hashes of the card's side, on the card,
    /// after each submission that declares some.
    before: std::sync::OnceLock<(ID3D12Resource, u64)>,
    /// Serializes one-time creation of `before` in [`Shadow::card_make_before`].
    before_lock: Mutex<()>,
    /// Offsets of the copy whose bytes changed on the CPU's side and have
    /// not gone to the card's side yet.
    dirty: Mutex<Vec<(usize, usize)>>,
    /// With [`relay`]: the offsets that went from `dirty` to the card's
    /// side, each with the number of the send that took it
    /// ([`card_dirty`]), kept until a fetch sent after it has been merged.
    /// Locked inside `dirty`'s lock.
    sent: Mutex<SentRuns>,
    /// Whether something was put into `dirty` since it was last taken.
    touched: std::sync::atomic::AtomicBool,
    /// The copy itself, set once it is in an `Arc` ([`carded`]): put on
    /// [`TOUCHED`] when `touched` is set.
    me: std::sync::OnceLock<std::sync::Weak<Shadow>>,
    /// The buffers' bytes (the title buffer's, rounded up to 64 KiB).
    size: u64,
    /// Whether this is [`by_address`]'s copy of an arena, and where its card side lies: the bytes
    /// of those on the card are [`ARENA_CARD_BYTES`], not the windows' [`WINDOW_CARD_BYTES`].
    arena: Arena,
}

/// The mapping of a copy whose host buffer is in the card's memory the CPU maps
/// (`VICTORY_MAPPED_BUFFERS`): the pointer the refresh writes and the bytes charged to the card
/// budget.
struct MappedCard {
    /// The buffer's first byte, as mapped by the CPU.
    data: *mut u8,
    /// The bytes charged to [`CARD_BYTES`] (the rounded copy size).
    bytes: u64,
}

/// What a [`Card`] is of the ray-tracing arenas of title memory by address.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Arena {
    /// Not an arena's.
    No,
    /// An arena's, its card side in the card's memory.
    OnCard,
    /// An arena's, its card side in the PC's memory: nothing of the card's.
    Spilled,
}

/// Whether the host copies of big title buffers are in the card's own
/// memory (on by default since run 75 showed it holds: the BVH skinning
/// list went from 50.5 to 4.5 ms on the card; `VICTORY_CARD_BUFFERS=0`
/// keeps every copy in the PC's memory, as before. Read when a copy is
/// made, so it takes a fresh start).
///
/// Every host copy was a buffer in the PC's memory that the card reads
/// and writes over the bus, so that our code can fill it and compare it.
/// The title's shaders read almost all their buffer data from a few big
/// title buffers (in the gameplay frame of run 69, 190-330 MB of distinct
/// ranges of the 174 MB heap per list against 0-13 MB elsewhere), and a
/// skinning dispatch of ONE group of 32 threads took 1.8 ms on the card
/// (run 70): the time of some 170 loads one after the other, not of the
/// arithmetic.
///
/// With the switch, a title buffer of [`card_limits`]' size or more has two
/// sides. Shaders see `Shadow::buffer`, in the card's memory. The CPU's
/// side (the copy's pre-state: the sparse holder, or the lazy dense fallback's
/// `Card::dense_side`) takes title memory as before, and the ranges that changed
/// in it are copied to the card's side before each submission
/// (`Host::card_before`). What shaders wrote is
/// found on the card: after the submission's lists a compute pass of ours
/// compares each declared range, by 64 KiB piece, with the card side's
/// bytes from before (`Card::before`), and only the pieces that differ are
/// fetched and merged into title memory, byte by byte as
/// [`Shadow::copy_back`] does (`Host::card_back`, [`Shadow::card_merge`]).
/// No snapshot is taken and nothing is compared on the CPU for such a copy.
///
/// What it assumes is what [`keeps`] assumes: shaders write a copy only in
/// ranges declared as written. A write outside them is seen by later
/// shaders, as before, and goes back to the title the next time a declared
/// range holds its piece (before: never).
pub(crate) fn cards() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_CARD_BUFFERS").is_none_or(|v| v != "0"))
}

/// The mapped-card class's figures: copies made, bytes they hold, the buffers the policy kept on
/// the card copy path, and the bytes of writable copies (the ones with the stock copy-back).
pub(crate) static MAPPED_CARD_BUFFERS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// `VICTORY_MAPPED_BUFFERS`: 0/unset off (byte-identical), 1 the read-only big title buffers,
/// 2 also the writable ones. The big buffers whose host copy is card memory the CPU maps: the
/// refresh writes the mapping (one memcpy, no send list, no upload copy), shaders read/write it at
/// card speed, and a writable copy keeps the stock pre-state/compare/fetch/merge copy-back - the
/// Mapped class of docs/pc-native-memory.md D2 (docs/perf-goal.md section 18.1). Read once, logged
/// once.
pub(crate) fn mapped_buffers() -> u8 {
    static MODE: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = match std::env::var("VICTORY_MAPPED_BUFFERS").ok().as_deref().map(str::trim) {
            Some("1") => 1,
            Some("2") => 2,
            _ => 0,
        };
        if mode != 0 {
            tracing::info!(mode, "big title buffers: the host copy is card memory the CPU maps (VICTORY_MAPPED_BUFFERS)");
        }
        mode
    })
}

/// Whether a copy of `writable` bytes takes the mapped-card class under `mode`: the read-only
/// buffers at mode 1, the writable ones only at mode 2 (they also need the stock copy-back). Pure,
/// for the test.
fn mapped_card_wanted(mode: u8, writable: bool) -> bool {
    mode >= if writable { 2 } else { 1 }
}

/// Default `(min_mb, max_mb)` for [`card_limits`] chosen from the adapter's
/// local VRAM budget (`DXGI_QUERY_VIDEO_MEMORY_INFO.Budget`), in bytes.
///
/// - Unknown (`None`, e.g. WARP): `(16, 512)` MiB.
/// - `<= 12 GiB` (8–12 GB cards, whose WDDM budget is below 12 GiB): 16 MiB,
///   and 18% of the budget between 512 and 2048 MiB. At 512 an RTX 4070
///   SUPER (budget 11,229 MB) kept 592 MB of copies on the card and 5.7 GB in
///   the PC's memory, which its shaders read over the bus: the opening
///   cutscene's six heaviest compute passes took 42, 32, 27, 22, 19 and 19 ms
///   and the card was 97% busy at 3 fps; at 2048 (1,979 MB on the card) the
///   three heaviest took 0.19, 0.25 and 0.41 ms, all of the title's commands
///   27-44 ms a frame, and the release build ran gameplay at 21-25 fps
///   (2026-11-26, logs coolfox-20261126-134258 / -140021 / -140546).
/// - `> 12 GiB` and `< 20 GiB` (16 GB cards, whose WDDM budget is typically
///   ~13.5–15.2 GiB): `(1, 2048)` MiB. It was `(4, 2048)`: on the RTX 5080
///   (budget 15,209 MB) the play run of 2026-11-26 made 57 copies in the
///   card's memory (925 MB of 2,048, none turned down for room), while the
///   CPU snapshotted 93-96 MB a frame and compared 105-132 MB, 82-100 MB of
///   it in copies of 1 to 4 MiB. Run play-b (50ca4bf41) named the top ones:
///   two copies of 2 MiB compared 4.8 times a frame, 10.1 MB each, with
///   0.03 MB and nothing written back, and two of 3.75 MiB twice a frame.
///   On the card those are a compute pass and a fetch of the pieces that
///   changed. `VICTORY_CARD_BUFFERS_MIN_MB=4` is the old line.
/// - `>= 20 GiB` (24–32+ GB cards): `(1, (budget_mb / 4).min(8192))` MiB,
///   capping at 25% of local budget (at most 8 GiB) so the copies
///   still leave headroom for textures and render targets.
fn default_card_limits_mb(local_vram_budget: Option<u64>) -> (u64, u64) {
    let Some(budget_bytes) = local_vram_budget else {
        return (16, 512);
    };
    let budget_mb = budget_bytes >> 20;
    const TWELVE_GIB_MB: u64 = 12 * 1024;
    const TWENTY_GIB_MB: u64 = 20 * 1024;
    if budget_mb <= TWELVE_GIB_MB {
        // Half a MiB, not sixteen: the copies between half a MiB and sixteen are most of what the
        // CPU searches for shader writes, and the line that counts them says so ("N MB in copies of
        // 1 MiB or more"). On an RTX 5070 Ti Laptop (budget 11,176 MB) at Series X in the dense
        // city the search is 377 MB a frame at 16, which costs 470.4 ms a frame, and 14.7 MB at
        // 0.5, which costs 188.6: eight draw-matched windows, and a 480 s soak at 181.2 median with
        // P90 at 188.4, VRAM 8.1 of 10.7 GB. The bytes the card keeps grow; the budget here caps
        // them and the CPU keeps what does not fit, so this only moves work off the CPU.
        // The floor `resolve_card_limits` applies is what sets this, so 0 says "half a MiB".
        (0, (budget_mb * 18 / 100).clamp(512, 2048))
    } else if budget_mb < TWENTY_GIB_MB {
        (1, 2048)
    } else {
        (1, (budget_mb / 4).min(8192))
    }
}

/// Resolve `(min_bytes, max_bytes)` from the adapter's local VRAM budget and
/// optional explicit MiB overrides from `VICTORY_CARD_BUFFERS_MIN_MB` /
/// `VICTORY_CARD_BUFFERS_MB`.
fn resolve_card_limits(
    local_vram_budget: Option<u64>,
    min_mb_override: Option<u64>,
    max_mb_override: Option<u64>,
) -> (u64, u64) {
    const MIB: u64 = 1 << 20;
    let (default_min_mb, default_max_mb) = default_card_limits_mb(local_vram_budget);
    // Half a MiB is the smallest copy worth handing to the card: below that the per-copy
    // bookkeeping costs more than the search it saves.
    let min_bytes = min_mb_override
        .unwrap_or(default_min_mb)
        .saturating_mul(MIB)
        .max(512 << 10);
    let max_bytes = max_mb_override.unwrap_or(default_max_mb).saturating_mul(MIB);
    (min_bytes, max_bytes)
}

/// The smallest title buffer whose copy goes to the card's memory, and the
/// most bytes of such copies (their "before" twins not counted: a copy
/// shaders write takes its size twice), both in bytes:
/// `VICTORY_CARD_BUFFERS_MIN_MB` and `VICTORY_CARD_BUFFERS_MB`.
/// Defaults scale with the adapter's local VRAM budget (16 MiB / 512 MiB on
/// `<= 12 GiB` budgets, 1 MiB / 2048 MiB on 16 GB cards, 1 MiB / up to 8192 MiB
/// on `>= 20 GiB` budgets), and explicit env vars always override.
fn card_limits() -> (u64, u64) {
    static LIMITS: std::sync::OnceLock<(u64, u64)> = std::sync::OnceLock::new();
    *LIMITS.get_or_init(|| {
        let env_mb = |name: &str| std::env::var(name).ok().and_then(|v| v.trim().parse::<u64>().ok());
        let vram_budget = crate::host::host().and_then(|h| h.video_memory()).map(|[budget, ..]| budget);
        let (mut min_bytes, max_bytes) = resolve_card_limits(
            vram_budget,
            env_mb("VICTORY_CARD_BUFFERS_MIN_MB"),
            env_mb("VICTORY_CARD_BUFFERS_MB"),
        );
        // `VICTORY_CARD_BUFFERS_MIN_KB` (after fxceless c36971b2) says the
        // least size in KiB, so that it can go under 1 MiB: 64 is every title
        // buffer. Copies under 1 MiB are nearly all there are and few bytes;
        // in the PC's memory every load, store and atomic a shader does on
        // them crosses the bus.
        if let Some(kib) = std::env::var("VICTORY_CARD_BUFFERS_MIN_KB").ok().and_then(|v| v.trim().parse::<u64>().ok())
            && kib > 0
        {
            min_bytes = kib << 10;
        }
        tracing::info!(
            vram_budget_mb = vram_budget.map(|b| b >> 20),
            card_buffers_min_kb = min_bytes >> 10,
            card_buffers_max_mb = max_bytes >> 20,
            "card buffer limits"
        );
        (min_bytes, max_bytes)
    })
}

/// Bytes alive of copies' card sides, and of their "before" twins.
static CARD_BYTES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Whether the texture queue leaves room on the card for the card copies
/// of title buffers that are not made yet
/// (`VICTORY_CARD_ROOM_FOR_BUFFERS=1`; off by default).
///
/// The copies are made in one burst when the world loads (run 189: 94 of
/// its 95 within two seconds, right before the first world frame), and
/// [`card_for`] makes one only while the card is under eight tenths of its
/// budget. That held as long as the textures picked by index filled the
/// card after the burst. Since the texture queue keeps packed neighbours
/// (52b8060) it fills the card while the world loads: 85% and more at the
/// burst in runs 190 to 192, so one copy of 95 was made, the CPU looked
/// for shader writes in 600 to 720 MB a frame where it had been 30, and
/// the frame went from about 240 to 370-470 ms.
///
/// With the switch, the texture queue's rule (`resource::room`) counts the
/// part of [`card_limits`]' second number that no copy has taken yet as
/// used, and a copy may be made up to nine tenths of the budget: the room
/// it takes was kept for it. After the burst what is kept is what the
/// burst left of the limit (87 MB of 1,024 in run 189).
///
/// On by default from the build after run 199
/// (`VICTORY_CARD_ROOM_FOR_BUFFERS=0`: off, as before). Run 193 had it on and still made 31 copies of 95: the copies
/// and the world's render targets (+1,603 MB) arrive in the same first
/// world frame and raced for the 448 MB left under the line, and a copy
/// turned down is not asked for again (`lookup` asks once), while its room
/// went on being kept (616 MB to the end of the run). So now: the texture
/// queue also keeps room for the targets (`resource::targets_room_kept`),
/// a copy is made up to 97 hundredths of the budget (its room was kept),
/// and the room of a copy turned down is given up ([`CARD_REFUSED`]).
fn card_room_kept_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_CARD_ROOM_FOR_BUFFERS").is_none_or(|v| v != "0"))
}

/// Title buffers big enough for a copy in the card's memory that were
/// turned down for want of room, since the start, and their bytes: their
/// copies stay in the PC's memory for as long as the title keeps the
/// buffers, so no room is kept for them any more.
static CARD_REFUSED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The bytes of the card's memory the texture queue leaves free for card
/// copies of title buffers not made yet ([`card_room_kept_on`]): 0 with
/// the switch off or without card copies.
pub(crate) fn card_room_kept() -> u64 {
    if !card_room_kept_on() || !cards() {
        return 0;
    }
    // Not more than such copies came to in any session, whatever they may
    // come to: on a card of 24 GB a quarter of its budget was kept for them,
    // 5 GB that never came (941 MB in 97 copies after fifteen minutes), and
    // no texture was made any more with 5 GB of the card free (session
    // play-1125-0127: 1,453 passes refused, the ground and people black).
    const SEEN: u64 = 1 << 30;
    card_limits().1.min(SEEN).saturating_sub(CARD_BYTES[0].load(Ordering::Relaxed) + CARD_REFUSED[1].load(Ordering::Relaxed))
}

/// The copies in the card's memory.
static CARDED: Mutex<Vec<std::sync::Weak<Shadow>>> = Mutex::new(Vec::new());

/// The copies in the card's memory whose `touched` was set since
/// [`card_dirty`] last took them (a copy may be on it twice). Before, each
/// submission looked at every copy (some 3,900 in the first gameplay area,
/// about 28 submissions a frame) to find the few dozen with changes.
static TOUCHED: Mutex<Vec<std::sync::Weak<Shadow>>> = Mutex::new(Vec::new());

/// `shadow`, just made with a card side, is noted among the copies in the
/// card's memory; the copies let go are dropped from the list once it has
/// doubled since that was last done.
/// A one-line description of what the copy is, for the up-copy check's history instrument (design
/// section 84): span, card size, whether shaders were declared to write it, whether only changed
/// stores go up, whether its sends read title memory, and whether it has no pre-state yet.
pub(crate) fn upcheck_info(shadow: &Shadow) -> String {
    let card = shadow.card.as_ref().map_or(0, |c| c.size);
    format!(
        "{:#x}+{:#x} id={} buffer={:?} card={card} class={:?} written={} changes_only={} title_sends={} no_pre_state={}",
        shadow.start,
        shadow.len,
        shadow.id,
        windows::core::Interface::as_raw(&shadow.buffer),
        crate::residency::class_of(&shadow.buffer),
        shadow.written(),
        shadow.changes_only.load(Ordering::Relaxed),
        shadow.title_sends(),
        shadow.pre_state.is_none(),
    )
}
/// Whether `shadow` is the one copy the per-copy event log traces (design section 86):
/// `VICTORY_HISTORY_START=<hex>` names its title address. Off when unset.
pub(crate) fn history_target(shadow: &Shadow) -> bool {
    static TARGET: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    let target = *TARGET.get_or_init(|| {
        std::env::var("VICTORY_HISTORY_START")
            .ok()
            .and_then(|v| u64::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok())
    });
    target.is_some_and(|at| shadow.start == at)
}
/// Whether the title marked the copy's card side undefined (design section 94): a `DiscardResource`
/// from the title reaches the copy's host buffer, and its contents are the card's business then.
pub(crate) fn undefined(shadow: &Shadow) -> bool {
    shadow.undefined.load(Ordering::Relaxed)
}

/// The title discarded `resource`: if it is a live carded copy's card-side buffer, that copy's
/// contents are undefined from here on (design section 94). Whether one was found.
pub(crate) fn mark_discarded(resource: &ID3D12Resource) -> bool {
    let raw = windows::core::Interface::as_raw(resource);
    let live = carded_copies();
    let mut found = false;
    for shadow in live {
        if windows::core::Interface::as_raw(&shadow.buffer) == raw {
            shadow.undefined.store(true, Ordering::Relaxed);
            found = true;
        }
    }
    found
}
/// Whether any of the copy's bytes ever went up to the card (the up-copy check's history instrument,
/// design section 83).
pub(crate) fn sent_once(shadow: &Shadow) -> bool {
    shadow.sent_once.load(Ordering::Relaxed)
}

/// Whether the copy's title memory is mapped at `at`..`at + n` right now: read through the same
/// fault-safe reader the refresh uses (design section 83).
pub(crate) fn title_mapped(shadow: &Shadow, at: usize, n: usize) -> bool {
    let mut probe = vec![0u8; n];
    crate::host::read_into((shadow.start as usize + at) as *const u8, &mut probe)
}
    /// The card side's size in bytes, for the up-copy check's overlap instrument (design section 81).
    pub(crate) fn card_size(shadow: &Shadow) -> Option<u64> {
        shadow.card.as_ref().map(|card| card.size)
    }
fn carded(shadow: &Arc<Shadow>) {
    static KEPT: AtomicUsize = AtomicUsize::new(0);
    let Some(card) = &shadow.card else {
        return;
    };
    let _ = card.me.set(Arc::downgrade(shadow));
    let mut carded = CARDED.lock().unwrap_or_else(|e| e.into_inner());
    carded.push(Arc::downgrade(shadow));
    if carded.len() >= 2 * KEPT.load(Ordering::Relaxed).max(1024) {
        carded.retain(|weak| weak.strong_count() > 0);
        KEPT.store(carded.len(), Ordering::Relaxed);
    }
}

/// Since the last frame line: bytes copied to card sides and the ranges
/// they were; pieces compared on the card, pieces fetched and their
/// bytes; the waits for the card the fetches added and their microseconds.
pub(crate) static CARD_STATS: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];

/// The shader-write ranges declared in flight, as a per-submission pre-state would hold them (for
/// the pre-state budget of docs/pc-native-memory.md section 21 phase 2): the copies with pending
/// ranges, the ranges, their bytes, and the bytes of their union once overlapping views of the same
/// memory are counted once, each clipped to its copy. Without a device.
pub(crate) fn declared_stats() -> [u64; 4] {
    let mut out = [0u64; 4];
    let carded = CARDED.lock().unwrap_or_else(|e| e.into_inner());
    for weak in carded.iter() {
        let Some(shadow) = weak.upgrade() else { continue };
        if shadow.card.is_none() {
            continue;
        }
        let pending = shadow.pending.lock().unwrap_or_else(|e| e.into_inner());
        if pending.is_empty() {
            continue;
        }
        out[0] += 1;
        let (start, len) = (shadow.start as usize, shadow.len as usize);
        let (ranges, bytes, union) = union_stats(pending.iter().map(|&(a, b)| (a.max(start), b.min(start + len))));
        out[1] += ranges;
        out[2] += bytes;
        out[3] += union;
    }
    out
}

/// Ranges, their bytes, and the bytes their union covers (ranges are in no order, may overlap and
/// may be empty: `a >= b`).
fn union_stats(ranges: impl Iterator<Item = (usize, usize)>) -> (u64, u64, u64) {
    let (mut count, mut bytes) = (0u64, 0u64);
    let mut all: Vec<(usize, usize)> = Vec::new();
    for (a, b) in ranges {
        if a >= b {
            continue;
        }
        count += 1;
        bytes += (b - a) as u64;
        all.push((a, b));
    }
    all.sort_unstable();
    let mut union = 0u64;
    let mut cur: Option<(usize, usize)> = None;
    for (a, b) in all {
        match cur {
            Some((from, to)) if a <= to => cur = Some((from, to.max(b))),
            Some((from, to)) => {
                union += (to - from) as u64;
                cur = Some((a, b));
            }
            None => cur = Some((a, b)),
        }
    }
    if let Some((from, to)) = cur {
        union += (to - from) as u64;
    }
    (count, bytes, union)
}

/// A census of the pieces a carded copy has ever declared as shader-written
/// (`VICTORY_PRE_STATE_CENSUS=1`; docs/pc-native-memory.md section 21 phase 2): the upper bound of a
/// sparse pre-state that keeps the CPU side only for those pieces. Diagnostic only: nothing is kept
/// with the switch off, and no other path reads it.
pub(crate) mod pre_state_census {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock};

    pub(crate) fn on() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("VICTORY_PRE_STATE_CENSUS").is_some_and(|v| v == "1"))
    }

    /// Copies with any declared piece, pieces, their bytes: over the run.
    pub(super) static TOTALS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
    /// Per copy (its id): one bit a 64 KiB piece, set where the copy first declared it.
    pub(super) static COPIES: Mutex<Option<HashMap<u64, Vec<u64>>>> = Mutex::new(None);
}

/// The census's totals: copies ever declaring a piece, their pieces, the pieces' bytes.
pub(crate) fn pre_state_census_stats() -> [u64; 3] {
    let [copies, pieces, bytes] = &pre_state_census::TOTALS;
    [copies.load(Ordering::Relaxed), pieces.load(Ordering::Relaxed), bytes.load(Ordering::Relaxed)]
}

/// Whether the declared-pieces census runs (`VICTORY_PRE_STATE_CENSUS=1`).
pub(crate) fn pre_state_census_on() -> bool {
    pre_state_census::on()
}

/// Notes `pieces` (index, bytes) in `bits`, which holds `words` words of them: the pieces not
/// noted before, and their bytes.
fn note_pieces(bits: &mut Vec<u64>, words: usize, pieces: impl Iterator<Item = (usize, u64)>) -> (u64, u64) {
    if bits.len() < words {
        bits.resize(words, 0);
    }
    let (mut count, mut bytes) = (0u64, 0u64);
    for (piece, n) in pieces {
        if piece >= words * 64 {
            continue;
        }
        let word = &mut bits[piece / 64];
        let bit = 1u64 << (piece % 64);
        if *word & bit != 0 {
            continue;
        }
        *word |= bit;
        count += 1;
        bytes += n;
    }
    (count, bytes)
}

/// Notes the pieces a carded copy has just declared as shader-written for
/// [`pre_state_census`].
fn note_declared_pieces(shadow: &Shadow, address: usize, len: usize) {
    let (from, to) = shadow.inside(address, len);
    if from >= to {
        return;
    }
    let first = shadow.pieces(from, to);
    let words = shadow.pieces(0, shadow.len as usize).end.div_ceil(64);
    let mut copies = pre_state_census::COPIES.lock().unwrap_or_else(|e| e.into_inner());
    let copies = copies.get_or_insert_with(std::collections::HashMap::new);
    let known = copies.contains_key(&shadow.id());
    let bits = copies.entry(shadow.id()).or_default();
    let (count, bytes) = note_pieces(bits, words, first.map(|piece| {
        let (a, b) = shadow.piece(piece);
        (piece, (b - a) as u64)
    }));
    if !known {
        pre_state_census::TOTALS[0].fetch_add(1, Ordering::Relaxed);
    }
    pre_state_census::TOTALS[1].fetch_add(count, Ordering::Relaxed);
    pre_state_census::TOTALS[2].fetch_add(bytes, Ordering::Relaxed);
}

pub(crate) fn live_span_bytes() -> u64 {
    CARD_BYTES[0].load(Ordering::Relaxed)
        + WINDOW_CARD_BYTES.load(Ordering::Relaxed)
        + ARENA_CARD_BYTES.load(Ordering::Relaxed)
        + WINDOW_MAPPED_BYTES.load(Ordering::Relaxed)
}

/// [`CARD_STATS`], taken; then the copies in the card's memory, their
/// bytes and their "before" twins' bytes.
pub(crate) fn card_stats() -> [u64; 10] {
    let mut out = [0u64; 10];
    for (i, stat) in CARD_STATS.iter().enumerate() {
        out[i] = stat.swap(0, Ordering::Relaxed);
    }
    out[7] = CARDED.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|w| w.strong_count() > 0).count() as u64;
    out[8] = CARD_BYTES[0].load(Ordering::Relaxed)
        + WINDOW_CARD_BYTES.load(Ordering::Relaxed)
        + ARENA_CARD_BYTES.load(Ordering::Relaxed)
        + WINDOW_MAPPED_BYTES.load(Ordering::Relaxed);
    out[9] = CARD_BYTES[1].load(Ordering::Relaxed);
    out
}

/// The bytes of the hashes kept on the card for a copy of `size` bytes: 16
/// for each 64 KiB piece (a copy that does not start on a piece boundary
/// has one piece more).
pub(crate) fn card_hash_bytes(size: u64) -> u64 {
    let pieces = size / PIECE as u64 + 2;
    let sub = crate::host::card_subhash() && !crate::host::subhash_bisect("noalloc");
    card_hash_coarse_bytes(size) + if sub { pieces * 256 } else { 0 }
}

/// The bytes of the coarse hashes alone at the start of a copy's before buffer (`16` a piece):
/// where the sub-page hashes begin with `VICTORY_CARD_SUBHASH_KB=4`.
pub(crate) fn card_hash_coarse_bytes(size: u64) -> u64 {
    (size / PIECE as u64 + 2) * 16
}

/// A buffer of `size` bytes in the card's memory for a title buffer's
/// copy, if the copy is to be there: [`cards`] is on, the size is within
/// [`card_limits`] and below 1 GiB (the compare counts in 32 bits), and the
/// host has what it takes (`Host::card_ready`).
fn card_for(size: u64) -> Option<ID3D12Resource> {
    card_room_for(size)
}

fn card_copy_size_allowed(size: u64, least: u64) -> bool {
    size >= least && size < 1 << 30
}

fn reserve_card_copy_bytes(bytes: &AtomicU64, size: u64, most: u64) -> bool {
    if bytes.fetch_add(size, Ordering::Relaxed) + size > most {
        bytes.fetch_sub(size, Ordering::Relaxed);
        return false;
    }
    true
}

/// Whether a title buffer's copy of `size` bytes is to have a device-local side, before one is
/// allocated ([`card_room_for`]): exactly the checks `card_for` makes, without allocating. `Err`
/// is why not: the copy then stays in system memory, its one buffer the PC's shared memory,
/// counted in [`crate::residency`].
fn card_admission(size: u64) -> Result<(), crate::residency::Fallback> {
    use crate::residency::Fallback;
    if !cards() {
        return Err(Fallback::SwitchOff);
    }
    let (least, most) = card_limits();
    if !card_copy_size_allowed(size, least) {
        return Err(Fallback::NotEligible);
    }
    let Some(host) = host() else {
        return Err(Fallback::HostUnavailable);
    };
    if !host.card_ready() {
        return Err(Fallback::HostUnavailable);
    }
    let hundredths = if card_room_kept_on() { 97 } else { 80 };
    if let Some([budget, used, ..]) = host.video_memory()
        && used + size > budget / 100 * hundredths
    {
        return Err(Fallback::Budget);
    }
    if CARD_BYTES[0].load(Ordering::Relaxed) + size > most {
        return Err(Fallback::Cap);
    }
    Ok(())
}

/// [`card_for`] in the card's own memory.
fn card_room_for(size: u64) -> Option<ID3D12Resource> {
    if !cards() {
        return None;
    }
    let (least, most) = card_limits();
    if !card_copy_size_allowed(size, least) {
        return None;
    }
    let host = host()?;
    if !host.card_ready() {
        return None;
    }
    crate::ahead::want_card();
    // Only while the card has room: with this copy on it, a fifth of the
    // budget the system gives us must still be free. Copies are made when
    // the world loads, before the textures fill the card; the texture
    // queue's own rule (`resource::room`: nine tenths of the budget) counts
    // them, so the card's use stays where it was and the textures' share
    // shrinks by the copies' bytes, at most `card_limits`' second number.
    // (With `card_room_kept_on` the texture queue kept this copy's room
    // free, and the copy may go up to the queue's own line.)
    let hundredths = if card_room_kept_on() { 97 } else { 80 };
    if let Some([budget, used, ..]) = host.video_memory()
        && used + size > budget / 100 * hundredths
    {
        // Said, with the numbers it was decided by: run 193 made 31 copies
        // of 95 and no line named the others. The first 64, then every
        // 32nd.
        let n = CARD_REFUSED[0].fetch_add(1, Ordering::Relaxed) + 1;
        let bytes = CARD_REFUSED[1].fetch_add(size, Ordering::Relaxed) + size;
        if n <= 64 || n.is_multiple_of(32) {
            tracing::info!(
                "no card copy for a title buffer of {} KiB: the card has {} MB in use of a budget of {} MB and a copy is made up to \
                 {} MB; the copies made hold {} MB of at most {} MB; {} buffers turned down so far ({} MB), frame {}",
                size >> 10,
                used >> 20,
                budget >> 20,
                (budget / 100 * hundredths) >> 20,
                CARD_BYTES[0].load(Ordering::Relaxed) >> 20,
                most >> 20,
                n,
                bytes >> 20,
                crate::frame::current()
            );
        }
        return None;
    }
    if !reserve_card_copy_bytes(&CARD_BYTES[0], size, most) {
        return None;
    }
    // (one made ahead, if it is of that size and one is in store: `crate::ahead`)
    let ahead = if size == crate::ahead::SIZE { crate::ahead::card() } else { None };
    let buffer = ahead.or_else(|| host.uav_buffer(size));
    if buffer.is_none() {
        CARD_BYTES[0].fetch_sub(size, Ordering::Relaxed);
    }
    buffer
}

/// The most bytes of windows outside buffers whose copies go to the card's
/// memory (`VICTORY_CARD_WINDOWS_MB`; 0, the default, none).
///
/// Windows are two thirds of the PC memory the card shares (run 104: 861
/// windows, 3,552 MB of 5,400), and every draw that takes vertices, indices
/// or constants from the title's own allocator reads them over the bus.
/// Shaders write none of them (run 91: "0.0 MB compared in 0 ranges of
/// windows"), so a window on the card needs only what a card copy has
/// already: the CPU's side takes title memory as before, and what changed
/// in it goes up before each submission. No hashes, no compare, no fetch,
/// unless a shader does declare a write to it one day.
///
/// A window goes to the card while there is room under this number and
/// while the card's use is under [`window_line`] and the card has room
/// ([`crate::resource::card_copy_fits`]): textures keep their room, and once
/// they have filled the card later windows stay where they are. The CPU's
/// side stays in the PC's memory, so the memory shared with the card does
/// not shrink by this alone; what moves is what shaders read.
///
/// Unset, it follows the card's budget ([`default_window_card_mb`]).
fn window_card_most() -> u64 {
    // `VICTORY_HOT_AB` file: read at each placement; windows already placed stay where they are.
    if let Some(mb) = crate::hot::over("VICTORY_CARD_WINDOWS_MB").and_then(|v| v.trim().parse::<u64>().ok()) {
        return mb << 20;
    }
    static MOST: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MOST.get_or_init(|| {
        let asked = std::env::var("VICTORY_CARD_WINDOWS_MB").ok().and_then(|v| v.trim().parse::<u64>().ok());
        let budget = || crate::host::host().and_then(|h| h.video_memory()).map(|[budget, ..]| budget);
        let mb = asked.unwrap_or_else(|| default_window_card_mb(budget()));
        tracing::info!(window_card_mb = mb, asked = asked.is_some(), "card room for windows");
        mb << 20
    })
}

/// The default of [`window_card_most`], in MiB, from the card's budget in
/// bytes: none when it is not known; 9% of it, at most 1024 MiB, from 8 GiB
/// on. 1024 on an RTX 4070 SUPER (budget 11,229 MB), with the copies of title
/// buffers at 2048 ([`default_card_limits_mb`]), moved the reads of the
/// title's allocator off the bus: the release build's gameplay went from
/// 3 to 21-25 fps (2026-11-26, log coolfox-20261126-140546).
///
/// Above 12 GiB, in the bands of [`default_card_limits_mb`], 2560 MiB (16 GB
/// cards) and from 20 GiB 5120 MiB (24 GB and more), as the 16 and 24 GB
/// tiers of crossducking/RAZDA4A-XEN (76b5813) have them. The windows came
/// to 3,552 MB in run 104, and the pages of title memory by address count
/// under this number too ([`by_address`]), so 1024 left most windows of a
/// 16 GB card in the PC's memory.
fn default_window_card_mb(local_vram_budget: Option<u64>) -> u64 {
    match local_vram_budget.map(|b| b >> 20) {
        Some(mb) if mb >= 20 * 1024 => 5120,
        Some(mb) if mb > 12 * 1024 => 2560,
        Some(mb) if mb >= 8 * 1024 => (mb * 9 / 100).min(1024),
        _ => 0,
    }
}

/// The share of the card's budget, in percent, that [`window_line`] starts
/// from: `VICTORY_CARD_WINDOWS_PERCENT` (50 to 97) if set, else
/// [`default_window_card_percent`] of `budget`.
fn window_card_percent(budget: u64) -> u64 {
    static SET: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    SET.get_or_init(|| {
        std::env::var("VICTORY_CARD_WINDOWS_PERCENT")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(|percent| percent.clamp(50, 97))
    })
    .unwrap_or_else(|| default_window_card_percent(budget))
}

/// The default of [`window_card_percent`] for a budget of `budget` bytes:
/// 80 up to 12 GiB, as before; 89 above that and 91 from 20 GiB, as the 16
/// and 24 GB tiers of crossducking/RAZDA4A-XEN (76b5813) have them.
fn default_window_card_percent(budget: u64) -> u64 {
    match budget >> 20 {
        mb if mb >= 20 * 1024 => 91,
        mb if mb > 12 * 1024 => 89,
        _ => 80,
    }
}

/// The card's use, in bytes of a budget of `budget`, up to which a window
/// goes to the card: `percent` of the budget less `kept`, what the texture
/// queue keeps free for card copies of title buffers and for render targets
/// not made yet ([`card_room_kept`], `resource::targets_room_kept`), and
/// not over `cap`, the texture queue's own line (`resource::room_line`);
/// never under four fifths of the budget (or `percent` of it, if less), the
/// line windows had before. A line of 89 % with nothing kept takes the room
/// of the targets the world makes in its first frame, which are made with
/// no room test; once they are made and that room is given up, windows have
/// all of it. The cap keeps what play leaves free for frame generation
/// (`VICTORY_TEXTURE_ROOM_PERCENT` 86 or 80, 1.5 to 2 GB) free of windows
/// too.
fn window_line(budget: u64, percent: u64, kept: u64, cap: u64) -> u64 {
    let share = |percent: u64| budget / 100 * percent;
    share(percent).saturating_sub(kept).min(cap).max(share(percent.min(80)))
}

/// Whether a window of `size` bytes is to have a device-local side, before one is allocated
/// ([`window_room_for`]): exactly the checks it makes, without allocating. `Err` is why not.
fn window_admission(size: u64) -> Result<(), crate::residency::Fallback> {
    use crate::residency::Fallback;
    let most = window_card_most();
    if most == 0 || !cards() {
        return Err(Fallback::SwitchOff);
    }
    let Some(host) = host() else {
        return Err(Fallback::HostUnavailable);
    };
    if !host.card_ready() {
        return Err(Fallback::HostUnavailable);
    }
    let memory = host.video_memory();
    if let Some([budget, used, ..]) = memory
        && (used + size
            > window_line(
                budget,
                window_card_percent(budget),
                card_room_kept() + crate::resource::targets_room_kept(memory),
                crate::resource::room_line(budget),
            )
            || !crate::resource::card_copy_fits(budget, used, size))
    {
        return Err(Fallback::Budget);
    }
    if WINDOW_CARD_BYTES.load(Ordering::Relaxed) + size > most {
        return Err(Fallback::Cap);
    }
    Ok(())
}

/// Bytes alive of windows' card sides ([`window_card_most`]).
static WINDOW_CARD_BYTES: AtomicU64 = AtomicU64::new(0);

/// Bytes alive of the card sides of ray-tracing arenas of title memory by address
/// ([`by_address`]), held to their own most, not to [`window_card_most`]: they once were added to
/// [`WINDOW_CARD_BYTES`] and took the windows' room.
static ARENA_CARD_BYTES: AtomicU64 = AtomicU64::new(0);

/// Bytes alive of arenas whose card side is in the PC's memory instead.
static ARENA_SPILLED_BYTES: AtomicU64 = AtomicU64::new(0);

/// The most [`ARENA_CARD_BYTES`] may come to: 4 GiB unless `VICTORY_MEMORY_CARD_MB` says otherwise.
fn arena_card_most() -> u64 {
    static MOST: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MOST.get_or_init(|| {
        let mb = std::env::var("VICTORY_MEMORY_CARD_MB").ok().and_then(|v| v.trim().parse::<u64>().ok());
        mb.unwrap_or(4096) << 20
    })
}

/// `(on the card, in the PC's memory, at most on the card)`, in bytes, of the arenas alive.
pub(crate) fn arena_bytes() -> (u64, u64, u64) {
    (ARENA_CARD_BYTES.load(Ordering::Relaxed), ARENA_SPILLED_BYTES.load(Ordering::Relaxed), arena_card_most())
}

/// Adds `len` to `counter` if the sum stays within `most`; otherwise leaves it as it was.
fn take_under(counter: &AtomicU64, len: u64, most: u64) -> bool {
    if counter.fetch_add(len, Ordering::Relaxed) + len > most {
        counter.fetch_sub(len, Ordering::Relaxed);
        return false;
    }
    true
}

/// A buffer in the card's memory for a window of `size` bytes, if it is to
/// be there ([`window_card_most`]): the copy's only host side then, the CPU's
/// side being its pre-state, made at its first declared shader write.
fn window_card_for(size: u64) -> Option<ID3D12Resource> {
    window_room_for(size)
}

/// The most bytes of windows outside buffers that lie in the card's memory
/// and are filled by the CPU through the bus (`VICTORY_WINDOWS_BAR_MB`; 0, the
/// default, none): one buffer (`D3D12_HEAP_TYPE_GPU_UPLOAD`), no CPU's side, no
/// copy to send and no list of changes, unlike [`window_card_most`]. The CPU
/// only writes them, as no shader is declared to write a window; if one were,
/// its snapshot and compare would read through the bus, right but slow. In a
/// captured frame the lists take 26 ms of the card instead of 29, the frame 32
/// instead of 36; filling them costs the CPU what it did.
///
/// Windows go there while a fifth of the card's budget is free, as with
/// [`window_room_for`], which this comes before.
fn window_mapped_most() -> u64 {
    static MOST: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MOST.get_or_init(|| {
        // Unset: 4096 when the shared budget is small and card memory can be
        // mapped; else 3072 on a small host, by itself: Windows lets a card
        // share at most half the RAM, and the windows filled that on a 16 GB
        // PC (RTX 3060) about a minute into the world: `0x8007000E` on a host
        // command list, then a driver fault (issue #1520; PR #6, the
        // launcher's auto of 85a529b, lost when the script became a shim).
        // An explicit `VICTORY_WINDOWS_BAR_MB` (0 included) decides as before.
        // Bigger machines keep it off, as before.
        let unset = if crate::residency::shared_is_small() {
            4096
        } else if crate::residency::small_host_ram() {
            3072
        } else {
            0
        };
        std::env::var("VICTORY_WINDOWS_BAR_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(unset) << 20
    })
}

/// Bytes alive of windows in card memory the CPU maps.
static WINDOW_MAPPED_BYTES: AtomicU64 = AtomicU64::new(0);

/// A buffer for a window of `size` bytes in card memory the CPU maps, if it is
/// to be there ([`window_mapped_most`]).
fn window_mapped_for(size: u64) -> Option<(ID3D12Resource, *mut u8)> {
    let most = window_mapped_most();
    if most == 0 {
        return None;
    }
    let host = host()?;
    if let Some([budget, used, ..]) = host.video_memory()
        && used + size > budget / 10 * 8
    {
        return None;
    }
    if WINDOW_MAPPED_BYTES.fetch_add(size, Ordering::Relaxed) + size > most {
        WINDOW_MAPPED_BYTES.fetch_sub(size, Ordering::Relaxed);
        return None;
    }
    let made = host.mapped_card_buffer(size, true);
    if made.is_none() {
        WINDOW_MAPPED_BYTES.fetch_sub(size, Ordering::Relaxed);
    }
    made
}


/// [`window_card_for`] in the card's own memory.
fn window_room_for(size: u64) -> Option<ID3D12Resource> {
    let most = window_card_most();
    if most == 0 || !cards() {
        return None;
    }
    let host = host()?;
    if !host.card_ready() {
        return None;
    }
    // Windows stay under their line ([`window_line`]: a share of the budget by the card's
    // size, less the room kept) and never pass the texture line either.
    let memory = host.video_memory();
    if let Some([budget, used, ..]) = memory
        && (used + size
            > window_line(
                budget,
                window_card_percent(budget),
                card_room_kept() + crate::resource::targets_room_kept(memory),
                crate::resource::room_line(budget),
            )
            || !crate::resource::card_copy_fits(budget, used, size))
    {
        WINDOW_ROOM_REFUSED[0].fetch_add(1, Ordering::Relaxed);
        WINDOW_ROOM_REFUSED[1].fetch_add(size, Ordering::Relaxed);
        return None;
    }
    if WINDOW_CARD_BYTES.fetch_add(size, Ordering::Relaxed) + size > most {
        WINDOW_CARD_BYTES.fetch_sub(size, Ordering::Relaxed);
        WINDOW_ROOM_REFUSED[0].fetch_add(1, Ordering::Relaxed);
        WINDOW_ROOM_REFUSED[1].fetch_add(size, Ordering::Relaxed);
        return None;
    }
    let buffer = host.uav_buffer(size);
    if buffer.is_none() {
        WINDOW_CARD_BYTES.fetch_sub(size, Ordering::Relaxed);
    }
    buffer
}

pub(crate) type DirtyRanges = Arc<Vec<(usize, usize)>>;


/// Windows turned away from the card's memory since the start, by its budget
/// or by [`window_card_most`]: copies and bytes.
static WINDOW_ROOM_REFUSED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];


/// What went up, by send: its number, and the offsets, in order and joined
/// (a refresh sends thousands of runs of a few words).
#[derive(Default)]
struct SentRuns(Vec<(u64, DirtyRanges)>);

impl SentRuns {
    #[cfg(test)]
    fn note(&mut self, number: u64, ranges: Vec<(usize, usize)>) {
        self.note_joined(number, Arc::new(joined(ranges)));
    }

    /// `ranges` are in order and joined.
    fn note_joined(&mut self, number: u64, ranges: DirtyRanges) {
        if ranges.is_empty() {
            return;
        }
        match self.0.iter_mut().find(|s| s.0 == number) {
            Some((_, all)) => {
                let mut merged = Vec::with_capacity(all.len() + ranges.len());
                merged.extend_from_slice(all);
                merged.extend_from_slice(&ranges);
                *all = Arc::new(joined(merged));
            }
            None => self.0.push((number, ranges)),
        }
    }

    /// Sends up to `number` are of no use any more.
    fn forget(&mut self, number: u64) {
        self.0.retain(|s| s.0 > number);
    }

    /// Adds to `out` what sends after `number` took of `[from, to)`.
    fn near(&self, number: u64, from: usize, to: usize, out: &mut Vec<(usize, usize)>) {
        for (_, ranges) in self.0.iter().filter(|s| s.0 > number) {
            let first = ranges.partition_point(|r| r.1 <= from);
            out.extend(ranges[first..].iter().take_while(|r| r.0 < to).copied());
        }
    }

    #[cfg(test)]
    fn of(all: &[(usize, usize, u64)]) -> SentRuns {
        let mut sent = SentRuns::default();
        for &(a, b, number) in all {
            sent.note(number, vec![(a, b)]);
        }
        sent
    }
}

/// The copies in the card's memory whose CPU side changed since they were
/// last asked: each with the changed offsets, in order and joined where
/// they touch. The ranges are taken: the caller copies them to the card's
/// side (`Host::card_before`).
///
/// With [`relay`], `sent_as` is the number of the send that takes them
/// (`crate::host`'s order of the queue): each range is noted with it, in
/// the same lock that took it, so that a merge of pieces fetched before
/// that send knows the card did not hold these bytes yet
/// ([`Shadow::card_merge_relay`]). Notes of sends that every fetch still to
/// be merged came after are dropped.
pub(crate) fn card_dirty(sent_as: u64) -> Vec<(Arc<Shadow>, DirtyRanges)> {
    let mut out: Vec<(Arc<Shadow>, DirtyRanges)> = Vec::new();
    let mut touched = std::mem::take(&mut *TOUCHED.lock().unwrap_or_else(|e| e.into_inner()));
    touched.sort_unstable_by_key(|weak| weak.as_ptr() as usize);
    touched.dedup_by(|a, b| a.ptr_eq(b));
    let fetched = RELAY_FETCHED.load(Ordering::Acquire);
    for weak in touched {
        let Some(shadow) = weak.upgrade() else {
            continue;
        };
        let ranges = shadow
            .card
            .as_ref()
            .filter(|c| c.touched.swap(false, Ordering::AcqRel))
            .map(|c| {
                let mut dirty = c.dirty.lock().unwrap_or_else(|e| e.into_inner());
                let ranges = Arc::new(joined(std::mem::take(&mut *dirty)));
                if relay() {
                    let mut sent = c.sent.lock().unwrap_or_else(|e| e.into_inner());
                    sent.forget(fetched);
                    sent.note_joined(sent_as, Arc::clone(&ranges));
                }
                ranges
            });
        if let Some(ranges) = ranges
            && !ranges.is_empty()
        {
            // The history instrument (design section 83): these ranges go up with this submission.
            shadow.sent_once.store(true, Ordering::Relaxed);
            if history_target(&shadow) {
                tracing::info!(
                    copy = shadow.id(),
                    ranges = ranges.len(),
                    bytes = ranges.iter().map(|r| r.1 - r.0).sum::<usize>(),
                    title = shadow.title_sends(),
                    "history: dirty taken for a send (design section 86)"
                );
            }
            out.push((shadow, ranges));
        }
    }
    out
}

/// Diagnostics (`crate::host::upcheck`, nothing in the air): copies whose
/// pages the write watch and the guards hold for unchanged since they were
/// taken, compared with title memory, `most` bytes a call in turn. `say` gets
/// the copy, the title address of a page that is not the same, the words that
/// differ and the first of them (its address, the copy's value, title
/// memory's). Returns the bytes compared.
pub(crate) fn stale_pages(most: usize, say: &mut dyn FnMut(&Shadow, usize, usize, (usize, u32, u32))) -> usize {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut all: Vec<Arc<Shadow>> = buffers_read().values().filter_map(|e| e.shadow.clone()).collect();
    all.extend(LOOSE.write().unwrap_or_else(|e| e.into_inner()).values().cloned());
    all.retain(|s| s.place.is_none() && s.watched.load(Ordering::Relaxed) == 1);
    all.sort_by_key(|s| s.id);
    let next = NEXT.load(Ordering::Relaxed);
    let turn = all.partition_point(|s| s.id < next);
    let mut done = 0;
    let mut title = vec![0u8; PAGE];
    for shadow in all[turn..].iter().chain(&all[..turn]) {
        if done >= most {
            NEXT.store(shadow.id, Ordering::Relaxed);
            break;
        }
        // (A copy with no CPU side yet has nothing here to compare: its sends read title memory.)
        if shadow.has_no_pre_state() {
            continue;
        }
        let (start, end) = (shadow.start as usize, (shadow.start + shadow.len) as usize);
        // (What it finds written stays noted for the next refresh.)
        let Some((_, written)) = crate::watch::writes(start, end, true) else {
            continue;
        };
        let written: std::collections::HashMap<usize, u64> = written.into_iter().collect();
        let copied: Vec<u64> = shadow.copied.iter().map(|a| a.load(Ordering::Acquire)).collect();
        for (i, &at) in copied.iter().enumerate() {
            let page = start / PAGE + i;
            if at == 0 || written.get(&page).is_some_and(|&w| w > at) {
                continue;
            }
            let (lo, hi) = ((page * PAGE).max(start), ((page + 1) * PAGE).min(end));
            let title = &mut title[..hi - lo];
            if !crate::host::read_into(lo as *const u8, title) {
                continue;
            }
            // The CPU side's bytes of this page: the dense holder's, or - of a sparse holder - only
            // what a piece holds (design section 126). A carded copy has no dense base pointer at
            // all (its reference is the sparse holder): taking one here was the r115/r117 crash.
            let Some(held) = shadow.pre_state_bytes(lo - start, hi - lo) else {
                continue;
            };
            done += hi - lo;
            if held == title {
                continue;
            }
            let word = |b: &[u8], k: usize| u32::from_le_bytes([b[k], b[k + 1], b[k + 2], b[k + 3]]);
            let differ: Vec<usize> = (0..(hi - lo) & !3).step_by(4).filter(|&k| word(held, k) != word(title, k)).collect();
            // Written meanwhile: not stale, and the next refresh sees it.
            let again = crate::watch::writes(lo, hi, true).is_none_or(|(_, w)| w.iter().any(|&(p, w)| p == page && w > at));
            if let Some(&k) = differ.first()
                && !again
            {
                say(shadow, lo, differ.len(), (lo + k, word(held, k), word(title, k)));
            }
        }
    }
    done
}

/// A title buffer copy was done on the CPU into `[dst, dst + len)`: all of it
/// goes up to the copies in the card's memory that hold it, whether their
/// CPU side held the same before or not. Left out is what shaders in the air
/// may be writing (such a copy waits for them, or is done on the card).
pub(crate) fn send_copied(dst: usize, len: usize) {
    for shadow in carded_copies() {
        let (start, end) = (shadow.start as usize, (shadow.start + shadow.len) as usize);
        let (from, to) = (dst.max(start), (dst + len).min(end));
        if from >= to {
            continue;
        }
        let busy: Vec<(usize, usize)> =
            shadow.pending.lock().unwrap_or_else(|e| e.into_inner()).iter().copied().filter(|&(a, b)| a < to && b > from).collect();
        for (a, b) in outside(from, to, busy) {
            shadow.copy(a, b);
        }
    }
}

/// For the memory line: the windows outside buffers by where shaders read
/// them and whether they are idle (no draw asked for them for 10 s, and no
/// list or slot holds them). Copies and bytes, four times: on the card and in
/// use, on the card and idle, in the PC's memory and in use, there and idle.
/// Then the windows turned away from the card since the start.
#[cfg(feature = "diagnostics")]
pub(crate) fn windows_by_use() -> [u64; 10] {
    let mut out = [0u64; 10];
    {
        let loose = LOOSE.read().unwrap_or_else(|e| e.into_inner());
        let mut seen = std::collections::HashSet::new();
        for s in loose.values().filter(|s| seen.insert(Arc::as_ptr(s) as usize)) {
            let idle = crate::host::long_ago(s.used.load(Ordering::Relaxed), 10_000, 4)
                && Arc::strong_count(s) == 1
                && crate::host::references(&s.buffer) == 1;
            let at = (if s.card.is_some() || s.mapped { 0 } else { 4 }) + if idle { 2 } else { 0 };
            out[at] += 1;
            out[at + 1] += s.len;
        }
    }
    out[8] = WINDOW_ROOM_REFUSED[0].load(Ordering::Relaxed);
    out[9] = WINDOW_ROOM_REFUSED[1].load(Ordering::Relaxed);
    out
}

/// The copies in the card's memory (diagnostics: `crate::host::upcheck`).
pub(crate) fn carded_copies() -> Vec<Arc<Shadow>> {
    CARDED.lock().unwrap_or_else(|e| e.into_inner()).iter().filter_map(std::sync::Weak::upgrade).collect()
}

/// Ranges in order, those that overlap or touch as one.
fn joined(mut ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    if ranges.len() < 2 {
        return ranges;
    }
    // (The sort that finds what is in order already: they come as a few
    // stretches of tens of thousands in order, put behind one another.)
    if !ranges.is_sorted() {
        ranges.sort();
    }
    let mut out = 0;
    for i in 1..ranges.len() {
        let (from, to) = ranges[i];
        if from <= ranges[out].1 {
            ranges[out].1 = ranges[out].1.max(to);
        } else {
            out += 1;
            ranges[out] = (from, to);
        }
    }
    ranges.truncate(out + 1);
    ranges
}

/// Test-only reference for joining [`CardSpan`] piece runs in order so every
/// piece of `runs` appears once.
#[cfg(test)]
pub(crate) fn joined_piece_runs(mut runs: Vec<CardSpan>) -> Vec<CardSpan> {
    runs.sort_unstable_by_key(|r| r.first);
    let mut out: Vec<CardSpan> = Vec::new();
    for run in runs {
        match out.last_mut() {
            Some(last) if run.first <= last.first + last.pieces => {
                last.pieces = last.pieces.max(run.first + run.pieces - last.first);
                last.to = last.to.max(run.to);
            }
            _ => out.push(run),
        }
    }
    out
}

/// A declared range of a copy in the card's memory, as the compare on the
/// card takes it: its offsets in the copy, its first 64 KiB piece (pieces
/// are cut at multiples of 64 KiB of title memory; piece 0 holds offset
/// 0), how many pieces hold it, and where the copy starts in piece 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CardSpan {
    pub(crate) from: u32,
    pub(crate) to: u32,
    pub(crate) first: u32,
    pub(crate) pieces: u32,
    pub(crate) skew: u32,
}

/// [`CardSpan`] for offsets `[from, to)` (`from < to`) of a copy of title
/// memory from `start` on.
fn card_span_of(start: usize, from: usize, to: usize) -> CardSpan {
    let pieces = pieces_of(start, from, to);
    CardSpan {
        from: from as u32,
        to: to as u32,
        first: pieces.start as u32,
        pieces: pieces.len() as u32,
        skew: (start % PIECE) as u32,
    }
}

/// The offsets of piece `i` of `span` that lie in the span, for a copy of
/// `len` bytes of title memory from `start` on: what is fetched and merged
/// of a piece the compare found differing.
fn card_piece_of(start: usize, len: usize, span: &CardSpan, i: u32) -> (usize, usize) {
    let (lo, hi) = piece_at(start, len, (span.first + i) as usize);
    (lo.max(span.from as usize), hi.min(span.to as usize))
}

/// The offsets [`Shadow::card_hashed`] gives, for a card's buffer of `size`
/// bytes for title memory from `start` on.
fn card_hashed_of(start: usize, size: usize, piece: usize) -> (usize, usize) {
    let (lo, hi) = piece_at(start, size, piece);
    (lo & !15, hi.next_multiple_of(16))
}

/// Pieces of `ranges` as sorted disjoint runs (`from`/`to` are piece-aligned
/// bounds, unused by sync rehash passes).
fn card_piece_runs_of(start: usize, len: usize, ranges: &[(usize, usize)]) -> Vec<CardSpan> {
    if ranges.is_empty() || len == 0 {
        return Vec::new();
    }
    let first_base = start / PIECE;
    let total_pieces = (start + len - 1) / PIECE - first_base + 1;
    let words = total_pieces.div_ceil(64);
    let mut bits = vec![0u64; words];
    for &(a, b) in ranges {
        let to = b.min(len);
        if to == 0 {
            continue;
        }
        let from = a.min(to - 1);
        let p0 = (start + from) / PIECE - first_base;
        let p1 = (start + to - 1) / PIECE - first_base;
        if p0 == p1 {
            bits[p0 / 64] |= 1u64 << (p0 & 63);
        } else {
            let w0 = p0 / 64;
            let w1 = p1 / 64;
            if w0 == w1 {
                let count = p1 - p0 + 1;
                let mask = if count == 64 { u64::MAX } else { ((1u64 << count) - 1) << (p0 & 63) };
                bits[w0] |= mask;
            } else {
                bits[w0] |= u64::MAX << (p0 & 63);
                for w in &mut bits[w0 + 1..w1] {
                    *w = u64::MAX;
                }
                let tail = (p1 & 63) + 1;
                bits[w1] |= if tail == 64 { u64::MAX } else { (1u64 << tail) - 1 };
            }
        }
    }
    let skew = (start % PIECE) as u32;
    let mut out = Vec::new();
    let mut run_start: Option<usize> = None;
    let emit = |out: &mut Vec<CardSpan>, s: usize, end: usize| {
        let (lo, _) = piece_at(start, len, s);
        let (_, hi) = piece_at(start, len, end - 1);
        out.push(CardSpan {
            from: lo as u32,
            to: hi as u32,
            first: s as u32,
            pieces: (end - s) as u32,
            skew,
        });
    };
    for (wi, &word) in bits.iter().enumerate() {
        let base = wi * 64;
        if word == 0 {
            if let Some(s) = run_start.take() {
                emit(&mut out, s, base);
            }
            continue;
        }
        if word == u64::MAX {
            if run_start.is_none() {
                run_start = Some(base);
            }
            continue;
        }
        let mut rem = word;
        while rem != 0 {
            let tz = rem.trailing_zeros() as usize;
            let ones = (rem >> tz).trailing_ones() as usize;
            let seg_lo = base + tz;
            let seg_hi = seg_lo + ones;
            match run_start {
                Some(s) if seg_lo == base => {
                    if seg_hi < base + 64 {
                        emit(&mut out, s, seg_hi);
                        run_start = None;
                    }
                }
                Some(s) => {
                    emit(&mut out, s, base);
                    if seg_hi == base + 64 {
                        run_start = Some(seg_lo);
                    } else {
                        emit(&mut out, seg_lo, seg_hi);
                        run_start = None;
                    }
                }
                None => {
                    if seg_hi == base + 64 {
                        run_start = Some(seg_lo);
                    } else {
                        emit(&mut out, seg_lo, seg_hi);
                    }
                }
            }
            if tz + ones >= 64 {
                break;
            }
            rem &= u64::MAX << (tz + ones);
        }
    }
    if let Some(s) = run_start {
        emit(&mut out, s, total_pieces);
    }
    out
}

#[cfg(test)]
mod card_tests {
    use super::{CardSpan, PIECE, card_hashed_of, card_piece_of, card_piece_runs_of, card_span_of, joined, joined_piece_runs};

    #[test]
    fn card_piece_runs_bitset_matches_joined_piece_runs() {
        let check = |start: usize, len: usize, ranges: &[(usize, usize)]| {
            let want: Vec<(u32, u32)> = joined_piece_runs(
                ranges
                    .iter()
                    .filter_map(|&(a, b)| {
                        let to = b.min(len);
                        (to > 0).then(|| card_span_of(start, a.min(to - 1), to))
                    })
                    .collect(),
            )
            .into_iter()
            .map(|s| (s.first, s.pieces))
            .collect();
            let got: Vec<(u32, u32)> = card_piece_runs_of(start, len, ranges)
                .into_iter()
                .map(|s| (s.first, s.pieces))
                .collect();
            assert_eq!(got, want, "start={start:#x} len={len:#x} ranges={ranges:?}");
        };

        let start = 0x1000_1234usize;
        let len = PIECE * 200 + 777;
        check(
            start,
            len,
            &[
                (0, 16),
                (PIECE * 63 - 10, PIECE * 65 + 20),
                (PIECE * 66, PIECE * 135),
                (PIECE * 199, len + 1024),
                (PIECE * 3, PIECE * 3 + 4),
                (PIECE * 4, PIECE * 4 + 4),
                (PIECE * 3 + 12, PIECE * 3 + 16),
            ],
        );
        assert!(card_piece_runs_of(start, len, &[]).is_empty());
        assert!(card_piece_runs_of(start, 0, &[(0, 16)]).is_empty());
        assert!(card_piece_runs_of(start, len, &[(0, 0), (16, 0)]).is_empty());

        // `skew == 0`, `total_pieces % 64 == 0` with last bit set, full 64-bit
        // single-word run (`count == 64`), and odd `a >= b` / `a >= len` inputs.
        check(0x2000_0000, PIECE * 128, &[(0, PIECE * 64), (PIECE * 127, PIECE * 128)]);
        check(0x2000_0000, PIECE * 64, &[(0, PIECE * 64)]);
        check(0x2000_0000, PIECE * 64, &[(PIECE * 10, PIECE * 5), (PIECE * 90, PIECE * 99), (0, 0)]);

        // Fixed-seed randomized parity against `card_span_of` + `joined_piece_runs`.
        let mut rng = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng as usize
        };
        for &(s, l) in &[
            (0x1000_0000usize, PIECE * 64),
            (0x1000_0000, PIECE * 128),
            (0x1000_1234, PIECE * 127 + 1),
            (0x1000_fff0, PIECE * 193 + 33),
            (0x0, PIECE * 3),
        ] {
            for _ in 0..32 {
                let n = next() % 24;
                let mut ranges = Vec::with_capacity(n);
                for _ in 0..n {
                    let a = next() % (l + PIECE * 2);
                    let b = match next() % 6 {
                        0 => a.saturating_add(next() % (PIECE * 80) + 1),
                        1 => next() % (l + PIECE * 2) + 1,
                        _ => a.saturating_add(next() % (PIECE * 3) + 1),
                    };
                    ranges.push((a, b));
                }
                check(s, l, &ranges);
            }
        }
    }

    /// Joined runs hold every piece of the runs given, once, and no other.
    #[test]
    fn piece_runs_join_without_losing_or_adding_pieces() {
        let run = |first: u32, pieces: u32| CardSpan {
            from: first * 65536,
            to: (first + pieces) * 65536,
            first,
            pieces,
            skew: 7,
        };
        let runs = vec![run(40, 1), run(3, 2), run(4, 1), run(5, 3), run(40, 1), run(9, 1), run(41, 2), run(100, 1)];
        let mut wanted: Vec<u32> = runs.iter().flat_map(|r| r.first..r.first + r.pieces).collect();
        wanted.sort_unstable();
        wanted.dedup();
        let joined = joined_piece_runs(runs);
        let got: Vec<u32> = joined.iter().flat_map(|r| r.first..r.first + r.pieces).collect();
        assert_eq!(got, wanted);
        assert_eq!(joined.iter().map(|r| (r.first, r.pieces)).collect::<Vec<_>>(), [(3, 5), (9, 1), (40, 3), (100, 1)]);
        assert!(joined.iter().all(|r| r.skew == 7));
        assert!(joined_piece_runs(Vec::new()).is_empty());
    }

    #[test]
    fn joined_in_place_handles_sorted_and_unsorted_ranges() {
        assert_eq!(joined(Vec::new()), Vec::new());
        assert_eq!(joined(vec![(4, 8)]), vec![(4, 8)]);
        assert_eq!(joined(vec![(0, 4), (4, 8), (12, 16), (14, 20)]), vec![(0, 8), (12, 20)]);
        assert_eq!(joined(vec![(20, 24), (4, 8), (6, 12), (24, 28), (0, 2)]), vec![(0, 2), (4, 12), (20, 28)]);
    }

    /// The offsets the compare's shader takes for a piece (`CARD_COMPARE`
    /// in host.rs), before it widens them to 16 bytes.
    fn shader_piece(span: &CardSpan, i: u32) -> (u32, u32) {
        let piece = span.first + i;
        let lo = piece * 65536;
        let lo = if lo > span.skew { lo - span.skew } else { 0 };
        let hi = (piece + 1) * 65536 - span.skew;
        (lo.max(span.from), hi.min(span.to))
    }

    /// The pieces of a span cover it without gaps, and the shader's
    /// arithmetic names the same bytes as ours.
    #[test]
    fn the_shader_and_the_merge_cut_the_same_pieces() {
        for start in [0usize, 4096, PIECE - 16, PIECE, 3 * PIECE + 0x1f00, 0xd_b790_df00] {
            let len = 5 * PIECE + 4096;
            for (from, to) in [(0, len), (0, 1), (16, PIECE), (PIECE - 4, PIECE + 4), (2 * PIECE, len), (12345, 4 * PIECE + 7)] {
                let span = card_span_of(start, from, to);
                let mut at = from;
                for i in 0..span.pieces {
                    let (lo, hi) = card_piece_of(start, len, &span, i);
                    assert_eq!(lo, at, "{start:#x} {from} {to} piece {i}");
                    assert!(hi > lo && hi - lo <= PIECE);
                    assert_eq!(shader_piece(&span, i), (lo as u32, hi as u32), "{start:#x} {from} {to} piece {i}");
                    at = hi;
                }
                assert_eq!(at, to, "{start:#x} {from} {to}");
            }
        }
    }

    /// Changed ranges are joined where they overlap or touch, and only there.
    /// What is fetched of a piece to hash it is what the shader hashes.
    #[test]
    fn a_piece_is_hashed_here_as_on_the_card() {
        for start in [0usize, 0x10_0000, 0xd_5edb_c780, 0x12_3456_7008] {
            for size in [1usize << 16, 5 << 16, 0x20_0000] {
                let span = card_span_of(start, 0, size);
                for i in 0..span.pieces {
                    // As `CARD_COMPARE` has it.
                    let (piece, skew, size) = (span.first + i, span.skew, size as u32);
                    let lo = (piece * 65536).saturating_sub(skew);
                    let hi = ((piece + 1) * 65536 - skew).min(size);
                    let shader = (lo & !15, (hi + 15) & !15);
                    let here = card_hashed_of(start, size as usize, piece as usize);
                    assert_eq!((here.0 as u32, here.1 as u32), shader, "start {start:#x} size {size:#x} piece {piece}");
                }
            }
        }
    }

    #[test]
    fn ranges_join_where_they_touch() {
        assert_eq!(joined(vec![(8, 12), (0, 4), (4, 6), (10, 20), (30, 31)]), [(0, 6), (8, 20), (30, 31)]);
        assert!(joined(Vec::new()).is_empty());
    }
}

/// Whether the copy-back of what shaders wrote runs on a thread of its own,
/// beside the submitting thread and outside the submission lock
/// (`VICTORY_RELAY=1` or `2`; on by default, at `2`; `0` turns it off; not with kept snapshots,
/// [`keeps`]). `crate::host::relay` says what it does; here it changes
/// what a copy keeps:
///
/// - the ranges shaders may be writing are counted per submission
///   ([`Flights`]): a range two flights declared stays closed to refreshes
///   until both have been copied back;
/// - the merge of what the card wrote never stores into memory the card
///   may be writing ([`merge_piece`]): what it learns goes into title
///   memory and into the copy's reference (the snapshot, or the CPU's side
///   of a copy in the card's memory), under that reference's lock;
/// - what goes up to a copy in the card's memory is numbered
///   ([`card_dirty`]), so that a merge can tell the title's bytes the card
///   had not received from bytes the card wrote.
pub(crate) fn relay() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // On by default (stage 2, `crate::host::relay_exact`); `VICTORY_RELAY=0`
    // turns it off, `=1` asks for the first stage.
    // The crate's own tests run without it unless they ask: several of
    // them look at title memory right after a submission, which the
    // relay's landing thread may still be writing.
    *ON.get_or_init(|| std::env::var("VICTORY_RELAY").map_or(!cfg!(test), |v| v == "1" || v == "2") && !keeps())
}

/// The submission being prepared (its number among those started): what
/// [`Shadow::writing`] counts a declared range for ([`Flights`]).
static PREPARED: AtomicU64 = AtomicU64::new(0);

/// A submission's preparing begins (`crate::host`, under the submission
/// lock).
pub(crate) fn preparing(number: u64) {
    PREPARED.store(number, Ordering::Relaxed);
}

/// With [`relay`]: the number of the last send of changed ranges to the
/// card (`crate::host`'s order of the queue) that every fetch still to be
/// merged came after. Notes of sends up to it are of no use any more.
static RELAY_FETCHED: AtomicU64 = AtomicU64::new(0);

/// A fetch sent after send `number` is the oldest one that may still be
/// merged ([`RELAY_FETCHED`]).
pub(crate) fn relay_fetched(number: u64) {
    RELAY_FETCHED.fetch_max(number, Ordering::AcqRel);
}

/// With [`relay`]: how many submissions that are not copied back yet
/// declared each range shaders may be writing (range, count, the last
/// submission that declared it).
///
/// Without it a range declared by two flights was one entry, and the end
/// of the first flight's copy-back removed it while the second was still
/// writing: the next refresh would have put title bytes over what the
/// second flight's shaders were writing.
#[derive(Default)]
struct Flights(std::collections::HashMap<(usize, usize), (u32, u64)>);

impl Flights {
    /// Submission `number` declares `range`: counted once for it, however
    /// often it declares it.
    fn declare(&mut self, range: (usize, usize), number: u64) {
        let f = self.0.entry(range).or_insert((0, number));
        if f.0 == 0 || f.1 != number {
            *f = (f.0 + 1, number);
        }
    }

    /// One submission that declared `ranges` (each once) is copied back:
    /// the ranges no other submission still holds, in order.
    fn done(&mut self, ranges: &[(usize, usize)]) -> Vec<(usize, usize)> {
        let mut free = Vec::new();
        for range in ranges {
            match self.0.get_mut(range) {
                Some(f) if f.0 > 1 => f.0 -= 1,
                Some(_) => {
                    self.0.remove(range);
                    free.push(*range);
                }
                // Not counted (declared before anything counted): free.
                None => free.push(*range),
            }
        }
        free.sort_unstable();
        free
    }
}

/// The ranges of a copy an **earlier** flight has declared and not landed: a declaration's refill
/// must leave those pieces alone (design sections 148 and 150). Two sources, unioned: the relay's
/// per-range flight counts (a range two unlanded submissions declared, or one whose last declaration
/// was another submission, is still an earlier flight's), and the copy's `pending` ranges with this
/// submission's own `declared` ranges cut out (the fallback for a range the relay did not count).
/// The union matters for a range this submission declares again while an earlier flight still holds
/// it: `pending` holds such a range once (`Shadow::writing` dedups it), so cutting this
/// submission's own ranges out of `pending` alone would hide the earlier flight.
fn ranges_held_before(
    current: u64,
    flights: impl IntoIterator<Item = ((usize, usize), (u32, u64))>,
    pending: &[(usize, usize)],
    declared: &[(usize, usize)],
) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> =
        flights.into_iter().filter(|&(_, (count, last))| count > 1 || last != current).map(|(range, _)| range).collect();
    // This submission's own declared ranges, merged: the parts of `pending` they do not cover are
    // an earlier flight's.
    let mut own: Vec<(usize, usize)> = declared.iter().copied().filter(|&(a, b)| a < b).collect();
    own.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (a, b) in own {
        match merged.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    for &(pa, pb) in pending {
        let mut at = pa;
        for &(oa, ob) in &merged {
            if ob <= at {
                continue;
            }
            if oa >= pb {
                break;
            }
            if oa > at {
                out.push((at, oa.min(pb)));
            }
            at = at.max(ob);
            if at >= pb {
                break;
            }
        }
        if at < pb {
            out.push((at, pb));
        }
    }
    out
}

/// The relay's merge of a stretch of a copy ([`relay`]). `now` is what the
/// card's memory holds, read once; `held` is the copy's reference for the
/// stretch (its snapshot, or the CPU's side of a copy in the card's
/// memory): what the card's memory held when it was last looked at;
/// `title` is title memory as just read. Every byte the card changed
/// (`now` differs from `held`) goes into `title` and into `held`; every
/// other byte of both stays as it is, so a byte the title wrote and the
/// card did not keeps the title's value. Whether `title` changed.
///
/// Nothing is stored into `now`'s source: the card may be writing it for a
/// later flight at this moment, and a store there, even of the value just
/// read, could undo that write. (The merge of a waited-for submission
/// stores every byte of a differing stretch back into the copy.)
fn merge_piece(now: &[u8], held: &mut [u8], title: &mut [u8]) -> bool {
    let mut differs = 0u8;
    for ((n, h), t) in now.iter().zip(held.iter_mut()).zip(title.iter_mut()) {
        let wrote = if *n != *h { 0xffu8 } else { 0 };
        let merged = (*t & !wrote) | (*n & wrote);
        differs |= merged ^ *t;
        *t = merged;
        *h = (*h & !wrote) | (*n & wrote);
    }
    differs != 0
}

#[cfg(test)]
mod ranges_held_before_tests {
    use super::ranges_held_before;

    /// An earlier flight that declared the very same range is named by the relay's counts even
    /// though `pending` holds the range once (design section 150); a range only this submission
    /// declares is not named, and a partial overlap is named through the pending fallback.
    #[test]
    fn an_earlier_flight_is_named_for_exact_repeats_and_overlaps() {
        let current = 7u64;
        let flights = vec![
            (((100usize, 200usize), (2u32, 7u64))),
            (((300, 400), (1, 6))),
            (((500, 600), (1, 7))),
            (((700, 800), (3, 5))),
        ];
        let pending = vec![(100usize, 200usize), (500, 600), (700, 800), (900, 1000), (1100, 1200)];
        let declared = vec![(500usize, 600usize), (900, 1000), (100, 200), (1100, 1200)];
        let got = ranges_held_before(current, flights.clone(), &pending, &declared);
        let has = |r: (usize, usize)| got.contains(&r);
        assert!(has((100, 200)), "an exact repeat of a range an earlier flight holds");
        assert!(has((300, 400)), "a range only an earlier flight holds");
        assert!(has((700, 800)), "a range held by two earlier flights");
        assert!(!has((500, 600)), "this submission's own range");
        assert!(!has((900, 1000)), "this submission's own pending range");
        assert!(!has((1100, 1200)), "this submission's own range, no earlier flight");
        assert!(!has((100, 100)), "nothing of a range's own declared span is named as earlier");
        // A range this submission's declaration covers only in part: the rest is an earlier
        // flight's and is named (the pending fallback, no relay count for it).
        let partial_pending = vec![(2000usize, 2200usize), (2300, 2400)];
        let partial_declared = vec![(2100usize, 2250)];
        let got = ranges_held_before(current, Vec::new(), &partial_pending, &partial_declared);
        assert!(got.contains(&(2000, 2100)), "the earlier flight's part before the declaration");
        assert!(!got.contains(&(2100, 2250)), "the declaration's own part is not earlier");
        assert!(got.contains(&(2300, 2400)), "a pending range this declaration does not cover");
    }
}
/// `[from, to)` without the ranges of `skip`, in order.
fn outside(from: usize, to: usize, mut skip: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    skip.sort_unstable();
    let mut out = Vec::new();
    let mut at = from;
    for (a, b) in skip {
        if b <= at {
            continue;
        }
        if a >= to {
            break;
        }
        if a > at {
            out.push((at, a));
        }
        at = at.max(b);
    }
    if at < to {
        out.push((at, to));
    }
    out
}

/// `[from, to)` without the sorted, non-overlapping ranges of `skip`, written
/// into `out` as offsets relative to `from`.
fn outside_sorted_into(from: usize, to: usize, skip: &[(usize, usize)], out: &mut Vec<(usize, usize)>) {
    out.clear();
    let mut at = from;
    let first = skip.partition_point(|&(_, b)| b <= from);
    for &(a, b) in &skip[first..] {
        if a >= to {
            break;
        }
        if a > at {
            out.push((at - from, a - from));
        }
        at = at.max(b);
    }
    if at < to {
        out.push((at - from, to - from));
    }
}

fn push_dirty_runs(dirty: &mut Vec<(usize, usize)>, runs: impl IntoIterator<Item = (usize, usize)>) {
    for (from, to) in runs {
        if from >= to {
            continue;
        }
        match dirty.last_mut() {
            Some(last) if from <= last.1 && to >= last.0 => *last = (last.0.min(from), last.1.max(to)),
            _ => dirty.push((from, to)),
        }
    }
}

#[cfg(test)]
mod relay_tests {
    use super::{Flights, changed_runs, joined, merge_piece, outside, outside_sorted_into, push_dirty_runs};

    #[test]
    fn outside_sorted_into_matches_outside() {
        let raw = vec![(150, 200), (50, 120), (110, 140), (260, 300), (20, 40)];
        let sorted = joined(raw.clone());
        let mut out = Vec::new();
        for (from, to) in [(0, 320), (40, 260), (100, 210), (140, 150), (300, 400)] {
            outside_sorted_into(from, to, &sorted, &mut out);
            let expected: Vec<(usize, usize)> = outside(from, to, raw.clone())
                .into_iter()
                .map(|(a, b)| (a - from, b - from))
                .collect();
            assert_eq!(out, expected, "range {from}..{to}");
        }
        outside_sorted_into(64, 128, &[], &mut out);
        assert_eq!(out, vec![(0, 64)]);
    }

    #[test]
    fn push_dirty_runs_coalesces_adjacent_and_overlapping_ranges() {
        let mut dirty = Vec::new();
        push_dirty_runs(&mut dirty, [(10, 20), (20, 30), (25, 40), (50, 50), (60, 70), (55, 65)]);
        assert_eq!(dirty, vec![(10, 40), (55, 70)]);
    }

    /// A range two flights declared is free only when both are done, in
    /// either order; a submission that declares it many times counts once.
    #[test]
    fn a_range_stays_closed_until_every_flight_that_declared_it_is_done() {
        let (a, b) = ((0x1000, 0x2000), (0x1800, 0x3000));
        let mut flights = Flights::default();
        for _ in 0..3 {
            flights.declare(a, 7);
        }
        flights.declare(b, 7);
        flights.declare(a, 8);
        // Flight 7 lands: `a` is still flight 8's, `b` was only flight 7's.
        assert_eq!(flights.done(&[a, b]), vec![b]);
        // Declared again meanwhile by a third.
        flights.declare(a, 9);
        assert_eq!(flights.done(&[a]), vec![]);
        assert_eq!(flights.done(&[a]), vec![a]);
        assert!(flights.0.is_empty());
        // The later flight first: the same.
        flights.declare(a, 1);
        flights.declare(a, 2);
        assert_eq!(flights.done(&[a]), vec![]);
        assert_eq!(flights.done(&[a]), vec![a]);
        // A range never counted is free at once.
        assert_eq!(flights.done(&[b]), vec![b]);
    }

    /// The merge moves exactly the bytes the card changed, into title
    /// memory and into the reference, and stores nothing else.
    #[test]
    fn the_merge_stores_only_what_the_card_changed() {
        let held0: Vec<u8> = (0..200u32).map(|i| (i * 5 + 1) as u8).collect();
        let mut now = held0.clone();
        for at in [0usize, 3, 4, 5, 64, 199] {
            now[at] ^= 0x33;
        }
        // The title wrote other bytes meanwhile, and one the card wrote too.
        let mut title = held0.clone();
        for at in [1usize, 5, 100] {
            title[at] = 0xee;
        }
        let title0 = title.clone();
        let mut held = held0.clone();
        assert!(merge_piece(&now, &mut held, &mut title));
        for at in 0..200 {
            if now[at] != held0[at] {
                assert_eq!((title[at], held[at]), (now[at], now[at]), "the card's byte at {at}");
            } else {
                assert_eq!((title[at], held[at]), (title0[at], held0[at]), "untouched at {at}");
            }
        }
        // Again with nothing new: nothing changes and nothing is reported.
        let (title1, held1) = (title.clone(), held.clone());
        assert!(!merge_piece(&now, &mut held, &mut title));
        assert_eq!((title, held), (title1, held1));
    }

    #[test]
    fn ranges_are_cut_out() {
        assert_eq!(outside(10, 50, vec![]), vec![(10, 50)]);
        assert_eq!(outside(10, 50, vec![(0, 10), (50, 60)]), vec![(10, 50)]);
        assert_eq!(outside(10, 50, vec![(30, 35), (0, 12), (34, 40), (48, 99)]), vec![(12, 30), (40, 48)]);
        assert_eq!(outside(10, 50, vec![(0, 99)]), vec![]);
    }

    /// A model of a copy in the PC's memory under the relay: the card
    /// writes `copy` directly; `snap` is the snapshot; `title` is title
    /// memory. Flight A and flight B declare overlapping ranges and both
    /// are in the air; the title's CPU writes in between and its bytes are
    /// put in beside the flights' (`merge_under_writes`: into the copy and
    /// the snapshot); A lands while B is still writing; then B lands.
    #[test]
    fn two_flights_overlapping_ranges_and_a_cpu_write_in_between() {
        const N: usize = 64;
        let base: Vec<u8> = (0..N as u32).map(|i| i as u8).collect();
        let (mut copy, mut title) = (base.clone(), base.clone());
        // A declares [0, 40), B declares [24, 64): each byte's snapshot is
        // taken when the first range that holds it is declared.
        let (a, b) = ((0usize, 40usize), (24usize, 64usize));
        let mut snap = base.clone();
        // The card runs A: writes 4..12 and 30..34.
        for at in (4..12).chain(30..34) {
            copy[at] = 0xa0;
        }
        // The title's CPU writes 8..10 (over A's bytes), 20 and 50, after
        // A's refresh: the next submission's preparing finds them against
        // the snapshot and puts them in, into the copy and the snapshot.
        for at in [8usize, 9, 20, 50] {
            title[at] = 0x77;
        }
        for (at, n) in changed_runs(&title, &snap) {
            copy[at..at + n].copy_from_slice(&title[at..at + n]);
            snap[at..at + n].copy_from_slice(&title[at..at + n]);
        }
        // The card starts B: it has written 32..36 so far, over A's 32..34.
        for at in 32..36 {
            copy[at] = 0xb0;
        }
        // A lands (B still on the card): its range is merged. The copy is
        // read once and not written.
        let seen = copy.clone();
        {
            let mut t = title[a.0..a.1].to_vec();
            assert!(merge_piece(&seen[a.0..a.1], &mut snap[a.0..a.1], &mut t));
            title[a.0..a.1].copy_from_slice(&t);
        }
        assert_eq!(copy, seen, "the merge stores nothing into the copy");
        // A's bytes are in title memory, except where the title wrote
        // after A's shaders did (8, 9: the title's); B's first bytes came
        // along; nothing of B's range beyond A's was touched.
        for at in (4..8).chain(10..12).chain(30..32) {
            assert_eq!(title[at], 0xa0, "A's byte at {at}");
        }
        assert_eq!((title[8], title[9], title[20], title[50]), (0x77, 0x77, 0x77, 0x77));
        for at in 32..36 {
            assert_eq!(title[at], 0xb0, "B's byte so far at {at}");
        }
        // The card finishes B: 36..44.
        for at in 36..44 {
            copy[at] = 0xb1;
        }
        // The title's CPU writes 40 after B's shader did: found against
        // the snapshot at the next preparing, which is before B lands.
        title[40] = 0x55;
        for (at, n) in changed_runs(&title[b.0..b.1], &snap[b.0..b.1]) {
            let at = at + b.0;
            copy[at..at + n].copy_from_slice(&title[at..at + n]);
            snap[at..at + n].copy_from_slice(&title[at..at + n]);
        }
        // B lands.
        let seen = copy.clone();
        {
            let mut t = title[b.0..b.1].to_vec();
            assert!(merge_piece(&seen[b.0..b.1], &mut snap[b.0..b.1], &mut t));
            title[b.0..b.1].copy_from_slice(&t);
        }
        // B's results are there, never replaced by A's older ones.
        for at in 32..36 {
            assert_eq!(title[at], 0xb0);
        }
        for at in (36..40).chain(41..44) {
            assert_eq!(title[at], 0xb1, "B's byte at {at}");
        }
        assert_eq!(title[40], 0x55, "the title wrote it last");
        // In the declared ranges the copy, the snapshot and title memory
        // now agree byte for byte: nothing is left to hand back, and
        // nothing was lost.
        assert_eq!(copy[a.0..b.1], title[a.0..b.1]);
        assert_eq!(snap[a.0..b.1], title[a.0..b.1]);
        // A third merge finds nothing.
        let mut t = title.clone();
        assert!(!merge_piece(&copy, &mut snap, &mut t));
    }

    /// A model of a copy in the card's memory under the relay: `card` is
    /// the card's side, `cpu` the CPU's side, `title` title memory. The
    /// title's changed bytes go into the CPU's side at once and up to the
    /// card with a later send; pieces fetched before that send must not
    /// take the card's older bytes there for something the card wrote.
    #[test]
    fn title_bytes_not_yet_on_the_card_are_not_taken_for_shader_writes() {
        const N: usize = 48;
        let base: Vec<u8> = (0..N as u32).map(|i| (i + 100) as u8).collect();
        let (mut card, mut cpu, mut title) = (base.clone(), base.clone(), base.clone());
        // Flight A's shaders write 10..14 on the card.
        for at in 10..14 {
            card[at] = 0xa0;
        }
        // The title's CPU writes 12 (over A's) and 30; the preparing of
        // the next submission puts both into the CPU's side and notes them
        // to go up (send 5). They are not on the card yet.
        title[12] = 0x77;
        title[30] = 0x78;
        let mut noted = Vec::new();
        for (at, n) in changed_runs(&title, &cpu) {
            cpu[at..at + n].copy_from_slice(&title[at..at + n]);
            noted.push((at, at + n, 5u64));
        }
        // A's pieces are fetched after send 4, before send 5: the fetch
        // holds A's bytes and the card's old bytes at 12 and 30.
        let fetched = card.clone();
        let fetched_after = 4u64;
        // Send 5 goes up behind it.
        for &(a, b, _) in &noted {
            card[a..b].copy_from_slice(&cpu[a..b]);
        }
        // The merge leaves out what went up after the fetch.
        let skip: Vec<(usize, usize)> = noted.iter().filter(|s| s.2 > fetched_after).map(|s| (s.0, s.1)).collect();
        let mut changed = false;
        for (a, b) in outside(0, N, skip) {
            let mut t = title[a..b].to_vec();
            changed |= merge_piece(&fetched[a..b], &mut cpu[a..b], &mut t);
            title[a..b].copy_from_slice(&t);
        }
        assert!(changed);
        // A's bytes arrived; the title's two writes stand, in title memory
        // and on both sides of the copy.
        for at in [10usize, 11, 13] {
            assert_eq!((title[at], cpu[at]), (0xa0, 0xa0));
        }
        assert_eq!((title[12], cpu[12], card[12]), (0x77, 0x77, 0x77));
        assert_eq!((title[30], cpu[30], card[30]), (0x78, 0x78, 0x78));
        assert_eq!(card, cpu);
        assert_eq!(card, title);
        // Without the leaving out, the card's old byte at 30 would have
        // been taken for a shader write and put over the title's.
        let mut wrong_title = title.clone();
        let mut wrong_cpu = cpu.clone();
        merge_piece(&fetched, &mut wrong_cpu, &mut wrong_title);
        assert_eq!(wrong_title[30], base[30]);
    }
}

/// Snapshot memory kept for reuse (already touched, so no page faults).
static POOL: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());

/// An empty buffer with room for `n` bytes, from the pool if it has one
/// of about that size: a small copy's snapshot took the 174 MB buffer kept
/// for the big heap's, which then got another, until eight of them were
/// reserved (1.4 GB in run 24).
fn pooled(n: usize) -> Vec<u8> {
    let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
    let most = n.saturating_mul(4).max(1 << 20);
    let fit = pool
        .iter()
        .enumerate()
        .filter(|(_, v)| v.capacity() >= n && v.capacity() <= most)
        .min_by_key(|(_, v)| v.capacity())
        .map(|(i, _)| i);
    let mut v = match fit {
        Some(i) => pool.swap_remove(i),
        None => Vec::with_capacity(n),
    };
    v.clear();
    v
}

/// How many snapshot buffers are kept (`VICTORY_SNAPSHOT_POOL`; `8`: as
/// before).
///
/// A frame gives some 330 ranges of copies in the PC's memory to shaders, and
/// most are of copies of their own; with two or three frames in the air eight
/// buffers were the eight largest, and every other snapshot was memory fresh
/// from the kernel and given back to it: 11 % of the submitting thread in the
/// opening (profile cpu-1: `NtAllocateVirtualMemory` under
/// [`Shadow::writing`]), and the page faults of filling it.
fn snapshots_kept() -> usize {
    static MOST: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *MOST.get_or_init(|| std::env::var("VICTORY_SNAPSHOT_POOL").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1024))
}

/// Returns a snapshot buffer to the pool: at most [`snapshots_kept`] kept,
/// the largest, and of those the largest one and the next ones up to `KEPT`
/// bytes in all.
fn give_back(v: Vec<u8>) {
    const KEPT: usize = 512 << 20;
    // An explicit LowSpec cap is strict, including the largest idle snapshot.
    // Without it the original retention rule (including one oversized buffer) remains.
    static CAP: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    let cap = *CAP.get_or_init(|| {
        std::env::var("VICTORY_LOWSPEC_SNAPSHOT_MB")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .map(|mb| mb.min(512) << 20)
    });
    let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
    pool.push(v);
    pool.sort_by_key(|v| std::cmp::Reverse(v.capacity()));
    let (mut kept, mut total) = (0, 0usize);
    for v in pool.iter().take(snapshots_kept()) {
        total = total.saturating_add(v.capacity());
        if cap.map_or(kept > 0 && total > KEPT, |cap| total > cap) {
            break;
        }
        kept += 1;
    }
    // (Given back to the kernel without the lock: milliseconds.)
    let gone = pool.split_off(kept);
    drop(pool);
    drop(gone);
}

const NOT_WATCHED: u8 = 2;
/// Watched, not by the kernel but by the guards, when last asked about.
const GUARDED: u8 = 3;

// Fixed-size equality compiles to two SIMD comparisons on Windows x64.
// Only the first or last unequal chunk needs a byte-wise search.
const DIFF_CHUNK: usize = 32;

/// Where `a` and `b` first differ within their common length.
fn first_difference(a: &[u8], b: &[u8]) -> Option<usize> {
    let len = a.len().min(b.len());
    let (a_chunks, a_tail) = a[..len].as_chunks::<DIFF_CHUNK>();
    let (b_chunks, b_tail) = b[..len].as_chunks::<DIFF_CHUNK>();
    let (offset, a, b) = match a_chunks.iter().zip(b_chunks).position(|(x, y)| x != y) {
        Some(i) => (i * DIFF_CHUNK, &a_chunks[i][..], &b_chunks[i][..]),
        None => (len - a_tail.len(), a_tail, b_tail),
    };
    a.iter().zip(b).position(|(x, y)| x != y).map(|i| offset + i)
}

/// Where `a` and `b` last differ within their common length.
fn last_difference(a: &[u8], b: &[u8]) -> Option<usize> {
    let len = a.len().min(b.len());
    let (a_chunks, a_tail) = a[..len].as_chunks::<DIFF_CHUNK>();
    let (b_chunks, b_tail) = b[..len].as_chunks::<DIFF_CHUNK>();
    if let Some(i) = a_tail.iter().zip(b_tail).rposition(|(x, y)| x != y) {
        return Some(len - a_tail.len() + i);
    }
    let chunk = a_chunks.iter().zip(b_chunks).rposition(|(x, y)| x != y)?;
    a_chunks[chunk]
        .iter()
        .zip(&b_chunks[chunk])
        .rposition(|(x, y)| x != y)
        .map(|i| chunk * DIFF_CHUNK + i)
}

/// Cut backwards to a piece boundary inside the span being scanned. The
/// first cut of a span that does not start on a piece is the span's start:
/// subtracting its offset into the piece would run below it (and wrap).
fn scan_boundary(start: usize, from: usize, at: usize) -> usize {
    at.saturating_sub((start + at) % PIECE).max(from)
}

#[cfg(test)]
mod difference_tests {
    use super::{PIECE, first_difference, last_difference, scan_boundary};

    #[test]
    fn unaligned_parallel_scan_covers_the_first_piece() {
        let span = 48 << 20;
        for start in [0, 1, 31, PIECE - 1] {
            for from in [0, 1, 31, PIECE - 1, PIECE + 3] {
                let end = from + span;
                let cuts = [
                    scan_boundary(start, from, from),
                    scan_boundary(start, from, from + span / 3),
                    scan_boundary(start, from, from + 2 * span / 3),
                    end,
                ];
                assert_eq!(cuts[0], from);
                assert!(cuts.windows(2).all(|pair| pair[0] < pair[1]));
                assert_eq!((start + cuts[1]) % PIECE, 0);
                assert_eq!((start + cuts[2]) % PIECE, 0);
            }
        }
    }

    /// The chunk searches agree with a byte-wise scan across chunk boundaries.
    #[test]
    fn differences_are_found_as_byte_by_byte() {
        let base: Vec<u8> = (0..98u32).map(|i| (i * 7 + 3) as u8).collect();
        for len in [0, 1, 31, 32, 33, 63, 64, 65, 97] {
            let a = &base[1..1 + len];
            let same = a.to_vec();
            assert_eq!(first_difference(&same, a), None);
            assert_eq!(last_difference(&same, a), None);
            for at in 0..len {
                for other in at..len {
                    let mut b = a.to_vec();
                    b[at] ^= 0x80;
                    b[other] ^= 0x01;
                    let first = a.iter().zip(&b).position(|(x, y)| x != y);
                    let last = a.iter().zip(&b).rposition(|(x, y)| x != y);
                    assert_eq!(first_difference(a, &b), first, "{len} {at} {other}");
                    assert_eq!(last_difference(a, &b), last, "{len} {at} {other}");
                }
            }
        }
    }

    #[test]
    fn differences_ignore_bytes_past_the_shorter_slice() {
        let a = [0; 65];
        let mut b = [0; 67];
        b[65] = 1;
        assert_eq!(first_difference(&a, &b), None);
        assert_eq!(last_difference(&b, &a), None);
        b[32] = 1;
        b[64] = 1;
        assert_eq!(first_difference(&b, &a), Some(32));
        assert_eq!(last_difference(&a, &b), Some(64));
    }
}

/// The unit shader writes are looked for and put back in.
const PIECE: usize = 64 << 10;

/// Calls `f` with `[from, to)` cut at multiples of [`PIECE`].
fn for_pieces_of(from: usize, to: usize, mut f: impl FnMut(usize, usize)) {
    let mut at = from;
    while at < to {
        let next = ((at / PIECE + 1) * PIECE).min(to);
        f(at, next);
        at = next;
    }
}

/// Copies `len` bytes, on several threads if they are many: a snapshot of
/// the world's big heap is 100-170 MB per submission, 2-4 GB a frame, and
/// one thread copies some 8 GB/s.
///
/// # Safety
/// Both ranges are valid for `len` bytes and do not overlap.
unsafe fn copy_wide(src: *const u8, dst: *mut u8, len: usize) {
    const PER_THREAD: usize = 16 << 20;
    let threads = (len / PER_THREAD).clamp(1, 6);
    if threads == 1 {
        // SAFETY: the caller's.
        unsafe { std::ptr::copy_nonoverlapping(src, dst, len) };
        return;
    }
    let (src, dst, each) = (src as usize, dst as usize, len.div_ceil(threads));
    std::thread::scope(|s| {
        for i in 0..threads {
            let at = (i * each).min(len);
            let n = each.min(len - at);
            s.spawn(move || {
                // SAFETY: a part of the caller's ranges.
                unsafe { std::ptr::copy_nonoverlapping((src + at) as *const u8, (dst + at) as *mut u8, n) };
            });
        }
    });
}

/// Whether the snapshots of a submission's shader-written ranges, and the
/// compare that finds what the shaders wrote, run on several threads
/// across ranges (`VICTORY_WIDE_BACK`; on by default, `0` turns it off).
///
/// Both ran range by range on the submitting thread, a range on several
/// threads only if it was 16 MiB or more. The ranges left on the CPU's side
/// since the big buffers went to the card are small and many: in run 86,
/// 7,024 declared ranges a frame, 375 MB of them compared after the card
/// ran in 563 pieces of work, none of 16 MiB: 51 ms a frame of snapshots
/// and 35 ms of comparing, one thread, bound by one core's memory speed.
///
/// With the switch a submission's snapshots are noted as it is prepared
/// and taken together when its refreshes are done, just before it goes to
/// the card ([`take_snapshots`]), and the compares of everything declared
/// run together after the card ([`find_all`]), both cut into pieces of
/// work of about 1 MiB for a few threads that are kept ([`wide`]). The
/// bytes taken and the bytes compared are the same ones: a range's bytes
/// cannot change between the moment it is declared and the end of the
/// preparing (a declared range is left alone by every refresh, the title's
/// own copies write title memory and not the copy, and the card runs the
/// lists only afterwards).
pub(crate) fn wide_back() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // On by default; `VICTORY_WIDE_BACK=0` turns it off.
    *ON.get_or_init(|| std::env::var_os("VICTORY_WIDE_BACK").is_none_or(|v| v != "0"))
}

type Job = Box<dyn FnOnce() + Send>;

#[derive(Clone, Copy)]
struct ScopedWork(*const (dyn Fn(usize, usize) + Sync));

// SAFETY: `wide_each_scoped` keeps the borrowed closure alive until every
// helper has left `help_scoped` (`running == 0`) and `work` is `None`.
unsafe impl Send for ScopedWork {}

struct ScopedTask {
    work: ScopedWork,
    len: usize,
    grain: usize,
    chunks: usize,
    panicked: bool,
}

struct WorkQueue {
    jobs: std::collections::VecDeque<Job>,
    scoped: Option<ScopedTask>,
    scoped_waiting: bool,
}

/// Threads kept for [`wide`]: what they are to do, and the word that there
/// is something.
struct Workers {
    queue: Mutex<WorkQueue>,
    more: std::sync::Condvar,
    idle: std::sync::Condvar,
    /// How many queued `Job`s there are, for [`spin`].
    there: std::sync::atomic::AtomicUsize,
    /// Unclaimed chunks of the active scoped task (> 0 while work remains).
    scoped_rem: std::sync::atomic::AtomicIsize,
    /// Helpers currently executing the active scoped task.
    scoped_running: AtomicUsize,
    /// How many [`Hot`] stand: while one does, an idle helper waits awake
    /// ([`passes_hot_us`]).
    hot: AtomicUsize,
    /// [`now_us`] of the last job begun or ended, or of the last [`hot`].
    busy_at: AtomicU64,
}

/// Microseconds since the first call (for [`Workers::busy_at`]).
fn now_us() -> u64 {
    static BASE: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    BASE.get_or_init(std::time::Instant::now).elapsed().as_micros() as u64
}

static HOT_US: AtomicU64 = AtomicU64::new(u64::MAX);

/// `VICTORY_PASSES_HOT` (read here; microseconds, `0` by default: off, as
/// before): while a submission is prepared ([`hot`], from its start to its
/// end) the helpers are woken at its start, and an idle one waits awake for
/// the next pass instead of sleeping, up to this long after the last work
/// or the start, giving way to other threads of its core now and then
/// (`yield_now`). A pass then finds them awake, and the waking at the start
/// overlaps the submission's asking and planning. Only when work starts
/// changes, not what is done nor by whom it may be done.
///
/// Measured in the title with `1` (the helpers woken at each submission's
/// start, back asleep soon after; RTX 4090, Ryzen 9 7950X3D, DLSS Quality,
/// the walking route through the first boat mission at the 30 fps cap): the
/// longest frame walking went from 525 to 145 ms, 29.1 to 29.3 fps. Longer
/// values keep cores spinning: in `wide_tests::pass_overhead` 2000 (with the
/// submitting thread also waiting awake at the join) cut a pass's cost
/// beyond its work from 18 to 3 us on an idle machine, but with more
/// threads busy than cores (40 on 32) it grew from 28 to 119 us, the
/// spinning helpers taking the cores the submitting thread and the title
/// need.
pub(crate) fn passes_hot_us() -> u64 {
    let v = HOT_US.load(Ordering::Relaxed);
    if v != u64::MAX {
        return v;
    }
    let v = std::env::var("VICTORY_PASSES_HOT").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    HOT_US.store(v, Ordering::Relaxed);
    v
}

/// Tests and benchmarks: [`passes_hot_us`] (`None`: as the environment
/// says).
#[cfg(test)]
pub(crate) fn set_passes_hot(hot: Option<u64>) {
    HOT_US.store(hot.unwrap_or(u64::MAX), Ordering::Relaxed);
}

/// While held, the helpers of [`wide`] are kept awake ([`passes_hot_us`]).
pub(crate) struct Hot(bool);

/// Keeps the helpers awake for a while ([`passes_hot_us`]): taken where a
/// submission's preparing begins, dropped where it ends.
pub(crate) fn hot() -> Hot {
    if passes_hot_us() == 0 {
        return Hot(false);
    }
    let workers = workers();
    workers.busy_at.store(now_us(), Ordering::Relaxed);
    if workers.hot.fetch_add(1, Ordering::AcqRel) == 0 {
        // Woken now, they are awake when the first pass comes.
        let _queue = workers.queue.lock().unwrap_or_else(|e| e.into_inner());
        workers.more.notify_all();
    }
    Hot(true)
}

impl Drop for Hot {
    fn drop(&mut self) {
        if self.0 {
            workers().hot.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

/// With [`hot`]: whether an idle helper is to stay awake.
fn stay_awake(workers: &Workers) -> bool {
    let most = passes_hot_us();
    most != 0
        && workers.hot.load(Ordering::Acquire) > 0
        && now_us().saturating_sub(workers.busy_at.load(Ordering::Relaxed)) < most
}

/// Waits awake until `there` says so, `VICTORY_WIDE_SPIN` microseconds at
/// most (0, the default: not at all): asleep, a thread is woken in 50 us and
/// more, 95 times a frame.
fn spin(there: impl Fn() -> bool) {
    static MOST: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let most = *MOST.get_or_init(|| std::env::var("VICTORY_WIDE_SPIN").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0));
    spin_for(most, there);
}

/// Waits awake until `there` says so, `most` microseconds at most (0: not at
/// all).
pub(crate) fn spin_for(most: u64, there: impl Fn() -> bool) {
    if most == 0 {
        return;
    }
    let began = std::time::Instant::now();
    while !there() && (began.elapsed().as_micros() as u64) < most {
        for _ in 0..16 {
            std::hint::spin_loop();
        }
    }
}

/// `VICTORY_WAIT_SPIN=<microseconds>` (0, the default: not at all): how long
/// the thread that spread work over helpers ([`wide`], `crate::land`'s
/// pools) waits awake for the last of it before it sleeps.
///
/// Why: that thread is the one a frame waits for (the submitting thread, 50
/// to 54 ms of a 57 ms frame in session 2026-11-28 00:45). It does its own
/// share, and then sleeps until a helper is done with its last piece, which
/// is microseconds away more often than not; woken, it is not running for 50
/// us and more (2 to 4 ms a frame of "woken, not running yet" on the frame's
/// chain, timeline of 2026-11-27). `VICTORY_WIDE_SPIN` keeps the helpers awake
/// too, after every job, on cores the title's threads want; this is the one
/// waiting thread, for a bounded time, and only while helpers are at work.
pub(crate) fn wait_spin() -> u64 {
    static MOST: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MOST.get_or_init(|| {
        let most = std::env::var("VICTORY_WAIT_SPIN").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0u64).min(2000);
        if most > 0 {
            tracing::info!(
                micros = most,
                "the thread that spreads work over helpers waits awake for the last of it (VICTORY_WAIT_SPIN)"
            );
        }
        most
    })
}

/// How many threads are kept for [`wide`]: three eighths of the logical processors, 2 to 8
/// (`VICTORY_WIDE_THREADS=<n>`, 1 to 32, in its place). A quarter of them, 2 to 6, until
/// 2026-11-27: on 16 logical processors 4 threads; with 8, the opening's cutscenes had 13
/// seconds of 256 at 40 ms a frame or more in place of 28, and the stretch in which a scene
/// streams in 38.9 ms a frame in place of 41.6 (runs v5q, v6q; gameplay not measured, the
/// title's own threads want processors there, hence 6 of 16).
fn wide_threads() -> usize {
    static ASKED: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    let asked = *ASKED.get_or_init(|| {
        let n = std::env::var("VICTORY_WIDE_THREADS").ok()?.trim().parse::<usize>().ok()?.clamp(1, 32);
        tracing::info!(n, "threads kept for refreshes on several threads (VICTORY_WIDE_THREADS)");
        Some(n)
    });
    asked.unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get() * 3 / 8).clamp(2, 8))
}

fn run_scoped_helper(workers: &Workers, work: ScopedWork, len: usize, grain: usize, chunks: usize) {
    workers.busy_at.store(now_us(), Ordering::Relaxed);
    let _working = crate::timeline::span("a scoped job for another thread");
    let mut panicked = false;
    loop {
        let prev = workers.scoped_rem.fetch_sub(1, Ordering::Relaxed);
        if prev <= 0 {
            break;
        }
        let chunk_idx = chunks - prev as usize;
        let lo = chunk_idx * grain;
        let hi = (lo + grain).min(len);
        // SAFETY: counted in `scoped_running`, so `wide_each_scoped` has not returned.
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { (*work.0)(lo, hi) }));
        if ran.is_err() {
            panicked = true;
            break;
        }
    }
    workers.busy_at.store(now_us(), Ordering::Relaxed);
    if panicked {
        let mut q = workers.queue.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = q.scoped.as_mut() {
            s.panicked = true;
        }
    }
    if workers.scoped_running.fetch_sub(1, Ordering::AcqRel) == 1 {
        let q = workers.queue.lock().unwrap_or_else(|e| e.into_inner());
        if q.scoped_waiting {
            workers.idle.notify_all();
        }
    }
}

fn workers() -> &'static Workers {
    static WORKERS: std::sync::OnceLock<Workers> = std::sync::OnceLock::new();
    static STARTED: std::sync::Once = std::sync::Once::new();
    let workers = WORKERS.get_or_init(|| Workers {
        queue: Mutex::new(WorkQueue {
            jobs: std::collections::VecDeque::new(),
            scoped: None,
            scoped_waiting: false,
        }),
        more: std::sync::Condvar::new(),
        idle: std::sync::Condvar::new(),
        there: std::sync::atomic::AtomicUsize::new(0),
        scoped_rem: std::sync::atomic::AtomicIsize::new(0),
        scoped_running: AtomicUsize::new(0),
        hot: AtomicUsize::new(0),
        busy_at: AtomicU64::new(0),
    });
    STARTED.call_once(|| {
        for i in 0..wide_threads() {
            let _ = std::thread::Builder::new().name(format!("victory-wide-{i}")).spawn(move || {
                crate::cores::keep_helper_on_fast_cores("victory-wide");
                let mut priority = crate::cores::Priority::new();
                let workers = WORKERS.get().expect("made above");
                enum Pick {
                    Job(Job),
                    Scoped(ScopedWork, usize, usize, usize),
                }
                loop {
                    priority.keep();
                    let pick = 'found: loop {
                        // A little while awake first: the next work comes
                        // within microseconds more often than not.
                        spin(|| workers.there.load(Ordering::Acquire) > 0 || workers.scoped_rem.load(Ordering::Acquire) > 0);
                        // While a submission is prepared: awake until work
                        // comes (`passes_hot_us`).
                        let mut turns = 0u32;
                        while workers.there.load(Ordering::Acquire) == 0
                            && workers.scoped_rem.load(Ordering::Acquire) <= 0
                            && stay_awake(workers)
                        {
                            for _ in 0..32 {
                                std::hint::spin_loop();
                            }
                            turns = turns.wrapping_add(1);
                            if turns.is_multiple_of(16) {
                                std::thread::yield_now();
                            }
                        }
                        let mut q = workers.queue.lock().unwrap_or_else(|e| e.into_inner());
                        loop {
                            if let Some(ref s) = q.scoped
                                && workers.scoped_rem.load(Ordering::Relaxed) > 0
                            {
                                let pick = Pick::Scoped(s.work, s.len, s.grain, s.chunks);
                                workers.scoped_running.fetch_add(1, Ordering::AcqRel);
                                break 'found pick;
                            }
                            if let Some(job) = q.jobs.pop_front() {
                                workers.there.fetch_sub(1, Ordering::AcqRel);
                                break 'found Pick::Job(job);
                            }
                            if stay_awake(workers) {
                                break;
                            }
                            q = workers.more.wait(q).unwrap_or_else(|e| e.into_inner());
                        }
                    };
                    match pick {
                        Pick::Scoped(work, len, grain, chunks) => run_scoped_helper(workers, work, len, grain, chunks),
                        Pick::Job(job) => {
                            workers.busy_at.store(now_us(), Ordering::Relaxed);
                            let _working = crate::timeline::span("a job for another thread");
                            job();
                            workers.busy_at.store(now_us(), Ordering::Relaxed);
                        }
                    }
                }
            });
        }
    });
    workers
}

/// Runs `jobs` on the kept threads and on this one, and returns when all
/// of them are done. The jobs copy and compare memory; they do not panic.
fn wide(jobs: Vec<Job>) {
    if jobs.len() < 2 {
        for job in jobs {
            job();
        }
        return;
    }
    let _wide = crate::timeline::span("work spread over threads");
    drop(Beside(Some(queued(jobs, 1))));
}

/// Jobs left of those [`queued`] put on the kept threads' queue: under the
/// lock, the count waited on, and the same count read without it.
type Left = (Arc<(Mutex<usize>, std::sync::Condvar)>, Arc<std::sync::atomic::AtomicUsize>);

/// Puts `jobs` on the kept threads' queue and wakes them, `here` of them
/// left for this thread to take first.
fn queued(jobs: Vec<Job>, here: usize) -> Left {
    let workers = workers();
    // Helpers woken: one for each job beyond the one this thread takes
    // first, at most all of them. All were woken for every call (4 for 2
    // jobs), and those that found nothing went back to sleep; a helper busy
    // meanwhile looks at the queue before it sleeps again, and this thread
    // takes what nobody took.
    let wake = jobs.len().saturating_sub(here).min(wide_threads());
    let left = Arc::new((Mutex::new(jobs.len()), std::sync::Condvar::new()));
    // Jobs not done yet, for [`wait_spin`]: read without the lock the helpers
    // take when they are done (the count under the lock is the one waited on).
    let undone = Arc::new(std::sync::atomic::AtomicUsize::new(jobs.len()));
    {
        let mut q = workers.queue.lock().unwrap_or_else(|e| e.into_inner());
        for job in jobs {
            let left = left.clone();
            let undone = undone.clone();
            workers.there.fetch_add(1, Ordering::AcqRel);
            q.jobs.push_back(Box::new(move || {
                job();
                undone.fetch_sub(1, Ordering::Release);
                let mut n = left.0.lock().unwrap_or_else(|e| e.into_inner());
                *n -= 1;
                if *n == 0 {
                    left.1.notify_all();
                }
            }));
        }
    }
    if wake >= wide_threads() {
        workers.more.notify_all();
    } else {
        (0..wake).for_each(|_| workers.more.notify_one());
    }
    (left, undone)
}

/// Copies going on on the kept threads while this one does other work.
/// Dropping it waits for them, this thread taking jobs off the queue
/// meanwhile.
pub(crate) struct Beside(Option<Left>);

impl Beside {
    /// Waits for the copies.
    pub(crate) fn join(self) {}
}

impl Drop for Beside {
    fn drop(&mut self) {
        let Some((left, undone)) = self.0.take() else {
            return;
        };
        let workers = workers();
        loop {
            let job = workers.queue.lock().unwrap_or_else(|e| e.into_inner()).jobs.pop_front();
            match job {
                Some(job) => {
                    workers.there.fetch_sub(1, Ordering::AcqRel);
                    job()
                }
                None => break,
            }
        }
        spin_for(wait_spin(), || undone.load(Ordering::Acquire) == 0);
        spin(|| left.0.try_lock().is_ok_and(|n| *n == 0));
        let mut n = left.0.lock().unwrap_or_else(|e| e.into_inner());
        while *n > 0 {
            n = left.1.wait(n).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// `copies` (from, to, bytes: apart) begun on the kept threads; the copies
/// are done when the result is dropped.
pub(crate) fn copy_beside(copies: Vec<(usize, usize, usize)>) -> Beside {
    if copies.is_empty() {
        return Beside(None);
    }
    Beside(Some(queued(copy_jobs(copies, false), 0)))
}

/// [`wide`], for the host's own work on host copies (a submission's
/// refreshes, the merge of what shaders wrote to card copies).
pub(crate) fn wide_run(jobs: Vec<Box<dyn FnOnce() + Send>>) {
    wide(jobs);
}

/// Whether a flush's copies are told they hold nothing new all at once, the
/// write journal read once for all of them ([`nothing_new_all`];
/// `VICTORY_NEW_BATCH=1`, off by default: each on its own, as many on the
/// threads as there are). Each copy is in a flush once, so its own locks are
/// still taken once each, but the journal is not read once a copy.
pub(crate) fn new_batch() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_NEW_BATCH").is_some_and(|v| v == "1"))
}

/// [`Shadow::nothing_new`] of each `(copy, from, to)`, the journal read once
/// ([`new_batch`]).
pub(crate) fn nothing_new_all<'a>(spans: impl Iterator<Item = (&'a Shadow, usize, usize)>) -> Vec<bool> {
    let mut same = Vec::new();
    let mut looks = Vec::new();
    let mut at = Vec::new();
    for (shadow, from, to) in spans {
        match shadow.new_look(from, to) {
            Ok(look) => {
                at.push(same.len());
                looks.push(look);
                same.push(false);
            }
            Err(known) => same.push(known),
        }
    }
    for (&i, (new, look)) in at.iter().zip(crate::watch::nothing_new_all(&looks).into_iter().zip(&looks)) {
        same[i] = new;
        #[cfg(feature = "diagnostics")]
        if new {
            use crate::copystat::{C, add};
            add(C::Checked, (look.1 - look.0) as u64);
            add(C::Unchanged, (look.1 - look.0) as u64);
        }
        #[cfg(not(feature = "diagnostics"))]
        let _ = look;
    }
    same
}

/// Zero-allocation scoped parallel chunked iteration over `0..len` in steps
/// of `grain`, running on the persistent `victory-wide` helpers and this thread.
/// Shares `workers.queue` directly (1 lock on entry, 0 locks on exit for
/// non-last helpers, 0 heap allocations). Falls back inline if nested.
pub(crate) fn wide_each_scoped(len: usize, grain: usize, f: &(dyn Fn(usize, usize) + Sync)) {
    let grain = grain.max(1);
    if len == 0 {
        return;
    }
    if len <= grain || wide_threads() == 0 {
        f(0, len);
        return;
    }
    let workers = workers();
    let _wide = crate::timeline::span("work spread over threads");
    // SAFETY: erased lifetime is strictly bounded by `q.scoped = None` after
    // `scoped_running == 0` below before this function returns or unwinds.
    let work = ScopedWork(unsafe {
        std::mem::transmute::<*const (dyn Fn(usize, usize) + Sync + '_), *const (dyn Fn(usize, usize) + Sync + 'static)>(f)
    });
    let chunks = len.div_ceil(grain);
    let claimed = {
        let mut q = workers.queue.lock().unwrap_or_else(|e| e.into_inner());
        if q.scoped.is_some() {
            false
        } else {
            q.scoped = Some(ScopedTask {
                work,
                len,
                grain,
                chunks,
                panicked: false,
            });
            q.scoped_waiting = false;
            workers.scoped_rem.store(chunks as isize, Ordering::Release);
            true
        }
    };
    if !claimed {
        let mut lo = 0;
        while lo < len {
            let hi = (lo + grain).min(len);
            f(lo, hi);
            lo = hi;
        }
        return;
    }
    let wake = (chunks - 1).min(wide_threads());
    if wake >= wide_threads() {
        workers.more.notify_all();
    } else {
        (0..wake).for_each(|_| workers.more.notify_one());
    }
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        loop {
            let prev = workers.scoped_rem.fetch_sub(1, Ordering::Relaxed);
            if prev <= 0 {
                break;
            }
            let chunk_idx = chunks - prev as usize;
            let lo = chunk_idx * grain;
            f(lo, (lo + grain).min(len));
        }
    }));
    workers.scoped_rem.store(0, Ordering::Release);
    workers.busy_at.store(now_us(), Ordering::Relaxed);
    spin(|| workers.scoped_running.load(Ordering::Acquire) == 0);
    let panicked = {
        let mut q = workers.queue.lock().unwrap_or_else(|e| e.into_inner());
        if workers.scoped_running.load(Ordering::Acquire) > 0 {
            q.scoped_waiting = true;
            while workers.scoped_running.load(Ordering::Acquire) > 0 {
                q = workers.idle.wait(q).unwrap_or_else(|e| e.into_inner());
            }
            q.scoped_waiting = false;
        }
        q.scoped.take().is_some_and(|s| s.panicked)
    };
    if let Err(panic) = ran {
        std::panic::resume_unwind(panic);
    }
    assert!(!panicked, "a scoped wide job panicked");
}

/// Calls `work` with every number under `n`, on the kept threads and on
/// this one, the next number to whichever is free: for thousands of small
/// pieces of work, where a job each ([`wide`]) is mostly the jobs' queue.
pub(crate) fn wide_each(n: usize, work: impl Fn(usize) + Send + Sync + 'static) {
    if n == 0 {
        return;
    }
    if n == 1 {
        work(0);
        return;
    }
    let next = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let work = Arc::new(work);
    let threads = (wide_threads() + 1).min(n);
    // Claim small chunks per atomic fetch to avoid cross-core cache-line
    // bouncing on `next` when dispatching hundreds/thousands of tiny spans.
    let chunk = (n / (threads * 8)).clamp(1, 16);
    let jobs = (0..threads)
        .map(|_| {
            let (next, work) = (next.clone(), work.clone());
            Box::new(move || {
                loop {
                    let start = next.fetch_add(chunk, Ordering::Relaxed);
                    if start >= n {
                        break;
                    }
                    let end = (start + chunk).min(n);
                    for i in start..end {
                        work(i);
                    }
                }
            }) as Job
        })
        .collect();
    wide(jobs);
}

/// `VICTORY_WIDE_CHUNK=<n>` (1, the default: as before): a submission's
/// refreshes of copies go to the kept threads `n` at a time, and a thread is
/// woken for every `n` of them ([`wide_each_from`]).
///
/// Why: 9,584 refreshes a frame in 38 flushes, 8,438 of them known to copy
/// nothing and 9,086 of them told so on the threads (session 2026-11-28
/// 00:45): each took its number from one counter all the threads share, and
/// a flush of a few small ones woke as many threads as it had pieces.
pub(crate) fn wide_chunk() -> usize {
    static CHUNK: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CHUNK.get_or_init(|| {
        let chunk =
            std::env::var("VICTORY_WIDE_CHUNK").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1usize).clamp(1, 256);
        if chunk > 1 {
            tracing::info!(chunk, "refreshes of copies go to the kept threads several at a time (VICTORY_WIDE_CHUNK)");
        }
        chunk
    })
}

/// [`wide_each`] for many small pieces behind a few long ones: the numbers
/// under `single` go one at a time (the long pieces: each may be a thread's
/// whole share), the others `chunk` at a time, and no more threads take part
/// than there are such shares. With `chunk` 1 it is [`wide_each`].
#[cfg(test)]
pub(crate) fn wide_each_from(n: usize, single: usize, chunk: usize, work: impl Fn(usize) + Send + Sync + 'static) {
    let (single, chunk) = (single.min(n), chunk.max(1));
    if chunk == 1 {
        return wide_each(n, work);
    }
    let threads = (wide_threads() + 1).min(shares(n, single, chunk));
    if threads < 2 {
        (0..n).for_each(work);
        return;
    }
    let next = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let work = Arc::new(work);
    let jobs = (0..threads)
        .map(|_| {
            let (next, work) = (next.clone(), work.clone());
            Box::new(move || {
                while let Some((from, to)) = claim(&next, n, single, chunk) {
                    (from..to).for_each(|i| work(i));
                }
            }) as Job
        })
        .collect();
    wide(jobs);
}

/// How many shares [`claim`] cuts `n` numbers into.
#[cfg(test)]
fn shares(n: usize, single: usize, chunk: usize) -> usize {
    let single = single.min(n);
    single + (n - single).div_ceil(chunk.max(1))
}

/// The next numbers under `n` for one thread, counted on in `next`: one while
/// they are under `single`, then up to `chunk`. `None`: all are taken.
#[cfg(test)]
fn claim(next: &std::sync::atomic::AtomicUsize, n: usize, single: usize, chunk: usize) -> Option<(usize, usize)> {
    let mut from = next.load(Ordering::Relaxed);
    loop {
        if from >= n {
            return None;
        }
        let to = if from < single { from + 1 } else { (from + chunk).min(n) };
        match next.compare_exchange_weak(from, to, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return Some((from, to)),
            Err(now) => from = now,
        }
    }
}

/// About this many bytes to a piece of work for [`wide`].
const WIDE_JOB: usize = 1 << 20;

/// With [`wide_back`]: the snapshots noted while a submission is prepared
/// (from, to, bytes), taken by [`take_snapshots`].
static SNAPS: Mutex<Vec<(usize, usize, usize)>> = Mutex::new(Vec::new());

/// With [`wide_back`], when a submission's refreshes are done and before
/// its lists go to the card: takes the snapshots [`Shadow::writing`] noted.
/// Nothing to do without the switch.
pub(crate) fn take_snapshots() {
    let snaps = std::mem::take(&mut *SNAPS.lock().unwrap_or_else(|e| e.into_inner()));
    if snaps.is_empty() {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    let stream = crate::asked_for!("VICTORY_RYZEN_PREP") && std::is_x86_feature_detected!("avx");
    #[cfg(not(target_arch = "x86_64"))]
    let stream = false;
    wide(copy_jobs(snaps, stream));
}

/// A snapshot is read back after the GPU submission. Stream its complete
/// cache lines into system memory without first fetching their old contents.
///
/// # Safety
/// AVX must be available. The ranges are valid for `len` and do not overlap.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx")]
unsafe fn stream_snapshot(src: *const u8, dst: *mut u8, len: usize) {
    use std::arch::x86_64::{_mm_sfence, _mm256_loadu_si256, _mm256_stream_si256};
    let head = dst.align_offset(64).min(len);
    // SAFETY: only full aligned lines receive streaming stores. The ordinary
    // copies cover the edges, including any bytes shared with another job's line.
    unsafe {
        std::ptr::copy_nonoverlapping(src, dst, head);
        let mut at = head;
        while len - at >= 128 {
            for offset in [0, 32, 64, 96] {
                let bytes = _mm256_loadu_si256(src.add(at + offset).cast());
                _mm256_stream_si256(dst.add(at + offset).cast(), bytes);
            }
            at += 128;
        }
        std::ptr::copy_nonoverlapping(src.add(at), dst.add(at), len - at);
        // Publish the weakly ordered stores before this worker reports completion.
        _mm_sfence();
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn copy_snapshot_avx2(src: *const u8, dst: *mut u8, len: usize) {
    use std::arch::x86_64::{__m256i, _mm_sfence, _mm256_loadu_si256, _mm256_stream_si256};
    let mut s = src;
    let mut d = dst;
    let mut rem = len;
    let misalign = (d as usize) & 31;
    if misalign != 0 {
        let head = 32 - misalign;
        // SAFETY: `head < 32 <= len` and ranges do not overlap.
        unsafe { std::ptr::copy_nonoverlapping(s, d, head) };
        // SAFETY: advancing within bounds.
        unsafe {
            s = s.add(head);
            d = d.add(head);
        }
        rem -= head;
    }
    while rem >= 128 {
        // SAFETY: `d` is 32-byte aligned and `rem >= 128`.
        unsafe {
            let v0 = _mm256_loadu_si256(s as *const __m256i);
            let v1 = _mm256_loadu_si256(s.add(32) as *const __m256i);
            let v2 = _mm256_loadu_si256(s.add(64) as *const __m256i);
            let v3 = _mm256_loadu_si256(s.add(96) as *const __m256i);
            _mm256_stream_si256(d as *mut __m256i, v0);
            _mm256_stream_si256(d.add(32) as *mut __m256i, v1);
            _mm256_stream_si256(d.add(64) as *mut __m256i, v2);
            _mm256_stream_si256(d.add(96) as *mut __m256i, v3);
            s = s.add(128);
            d = d.add(128);
        }
        rem -= 128;
    }
    if rem > 0 {
        // SAFETY: remaining tail within bounds.
        unsafe { std::ptr::copy_nonoverlapping(s, d, rem) };
    }
    // SAFETY: ensure non-temporal stores are globally visible before job returns.
    _mm_sfence();
}

/// Copies `len` bytes from `src` to `dst`, using AVX2 non-temporal stores
/// (`VMOVNTDQ`) for large ranges (>= 64 KiB) so snapshot writes do not pollute
/// L2/L3 cache or incur read-for-ownership DRAM traffic.
///
/// # Safety
/// `src` and `dst` must be valid for `len` bytes and must not overlap.
#[inline]
unsafe fn copy_snapshot(src: *const u8, dst: *mut u8, len: usize) {
    #[cfg(target_arch = "x86_64")]
    if len >= 64 * 1024 && std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: AVX2 support verified at runtime; caller guarantees valid non-overlapping ranges.
        unsafe { copy_snapshot_avx2(src, dst, len) };
        return;
    }
    // SAFETY: caller guarantees valid non-overlapping `src` and `dst`.
    unsafe { std::ptr::copy_nonoverlapping(src, dst, len) };
}

/// [`take_snapshots`] begun on the kept threads: the snapshots noted so far
/// are taken by the time the result is dropped. Snapshots noted after this
/// call are the next call's.
pub(crate) fn snapshots_beside() -> Beside {
    copy_beside(std::mem::take(&mut *SNAPS.lock().unwrap_or_else(|e| e.into_inner())))
}

/// `copies` (from, to, bytes) as pieces of work of about [`WIDE_JOB`]
/// bytes each: long ones cut, short ones together.
fn copy_jobs(copies: Vec<(usize, usize, usize)>, stream: bool) -> Vec<Job> {
    // A small submission's mapping and snapshot can both stay in cache.
    // On a 3700X ordinary copies won up to 8 MiB, streaming from 10 MiB.
    let stream = stream && copies.iter().map(|c| c.2).sum::<usize>() >= 10 << 20;
    let mut jobs: Vec<Job> = Vec::new();
    let mut group: Vec<(usize, usize, usize)> = Vec::new();
    let mut bytes = 0;
    let flush = |group: &mut Vec<(usize, usize, usize)>, jobs: &mut Vec<Job>| {
        let group = std::mem::take(group);
        if !group.is_empty() {
            jobs.push(Box::new(move || {
                for (src, dst, len) in group {
                    // Small ranges are often reused from cache. Leave them
                    // on the native copy path, as well as non-snapshot copies.
                    #[cfg(target_arch = "x86_64")]
                    if stream && len >= 64 << 10 {
                        // SAFETY: take_snapshots checked AVX, and these are
                        // disjoint ranges of the mapping and its snapshot.
                        unsafe { stream_snapshot(src as *const u8, dst as *mut u8, len) };
                        continue;
                    }
                    // SAFETY: the caller's ranges: a host copy's mapping and
                    // its snapshot, which do not overlap.
                    unsafe { copy_snapshot(src as *const u8, dst as *mut u8, len) };
                }
            }));
        }
    };
    for (src, dst, len) in copies {
        let mut at = 0;
        while at < len {
            let n = (WIDE_JOB - bytes).min(len - at);
            group.push((src + at, dst + at, n));
            at += n;
            bytes += n;
            if bytes >= WIDE_JOB {
                flush(&mut group, &mut jobs);
                bytes = 0;
            }
        }
    }
    flush(&mut group, &mut jobs);
    jobs
}

/// With [`wide_back`]: for each of `work` (a copy not in the card's memory
/// and a range `[address, end)` its shaders may have written, declared and
/// not yet done), the 64 KiB pieces that differ from the snapshot, as
/// [`Shadow::copy_back_with`] takes them; found on several threads.
pub(crate) fn find_all(work: &[(Arc<Shadow>, usize, usize)]) -> Vec<Vec<(usize, usize)>> {
    let scans = work
        .iter()
        .map(|(shadow, address, end)| {
            let (from, to) = shadow.inside(*address, end.saturating_sub(*address));
            // The snapshot's memory stays until the range is done with
            // (`copy_back_done`), which comes after this.
            match shadow.before.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                Some(before) => (shadow.data() as usize, before.as_ptr() as usize, shadow.start as usize, from, to),
                None => (0, 0, 0, 0, 0),
            }
        })
        .collect();
    find_pieces(scans)
}

/// For each of `scans` (where a copy's bytes are, where its snapshot's
/// are, the title address the copy starts at, offsets from and to): the
/// 64 KiB pieces (cut at multiples of 64 KiB of title memory, as
/// [`Shadow::differing`] cuts them) of `[from, to)` whose bytes differ, as
/// (offset, bytes) in order. On several threads ([`wide`]), in pieces of
/// work of about [`WIDE_JOB`] bytes that hold whole pieces.
fn find_pieces(scans: Vec<(usize, usize, usize, usize, usize)>) -> Vec<Vec<(usize, usize)>> {
    // What a job finds: (which scan, its place among that scan's jobs, the
    // pieces).
    type Found = Vec<(usize, usize, Vec<(usize, usize)>)>;
    // A job's part of a scan: the scan, then which and place.
    type Part = (usize, usize, usize, usize, usize, usize, usize);
    let found: Arc<Mutex<Found>> = Arc::default();
    let mut jobs: Vec<Job> = Vec::new();
    let mut group: Vec<Part> = Vec::new();
    let mut bytes = 0;
    let flush = |group: &mut Vec<Part>, jobs: &mut Vec<Job>| {
        let group = std::mem::take(group);
        if group.is_empty() {
            return;
        }
        let found = found.clone();
        jobs.push(Box::new(move || {
            let mut mine: Found = Vec::with_capacity(group.len());
            for (data, before, start, from, to, which, place) in group {
                let mut pieces = Vec::new();
                let mut at = from;
                while at < to {
                    let n = (PIECE - (start + at) % PIECE).min(to - at);
                    // SAFETY: inside the copy's mapping and its snapshot
                    // (which holds the copy's bytes at the copy's offsets);
                    // nothing writes either while a submission's results
                    // are compared.
                    let (now, old) = unsafe {
                        (
                            std::slice::from_raw_parts((data + at) as *const u8, n),
                            std::slice::from_raw_parts((before + at) as *const u8, n),
                        )
                    };
                    if now != old {
                        pieces.push((at, n));
                    }
                    at += n;
                }
                mine.push((which, place, pieces));
            }
            found.lock().unwrap_or_else(|e| e.into_inner()).extend(mine);
        }));
    };
    let count = scans.len();
    for (which, (data, before, start, from, to)) in scans.into_iter().enumerate() {
        let (mut at, mut place) = (from, 0);
        while at < to {
            // Cut where pieces end, so that every job sees whole pieces.
            let room = (WIDE_JOB - bytes).max(PIECE);
            let mut next = (at + room).min(to);
            if next < to {
                next -= (start + next) % PIECE;
                if next <= at {
                    next = (at + PIECE - (start + at) % PIECE).min(to);
                }
            }
            group.push((data, before, start, at, next, which, place));
            bytes += next - at;
            place += 1;
            at = next;
            if bytes >= WIDE_JOB {
                flush(&mut group, &mut jobs);
                bytes = 0;
            }
        }
    }
    flush(&mut group, &mut jobs);
    wide(jobs);
    let mut found = std::mem::take(&mut *found.lock().unwrap_or_else(|e| e.into_inner()));
    found.sort_unstable_by_key(|f| (f.0, f.1));
    let mut out = vec![Vec::new(); count];
    for (which, _, pieces) in found {
        out[which].extend(pieces);
    }
    out
}

/// Since the last frame-rate line, of the shader-written ranges looked for
/// on the CPU (copies not in the card's memory): bytes snapshotted in
/// windows outside buffers and in title buffers' copies; bytes compared in
/// windows, in buffers' copies, and of those in copies of 1 MiB or more;
/// ranges compared in windows and in buffers' copies.
static BACK_CLASS: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];

/// For the frame-rate line: where the CPU's search for shader writes goes
/// (per frame). A copy of a title buffer can go to the card's memory,
/// where the card does the search (`VICTORY_CARD_BUFFERS_MIN_MB`); a
/// window outside buffers cannot as the code stands.
pub(crate) fn back_line(frames: f64) {
    let c: Vec<f64> = BACK_CLASS.iter().map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames).collect();
    if c.iter().all(|&v| v == 0.0) {
        return;
    }
    let mb = |v: f64| v / (1 << 20) as f64;
    tracing::info!(
        "shader writes looked for on the CPU per frame: {:.1} MB compared in {:.0} ranges of windows outside buffers ({:.1} MB \
         snapshotted), {:.1} MB in {:.0} ranges of title buffers' copies ({:.1} MB snapshotted), of them {:.1} MB in copies \
         of 1 MiB or more (VICTORY_CARD_BUFFERS_MIN_MB=1 would have the card look there)",
        mb(c[2]),
        c[5],
        mb(c[0]),
        mb(c[3]),
        c[6],
        mb(c[1]),
        mb(c[4]),
    );
}

#[cfg(test)]
mod wide_tests {
    use super::{Job, PIECE, WIDE_JOB, copy_jobs, find_pieces, wide};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn streaming_snapshot_preserves_unaligned_edges_and_surrounding_bytes() {
        if !std::is_x86_feature_detected!("avx") {
            return;
        }
        let len = (64 << 10) + 37;
        let src: Vec<u8> = (0..len + 64).map(|i| (i % 251) as u8).collect();
        for offset in [0, 1, 31, 32, 63] {
            let mut dst = vec![0xee; len + 128];
            // SAFETY: AVX is available, and the disjoint slices are valid for len bytes.
            unsafe { super::stream_snapshot(src[3..].as_ptr(), dst[offset..].as_mut_ptr(), len) };
            assert_eq!(&dst[offset..offset + len], &src[3..3 + len]);
            assert!(dst[..offset].iter().chain(&dst[offset + len..]).all(|&b| b == 0xee));
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    #[ignore = "benchmark"]
    fn bench_ryzen_snapshot_jobs() {
        if !std::is_x86_feature_detected!("avx") {
            return;
        }
        const SEGMENT: usize = 1 << 20;
        let src = vec![0x5a_u8; 144 * SEGMENT];
        let mut dst = vec![0xa5_u8; src.len()];
        let from = src.as_ptr() as usize;
        let to = dst.as_mut_ptr() as usize;
        let ranges: Vec<_> = (0..src.len()).step_by(SEGMENT).map(|i| (from + i, to + i, SEGMENT)).collect();
        let mut samples = [Vec::new(), Vec::new()];
        for round in 0..12 {
            for mode in [round % 2, 1 - round % 2] {
                let copies = ranges.clone();
                let start = std::time::Instant::now();
                wide(copy_jobs(copies, mode == 1));
                if round > 0 {
                    samples[mode].push(start.elapsed());
                }
                std::hint::black_box(&dst);
            }
        }
        assert_eq!(src, dst);
        for (label, mut times) in ["ordinary", "streaming"].into_iter().zip(samples) {
            times.sort_unstable();
            eprintln!("{label}: {:?} per 144 MiB batch (median)", times[times.len() / 2]);
        }
    }

    /// Waits awake `us` microseconds.
    fn busy(us: u64) {
        let began = std::time::Instant::now();
        while (began.elapsed().as_micros() as u64) < us {
            std::hint::spin_loop();
        }
    }

    #[test]
    fn wide_each_scoped_visits_every_index_once_and_handles_nesting() {
        for &(len, grain) in &[(0, 1), (1, 1), (7, 8), (64, 1), (1000, 8), (1003, 13)] {
            let hits: Vec<AtomicUsize> = (0..len).map(|_| AtomicUsize::new(0)).collect();
            super::wide_each_scoped(len, grain, &|lo, hi| {
                for slot in &hits[lo..hi] {
                    slot.fetch_add(1, Ordering::Relaxed);
                }
            });
            for (i, slot) in hits.iter().enumerate() {
                assert_eq!(slot.load(Ordering::Relaxed), 1, "len={len} grain={grain} index={i}");
            }
        }
        // Nested call inside an active scoped batch must fall back inline without deadlocking.
        let total = AtomicUsize::new(0);
        super::wide_each_scoped(32, 4, &|lo, hi| {
            super::wide_each_scoped(hi - lo, 2, &|a, b| {
                total.fetch_add(b - a, Ordering::Relaxed);
            });
        });
        assert_eq!(total.load(Ordering::Relaxed), 32);
    }

    /// What a pass costs beyond its work (`VICTORY_PASSES_HOT`): passes of
    /// as many pieces as there are threads, each 20 us of work, with 300 us
    /// of the submitting thread's own work between them (as between a
    /// submission's passes), as before (the helpers asleep between passes)
    /// and with the helpers kept awake. Run with `cargo test --release -p
    /// victory-gpu -- --ignored --nocapture pass_overhead`.
    #[test]
    #[ignore = "benchmark"]
    fn pass_overhead() {
        const WORK: u64 = 20;
        const PASSES: usize = 400;
        let pieces = super::wide_threads() + 1;
        // `VICTORY_BENCH_LOAD=n`: n threads busy beside, as the title's are.
        let load: usize = std::env::var("VICTORY_BENCH_LOAD").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let busy_threads: Vec<_> = (0..load)
            .map(|_| {
                let stop = stop.clone();
                std::thread::spawn(move || {
                    let mut x = 0u64;
                    while !stop.load(Ordering::Relaxed) {
                        for i in 0..10_000u64 {
                            x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(i));
                        }
                    }
                })
            })
            .collect();
        for (name, hot) in [("as before", 0), ("helpers hot", 2000)] {
            super::set_passes_hot(Some(hot));
            let _hot = super::hot();
            let mut took: Vec<f64> = Vec::with_capacity(PASSES);
            for _ in 0..PASSES {
                busy(300);
                let began = std::time::Instant::now();
                super::wide_each(pieces, |_| busy(WORK));
                took.push(began.elapsed().as_secs_f64() * 1e6 - WORK as f64);
            }
            took.sort_by(f64::total_cmp);
            let mean = took.iter().sum::<f64>() / PASSES as f64;
            println!(
                "{name} ({load} threads busy beside): {pieces} pieces of {WORK} us on {} threads and this one: beyond the work \
                 {mean:.1} us a pass in the mean, median {:.1}, p90 {:.1}; for 24 passes {:.2} ms",
                super::wide_threads(),
                took[PASSES / 2],
                took[PASSES * 9 / 10],
                mean * 24.0 / 1000.0
            );
        }
        super::set_passes_hot(None);
        stop.store(true, Ordering::Relaxed);
        busy_threads.into_iter().for_each(|t| t.join().unwrap());
    }

    /// With the helpers kept awake ([`super::hot`]), every job still runs
    /// once, and `wide` returns only when all have.
    #[test]
    fn hot_helpers_run_every_job() {
        super::set_passes_hot(Some(2000));
        let hot = super::hot();
        for n in [2usize, 3, 7, 40, 1000] {
            let done = Arc::new(AtomicUsize::new(0));
            let seen = done.clone();
            super::wide_each(n, move |_| {
                seen.fetch_add(1, Ordering::Relaxed);
            });
            assert_eq!(done.load(Ordering::Relaxed), n);
        }
        drop(hot);
        super::set_passes_hot(None);
    }

    /// Every job runs once, however many there are, and `wide` returns
    /// only when all have.
    #[test]
    fn all_jobs_run_before_wide_returns() {
        for n in [0usize, 1, 2, 7, 300] {
            let ran = Arc::new(AtomicUsize::new(0));
            let jobs: Vec<Job> = (0..n)
                .map(|i| {
                    let ran = ran.clone();
                    Box::new(move || {
                        ran.fetch_add(i + 1, Ordering::Relaxed);
                    }) as Job
                })
                .collect();
            wide(jobs);
            assert_eq!(ran.load(Ordering::Relaxed), n * (n + 1) / 2, "{n} jobs");
        }
    }

    /// Copies cut into jobs copy every byte once: long ones, short ones
    /// and empty ones.
    #[test]
    fn copies_cut_into_jobs_copy_the_same_bytes() {
        let len = 3 * WIDE_JOB + 12345;
        let src: Vec<u8> = (0..len).map(|i| (i * 31 + i / 977) as u8).collect();
        let mut dst = vec![0u8; len];
        let (s, d) = (src.as_ptr() as usize, dst.as_mut_ptr() as usize);
        // Ranges of the buffer, each to the same offsets of the other.
        let cuts = [0, 1, 1, 4096, 70_000, WIDE_JOB + 3, 2 * WIDE_JOB + 3, 2 * WIDE_JOB + 9, len];
        let copies: Vec<(usize, usize, usize)> = cuts.windows(2).map(|w| (s + w[0], d + w[0], w[1] - w[0])).collect();
        let jobs = copy_jobs(copies, false);
        assert!(jobs.len() >= 3);
        wide(jobs);
        assert!(src == dst);
    }

    /// The pieces found on several threads are the ones a walk piece by
    /// piece finds, for copies that start anywhere in a 64 KiB piece of
    /// title memory and ranges that start and end anywhere.
    #[test]
    fn pieces_found_wide_are_those_found_one_by_one() {
        let len = 5 * WIDE_JOB / 2 + 777;
        let old: Vec<u8> = (0..len).map(|i| (i * 7 + i / 513) as u8).collect();
        let mut now = old.clone();
        // Changes: single bytes at piece edges, a run across two pieces,
        // the last byte, and nothing in between.
        for at in [0usize, 1, PIECE - 1, PIECE, 3 * PIECE + 5, WIDE_JOB - 1, WIDE_JOB, WIDE_JOB + PIECE / 2, 2 * WIDE_JOB + 9, len - 1] {
            now[at] ^= 0x5a;
        }
        for byte in &mut now[9 * PIECE - 40..9 * PIECE + 40] {
            *byte ^= 0x01;
        }
        let (data, before) = (now.as_ptr() as usize, old.as_ptr() as usize);
        let mut scans = Vec::new();
        let mut wanted = Vec::new();
        for start in [0usize, 4096, PIECE - 16, 0xd_b790_df00] {
            for (from, to) in [(0, len), (0, 1), (1, 2), (PIECE - 1, PIECE + 1), (3 * PIECE, 3 * PIECE), (12345, len - 1), (WIDE_JOB - 3, 2 * WIDE_JOB + 10)] {
                scans.push((data, before, start, from, to));
                let mut pieces = Vec::new();
                let mut at = from;
                while at < to {
                    let n = (PIECE - (start + at) % PIECE).min(to - at);
                    if now[at..at + n] != old[at..at + n] {
                        pieces.push((at, n));
                    }
                    at += n;
                }
                wanted.push(pieces);
            }
        }
        // A scan of nothing (a range whose snapshot is gone).
        scans.push((0, 0, 0, 0, 0));
        wanted.push(Vec::new());
        assert_eq!(find_pieces(scans), wanted);
    }
}

/// What [`Shadow::copy_back`] does with a piece that differs from the
/// snapshot: `host` is the copy's bytes there, `old` the snapshot's. From
/// the first byte that differs to the last, title memory is read into
/// `title` (scratch, sized to that stretch) by `read` (the stretch's offset
/// in the piece, where to), the GPU's bytes are put in and `host` takes the
/// result. The stretch's offset in the piece and its length if that changed
/// title memory; none if nothing differs or title memory is not there.
/// `runs` takes the runs of the stretch (offsets into `title`, lengths)
/// whose bytes are the GPU's and differ from the title's as read: only
/// those are to be written, so a title write that lands between the read
/// and the write elsewhere in the stretch stays (upstream VIctory #2009).
/// `mask` is scratch.
fn back_piece(
    host: &mut [u8],
    old: &[u8],
    title: &mut Vec<u8>,
    mask: &mut Vec<u8>,
    runs: &mut Vec<(usize, usize)>,
    read: impl FnOnce(usize, &mut [u8]) -> bool,
) -> Option<(usize, usize)> {
    runs.clear();
    // From the first byte that differs to the last: title memory is read
    // and written there only (a shader that sets a few words of a piece
    // cost a read, a walk and a write of all 64 KiB of it).
    let first = first_difference(host, old)?;
    let last = last_difference(host, old).unwrap_or(first);
    let n = last + 1 - first;
    let (host, old) = (&mut host[first..=last], &old[first..=last]);
    title.clear();
    title.resize(n, 0);
    if !read(first, title) {
        return None;
    }
    // Title memory with the GPU's bytes put in; the copy takes the title's
    // bytes in turn.
    // Without a branch, so the loop runs many bytes at a time: the GPU's
    // byte where the copy's byte is not what it was before the submission
    // and the title left its byte as it was, else the title's. (With the
    // two searches above this was 44 ms a frame for 970 pieces.)
    // Where the shader and the title both changed a byte while the GPU ran,
    // the title's stays: the shader computed its byte from the copy's older
    // data (one cleared a bit of a record the title had already replaced,
    // and copying it back broke the title's object: an access violation
    // through 0xffffffff00000000; PalmVIDev e0b70476, VIctory f39c6c2).
    mask.clear();
    mask.resize(n, 0);
    let mut differs = 0u8;
    for (((t, h), o), m) in title.iter_mut().zip(host.iter_mut()).zip(old).zip(mask.iter_mut()) {
        let gpu = if (*h != *o) & (*t == *o) { 0xffu8 } else { 0 };
        let merged = (*t & !gpu) | (*h & gpu);
        *m = merged ^ *t;
        differs |= *m;
        *t = merged;
        *h = merged;
    }
    if differs == 0 {
        return None;
    }
    let mut i = 0;
    while i < n {
        while i < n && mask[i] == 0 {
            i += 1;
        }
        let start = i;
        while i < n && mask[i] != 0 {
            i += 1;
        }
        if i > start {
            runs.push((start, i - start));
        }
    }
    Some((first, n))
}

/// Since the last frame-rate line, of [`Shadow::merge_under_writes`]: pages
/// compared, changed runs put in, and their bytes.
static MERGED: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// Why [`Shadow::merge_under_writes`] last left the caller to wait.
static STALE_WHY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn note_stale(why: usize) {
    STALE_WHY.store(why, Ordering::Relaxed);
}

/// [`STALE_WHY`] in words (diagnostics).
#[cfg(feature = "diagnostics")]
pub(crate) fn stale_why() -> &'static str {
    const WHY: [&str; 5] = [
        "the memory is not watched",
        "the journal does not say what was written",
        "more changed runs than a submission sends up",
        "no snapshot",
        "the pre-state holder has no bytes for the page",
    ];
    WHY[STALE_WHY.load(Ordering::Relaxed).min(4)]
}

/// [`MERGED`], taken.
pub(crate) fn merged_stats() -> [u64; 3] {
    [0, 1, 2].map(|i| MERGED[i].swap(0, Ordering::Relaxed))
}

/// The runs of bytes where `now` differs from `was` (of one length), as
/// (offset, bytes) in order: every differing byte is in a run and no equal
/// byte is.
fn changed_runs(now: &[u8], was: &[u8]) -> Vec<(usize, usize)> {
    let n = now.len().min(was.len());
    let mut runs = Vec::new();
    let mut i = 0;
    while i < n {
        // Equal bytes, many at a time while they last (a page looked at
        // under a flight's writes hardly ever differs at all).
        while i + 512 <= n && now[i..i + 512] == was[i..i + 512] {
            i += 512;
        }
        while i + 8 <= n && now[i..i + 8] == was[i..i + 8] {
            i += 8;
        }
        while i < n && now[i] == was[i] {
            i += 1;
        }
        if i >= n {
            break;
        }
        let first = i;
        while i < n && now[i] != was[i] {
            i += 1;
        }
        runs.push((first, i - first));
    }
    runs
}

/// The kernel's page.
const KERNEL_PAGE: usize = 4096;


/// The sparse holder's fallback counts, since the start, printed by the memory line's switch
/// (`VICTORY_SPARSE_ECHO_STATS=1`; unset, nothing is printed). History: the name comes from the
/// landing echo, which belonged to the dense mirror path and was deleted with it in stage S4.2;
/// stage S4.3 removed its dead slots, and the S4.3 residual cleanup removed the dead writer half
/// and the two figures that counted refreshes for it. The figures still produced, in this order:
///
/// 0. declaration fills ([`Shadow::ensure_declared`]) that began while another thread held the
///    copy's `merging` lock (its try_write probe found it taken: a landing as reader, or a merge
///    under writes as writer);
/// 1. merges ([`Shadow::card_merge`], [`Shadow::card_merge_relay`]) that ran while such a fill was
///    in progress on any thread - the sparse holder's unsynchronized pair;
/// 2. private pre-state pieces made ([`PrePiece`] with `private`: no arena view, the arena
///    refused the piece) - counted so a run says how much of the holder is not file-backed.
///
/// They cost atomics only, they change neither what a refresh nor what a merge does, and nothing
/// prints them without the switch.
static SPARSE_ECHO: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// How many declaration fills ([`Shadow::ensure_declared`]) run now, on any thread: the sparse fill
/// writes the holder's pieces outside the copy's `merging` lock, so a merge that reads them
/// meanwhile is the unsynchronized pair [`SPARSE_ECHO`] counts. An atomic depth, not a lock: the
/// count changes neither what a fill nor what a merge does.
static DECLARING: AtomicUsize = AtomicUsize::new(0);

/// One declaration fill, counted in [`DECLARING`] until it returns (early returns included).
struct Declaring(());

impl Declaring {
    fn begin() -> Declaring {
        DECLARING.fetch_add(1, Ordering::Relaxed);
        Declaring(())
    }
}

impl Drop for Declaring {
    fn drop(&mut self) {
        DECLARING.fetch_sub(1, Ordering::Relaxed);
    }
}

/// [`SPARSE_ECHO`], taken.
fn sparse_echo_stats() -> [u64; 3] {
    [0, 1, 2].map(|i| SPARSE_ECHO[i].load(Ordering::Relaxed))
}

/// Whether [`SPARSE_ECHO`]'s figures go on the memory line (`VICTORY_SPARSE_ECHO_STATS=1`; unset,
/// the line is the default run's and nothing is printed).
fn sparse_echo_stats_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_SPARSE_ECHO_STATS"))
}

/// The sparse holder's race witness, since the start (`VICTORY_SPARSE_RACE_CHECK=1`; the next stage
/// of design section 150: byte-level witnesses and samples of the holder's unsynchronized pieces,
/// where [`SPARSE_ECHO`] counts only the pairs), in this order:
///
/// 0. GEN_CHANGED_DECL: a declaration-side write ([`Shadow::ensure_declared`]'s fill,
///    [`Shadow::placed_copy`]'s write) whose piece generation changed under the write - another
///    writer stamped the piece meanwhile;
/// 1. GEN_CHANGED_MERGE: a merge or landing ([`Shadow::card_merge`], [`Shadow::card_merge_relay`],
///    [`Shadow::land_card`], [`Shadow::merge_under_writes`]) whose piece generation changed while it
///    read, merged or landed the piece;
/// 2. GEN_CHANGED_REFRESH: a refresh ([`Sparse::fill_from_title`] through [`Shadow::copy`]) whose
///    piece generation changed across its copy of title memory;
/// 3. (retired: GEN_CHANGED_ECHO was the landing echo's stamp site, deleted with the echo in
///    stage S4.2; stage S4.3 removed the constant and leaves the index unused);
/// 4. FILL_UNDER_CARD_MERGE: a declaration fill ([`Shadow::ensure_declared`]) that began while a
///    merge held the copy's [`Shadow::ref_writing`]. [`Shadow::card_merge`] and
///    [`Shadow::card_merge_relay`] take no `merging` lock, so a fill under one of them is a pair
///    that lock cannot exclude; the figure counts the `promote` path's locked fill too, since a card
///    merge is outside that lock either way;
/// 5. FILL_INTO_PENDING_RANGE: a declaration fill into a range the copy's `pending` holds while
///    [`ranges_held_before`] named no earlier flight for it: the case that set's union would miss,
///    and the fill that replaces a flight-in-the-air's merge reference with title bytes;
/// 6. PIECE_GONE: a reader that found no piece where its stamp read before the access said one was
///    ([`PreState::demote_to_dense`]'s [`Sparse::clear`], or the copy going, freed it under the
///    reader);
/// 7. DECL_FILL_AFTER_NEW_DECL: a declaration fill that wrote a piece a newer declaration had
///    already filled since this fill began (a `W_DECL` stamp with a higher sequence), so the newer
///    declaration's bytes were replaced by this one's title bytes.
///
/// The witness is measurement only: it adds no lock to [`Shadow::ensure_declared`] or to a merge,
/// changes neither what a fill nor what a merge does, and none of it is written or read without the
/// switch (with the switch off not even the pieces' stamps are stored).
static SPARSE_RACE: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

/// The counter indices of [`SPARSE_RACE`].
const RACE_GEN_CHANGED_DECL: usize = 0;
const RACE_GEN_CHANGED_MERGE: usize = 1;
const RACE_GEN_CHANGED_REFRESH: usize = 2;
const RACE_FILL_UNDER_CARD_MERGE: usize = 4;
const RACE_FILL_INTO_PENDING_RANGE: usize = 5;
const RACE_PIECE_GONE: usize = 6;
const RACE_DECL_FILL_AFTER_NEW_DECL: usize = 7;

/// Whether the race witness is taken (`VICTORY_SPARSE_RACE_CHECK=1`; off by default: the stamps,
/// the before/after reads and the per-copy `ref_writing` count all cost atomics, and the reads
/// take the pieces' mutex - the default run takes none of it).
fn sparse_race_check() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    #[cfg(test)]
    if RACE_CHECK_FOR_TEST.load(Ordering::Relaxed) {
        return true;
    }
    *ON.get_or_init(|| crate::asked_for!("VICTORY_SPARSE_RACE_CHECK"))
}

/// A test takes the witness without an environment (the switch is read once); the tests take deltas
/// under one mutex, so another test's figures cannot pass a test that takes none.
#[cfg(test)]
static RACE_CHECK_FOR_TEST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
pub(crate) fn sparse_race_check_for_test(on: bool) {
    RACE_CHECK_FOR_TEST.store(on, Ordering::Relaxed);
}

/// The samples kept: the first [`RACE_SAMPLES_MAX`] witnesses (the first ones are what a failing
/// run is read for).
static RACE_SAMPLES: Mutex<Vec<RaceSample>> = Mutex::new(Vec::new());
const RACE_SAMPLES_MAX: usize = 8;

/// One race witness sample: which copy and which piece bytes, the generation the site read before
/// and after its own access, and the site's name.
#[derive(Clone, Copy)]
struct RaceSample {
    /// The copy's id ([`Shadow::id`]).
    copy: u64,
    /// The copy's title address of offset 0.
    start: u64,
    /// The copy offset the witness used.
    at: u64,
    /// The bytes the witness's access covered.
    len: u64,
    /// The generation before (0: no stamped piece then).
    before: u64,
    /// The generation after (0: no piece any more).
    after: u64,
    /// The site's name.
    path: &'static str,
}

/// One witness: counts `slot`, says it once, and keeps the first samples.
fn race_seen(slot: usize, shadow: &Shadow, at: usize, len: usize, before: Option<u64>, after: Option<u64>, path: &'static str) {
    SPARSE_RACE[slot].fetch_add(1, Ordering::Relaxed);
    if !RACE_WARNED[slot].swap(true, Ordering::Relaxed) {
        tracing::warn!(
            copy = shadow.id,
            start = shadow.start,
            at,
            len,
            before = before.unwrap_or(0),
            after = after.unwrap_or(0),
            path,
            "the sparse pre-state's race witness fired"
        );
    }
    let mut samples = RACE_SAMPLES.lock().unwrap_or_else(|e| e.into_inner());
    if samples.len() < RACE_SAMPLES_MAX {
        samples.push(RaceSample {
            copy: shadow.id,
            start: shadow.start,
            at: at as u64,
            len: len as u64,
            before: before.unwrap_or(0),
            after: after.unwrap_or(0),
            path,
        });
    }
}

/// One witness said once per counter.
static RACE_WARNED: [std::sync::atomic::AtomicBool; 8] = [const { std::sync::atomic::AtomicBool::new(false) }; 8];

/// A test zeroes the witness's figures and samples (the tests take deltas; the line's all-zero form
/// is a test too).
#[cfg(test)]
pub(crate) fn sparse_race_reset_for_test() {
    for slot in &SPARSE_RACE {
        slot.store(0, Ordering::Relaxed);
    }
    RACE_SAMPLES.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// [`SPARSE_RACE`], taken.
fn sparse_race_stats() -> [u64; 8] {
    [0, 1, 2, 3, 4, 5, 6, 7].map(|i| SPARSE_RACE[i].load(Ordering::Relaxed))
}

/// The race witness's line. Printed even with every figure at zero, so a run's report says the
/// witness was armed (`VICTORY_SPARSE_RACE_CHECK=1`); appended to [`pre_state_line`], so it appears on
/// the periodic memory line and on "at the removal, the layer's memory" alike.
pub(crate) fn sparse_race_line() -> String {
    let r = sparse_race_stats();
    format!(
        "; sparse race witness (VICTORY_SPARSE_RACE_CHECK): {} declaration-write stamp changes, {} merge/landing stamp changes, {} refresh stamp changes, {} declaration fills under a merge write, {} fills into a pending range no earlier flight held, {} pieces gone under a reader, {} declaration fills after a newer declaration",
        r[0], r[1], r[2], r[4], r[5], r[6], r[7]
    )
}

/// The witness's line with the samples kept, for a removal report: the figures say a race happened,
/// the samples say which copy, range, generations and writer paths.
#[allow(dead_code)] // (the removal report, host.rs, asks it for a run with the switch on; the tests read it)
pub(crate) fn sparse_race_report() -> String {
    let mut out = sparse_race_line();
    let samples = RACE_SAMPLES.lock().unwrap_or_else(|e| e.into_inner());
    if samples.is_empty() {
        return out;
    }
    out.push_str("; samples [copy, copy start, offset, len, stamp before, stamp after, path]:");
    for s in samples.iter() {
        out.push_str(&format!(" [{}, {:#x}, {:#x}, {}, {}, {}, {}]", s.copy, s.start, s.at, s.len, s.before, s.after, s.path));
    }
    out
}

/// A merge's hold on [`Shadow::ref_writing`]: a declaration fill reads the count to see a merge that
/// writes the holder's pieces (a card merge takes no `merging` lock).
struct RefWriting<'a>(&'a AtomicU32);

impl<'a> RefWriting<'a> {
    fn begin(count: &'a AtomicU32) -> RefWriting<'a> {
        count.fetch_add(1, Ordering::Relaxed);
        RefWriting(count)
    }
}

impl Drop for RefWriting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// A merge's watch on one piece's generation: reads the stamp before, and on
/// [`RaceWatch::finish`] (or drop, for an early return) reads it again and counts `slot` when it
/// changed. The site's own stamp of the piece comes after `finish`, so a writer never counts itself.
struct RaceWatch<'a> {
    shadow: &'a Shadow,
    slot: usize,
    at: usize,
    len: usize,
    before: Option<u64>,
    path: &'static str,
    armed: bool,
}

impl<'a> RaceWatch<'a> {
    fn new(shadow: &'a Shadow, slot: usize, at: usize, len: usize, path: &'static str) -> RaceWatch<'a> {
        let armed = sparse_race_check();
        let before = if armed { shadow.pre_state.stamp_of(at) } else { None };
        RaceWatch { shadow, slot, at, len, before, path, armed }
    }

    /// The generation read before the access (None: no stamped piece then).
    fn before(&self) -> Option<u64> {
        self.before
    }

    /// Stops watching without counting (the caller counts a piece that is gone itself, or is about
    /// to stamp the piece after its own write).
    fn disarm(mut self) {
        self.armed = false;
    }

    /// Reads the stamp again, counts a change, and stops watching: the caller's own stamp follows.
    fn finish(mut self) {
        self.check();
        self.armed = false;
    }

    fn check(&mut self) {
        if !self.armed {
            return;
        }
        let after = self.shadow.pre_state.stamp_of(self.at);
        if after != self.before {
            race_seen(self.slot, self.shadow, self.at, self.len, self.before, after, self.path);
        }
    }
}

impl Drop for RaceWatch<'_> {
    fn drop(&mut self) {
        self.check();
    }
}

/// Title memory the title asked for write-combined (the console's 0x400
/// protection bit), as `[start, end)` ([`title_memory_write_combined`]).
static WRITE_COMBINED: RwLock<Vec<(u64, u64)>> = RwLock::new(Vec::new());

/// The title asked for `[at, at + len)` write-combined: its CPU writes the
/// memory and does not read it (reads of such memory are uncached on the
/// console, the GDK's read-back memory is cacheable).
pub fn title_memory_write_combined(at: usize, len: usize) {
    if len == 0 {
        return;
    }
    let mut all = WRITE_COMBINED.write().unwrap_or_else(|e| e.into_inner());
    all.push((at as u64, (at + len) as u64));
}

/// The title let go of `[at, at + len)` (`len` 0: of the allocation at `at`):
/// write-combined regions in it are forgotten.
pub(crate) fn write_combined_freed(at: usize, len: usize) {
    let (at, end) = (at as u64, at.saturating_add(len) as u64);
    let mut all = WRITE_COMBINED.write().unwrap_or_else(|e| e.into_inner());
    all.retain(|&(from, to)| {
        if len == 0 {
            from != at
        } else {
            to <= at || from >= end
        }
    });
}

/// Whether all of `[start, start + len)` lies in write-combined title memory
/// (in one region the title asked for so: regions are hundreds of MB to GB).
fn is_write_combined(start: u64, len: u64) -> bool {
    let all = WRITE_COMBINED.read().unwrap_or_else(|e| e.into_inner());
    all.iter()
        .any(|&(from, to)| from <= start && start + len <= to)
}

/// Title memory the title asked for with read-only GPU page protection
/// (`PAGE_GRAPHICS_READONLY` / `PAGE_GRAPHICS_EXECUTE` /
/// `PAGE_GRAPHICS_EXECUTE_READ`, without `PAGE_GRAPHICS_READWRITE` or
/// `PAGE_GRAPHICS_EXECUTE_READWRITE`). Kept sorted and merged as disjoint
/// `[start, end)` intervals.
///
/// On console hardware the GPU MMU forbids shader stores to these pages.
/// A title may still place one large buffer across adjacent regions of
/// different GPU protections (for example a CPU-written constant ring with
/// `PAGE_GRAPHICS_EXECUTE_READ` followed by GPU-written skinning pools with
/// `PAGE_GRAPHICS_READWRITE`) and bind one raw UAV over the whole buffer.
/// Subtracting these read-only intervals from shader UAV write declarations
/// avoids false read-after-write waits on CPU constant fills and skips
/// hashing/comparing pages shaders cannot write.
static GPU_READONLY: RwLock<Vec<(u64, u64)>> = RwLock::new(Vec::new());

/// Lowest start and highest end across `GPU_READONLY` (both 0 when empty), for
/// a lock-free fast path on hot shader write declarations.
static GPU_READONLY_BOUNDS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

fn update_gpu_ro_bounds(all: &[(u64, u64)]) {
    let (lo, hi) = match (all.first(), all.last()) {
        (Some(&(first, _)), Some(&(_, last))) => (first, last),
        _ => (0, 0),
    };
    GPU_READONLY_BOUNDS[0].store(lo, Ordering::Relaxed);
    GPU_READONLY_BOUNDS[1].store(hi, Ordering::Relaxed);
}

/// Whether shader UAV write declarations exclude GPU-read-only sub-ranges
/// (`VICTORY_GPU_RO_SKIP=0` disables it; `VICTORY_GPU_RO_CHECK=1` also leaves
/// full ranges declared so the compare pass can verify zero GPU writes hit
/// them). On by default.
pub(crate) fn gpu_ro_skip() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        !gpu_ro_check() && std::env::var_os("VICTORY_GPU_RO_SKIP").is_none_or(|v| v != "0")
    })
}

/// Verification mode (`VICTORY_GPU_RO_CHECK=1`, off by default): keeps full
/// UAV ranges declared and warns if any GPU compare pass ever sees a changed
/// 64 KiB piece inside a GPU-read-only region.
pub(crate) fn gpu_ro_check() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_GPU_RO_CHECK").is_some_and(|v| v == "1"))
}

/// Bytes of shader UAV write declarations clipped away as GPU-read-only since
/// the last frame-rate line.
pub(crate) static GPU_RO_LEFT: AtomicU64 = AtomicU64::new(0);

/// Records `[at, at + len)` as GPU-read-only title memory.
pub fn title_memory_gpu_readonly(at: usize, len: usize) {
    let Some(end) = (at as u64).checked_add(len as u64) else {
        return;
    };
    let start = at as u64;
    if len == 0 {
        return;
    }
    let mut all = GPU_READONLY.write().unwrap_or_else(|e| e.into_inner());
    let mut merged = Vec::with_capacity(all.len() + 1);
    let mut inserted = false;
    let (mut cur_s, mut cur_e) = (start, end);
    for &(a, b) in all.iter() {
        if b < cur_s {
            merged.push((a, b));
        } else if a > cur_e {
            if !inserted {
                merged.push((cur_s, cur_e));
                inserted = true;
            }
            merged.push((a, b));
        } else {
            cur_s = cur_s.min(a);
            cur_e = cur_e.max(b);
        }
    }
    if !inserted {
        merged.push((cur_s, cur_e));
    }
    *all = merged;
    update_gpu_ro_bounds(&all);
    drop(all);
    tracing::info!(
        start = format_args!("{start:#x}"),
        len = format_args!("{len:#x}"),
        "GPU-read-only title memory noted (VICTORY_GPU_RO_SKIP={})",
        u8::from(gpu_ro_skip())
    );
}

/// Removes `[at, at + len)` from GPU-read-only tracking (splitting any larger
/// interval that contains it).
pub fn title_memory_gpu_writable(at: usize, len: usize) {
    if len == 0 {
        return;
    }
    let start = at as u64;
    let end = start.saturating_add(len as u64);
    let hi = GPU_READONLY_BOUNDS[1].load(Ordering::Relaxed);
    if hi <= start || GPU_READONLY_BOUNDS[0].load(Ordering::Relaxed) >= end {
        return;
    }
    let mut all = GPU_READONLY.write().unwrap_or_else(|e| e.into_inner());
    let mut next = Vec::with_capacity(all.len() + 1);
    for &(a, b) in all.iter() {
        if b <= start || a >= end {
            next.push((a, b));
        } else {
            if a < start {
                next.push((a, start));
            }
            if b > end {
                next.push((end, b));
            }
        }
    }
    *all = next;
    update_gpu_ro_bounds(&all);
}

/// Lock-free check whether any GPU-read-only interval extends past `at`.
pub(crate) fn has_gpu_readonly_from(at: usize) -> bool {
    GPU_READONLY_BOUNDS[1].load(Ordering::Relaxed) > at as u64
}

/// The title let go of `[at, at + len)` (`len` 0: fallback when the caller
/// could not resolve an allocation extent): GPU-read-only intervals in it are
/// forgotten.
pub(crate) fn gpu_readonly_freed(at: usize, len: usize) {
    let start = at as u64;
    if GPU_READONLY_BOUNDS[1].load(Ordering::Relaxed) <= start {
        return;
    }
    if len != 0 {
        title_memory_gpu_writable(at, len);
        return;
    }
    let mut all = GPU_READONLY.write().unwrap_or_else(|e| e.into_inner());
    let before = all.len();
    all.retain(|&(a, _)| a != start);
    if all.len() != before {
        update_gpu_ro_bounds(&all);
    }
}

/// Whether `[start, start + len)` overlaps any GPU-read-only region.
pub(crate) fn overlaps_gpu_readonly(start: u64, len: u64) -> bool {
    let end = start.saturating_add(len);
    if len == 0
        || GPU_READONLY_BOUNDS[1].load(Ordering::Relaxed) <= start
        || GPU_READONLY_BOUNDS[0].load(Ordering::Relaxed) >= end
    {
        return false;
    }
    let all = GPU_READONLY.read().unwrap_or_else(|e| e.into_inner());
    let i = all.partition_point(|&(_, b)| b <= start);
    all.get(i).is_some_and(|&(a, _)| a < end)
}

/// Subtracts GPU-read-only regions from `[start, start + len)`.
/// Returns `None` when nothing overlaps (fast path, zero allocation), or
/// `Some(remaining)` with the GPU-writable sub-ranges inside `[start, end)`.
fn writable_subranges(start: u64, len: u64) -> Option<Vec<(u64, u64)>> {
    let end = start.saturating_add(len);
    if len == 0
        || GPU_READONLY_BOUNDS[1].load(Ordering::Relaxed) <= start
        || GPU_READONLY_BOUNDS[0].load(Ordering::Relaxed) >= end
    {
        return None;
    }
    let all = GPU_READONLY.read().unwrap_or_else(|e| e.into_inner());
    let mut i = all.partition_point(|&(_, b)| b <= start);
    if all.get(i).is_none_or(|&(a, _)| a >= end) {
        return None;
    }
    let mut out = Vec::new();
    let mut cursor = start;
    while let Some(&(a, b)) = all.get(i) {
        if a >= end {
            break;
        }
        if a > cursor {
            out.push((cursor, a));
        }
        cursor = cursor.max(b.min(end));
        if cursor >= end {
            break;
        }
        i += 1;
    }
    if cursor < end {
        out.push((cursor, end));
    }
    Some(out)
}

/// Whether what shaders write into copies in the card's memory of
/// write-combined title memory stays on the card and is not compared,
/// fetched and merged into title memory (`VICTORY_WC_NO_BACK=1`; off by
/// default: an experiment).
///
/// The write-back of shader writes (`Shadow::gpu_writes`: hashes after
/// sends, compare passes after the lists, fetches of the pieces that differ
/// and their merge into title memory) keeps title memory the newest for the
/// title's CPU. Of what the gameplay frame compared (log
/// coolfox-20261126-184458), seven of the eight largest ranges, about 360 of
/// 730 MB a frame, lie in the title's write-combined memory (protection
/// 0x2404: 2.2 and 3.2 GB), and 36 MB a frame of it came back.
///
/// What it risks, and why it may hold:
/// - The title's CPU reading what shaders wrote there reads older bytes.
///   Write-combined memory is what the CPU writes and the GPU reads; read
///   back it is uncached on the console too, and results the CPU reads go
///   to cacheable memory.
/// - A page the CPU writes goes up whole from title memory (as before) and
///   so takes back what shaders wrote in the same 4 KiB page since: mixed
///   pages lose the shaders' bytes (with the write-back they were in title
///   memory). Not the dwords alone (the `send_changed` dwords-only path was
///   deleted with the dense mirror in stage S4.2; history: there the title
///   writing a value it wrote before - a counter set to 0 again - would not
///   go up).
/// - Another host copy of the same bytes (a texture placed there) does not
///   see what shaders wrote through title memory.
fn wc_no_back() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_WC_NO_BACK").is_some_and(|v| v == "1"))
}

/// The smallest copy whose shader writes [`wc_no_back`] leaves on the card,
/// in bytes (`VICTORY_WC_NO_BACK_MIN_KB`, 0 unset: all). With every copy
/// left, the 4070 SUPER's cutscenes went near black (run xd-wcnoback,
/// 2026-11-26: small results the title reads back, such as exposure, came
/// back stale) while most of the saving is in a few ranges of hundreds of MB.
fn wc_no_back_min() -> u64 {
    static MIN: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MIN.get_or_init(|| {
        std::env::var("VICTORY_WC_NO_BACK_MIN_KB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0) * 1024
    })
}

/// The active cutoff for leaving a WC copy's shader writes on the card.
fn wc_no_back_cutoff() -> Option<u64> {
    wc_no_back().then(wc_no_back_min)
}

/// Bytes shaders were declared to write in write-combined copies and that
/// were left on the card ([`wc_no_back`]), since the last frame-rate line.
pub(crate) static WC_LEFT: AtomicU64 = AtomicU64::new(0);

/// Whether a title buffer in write-combined memory gets one copy, in card
/// memory the CPU maps (`D3D12_HEAP_TYPE_GPU_UPLOAD`: a resizable BAR, this
/// PC's 4070 SUPER has a 16 GiB one) instead of two sides
/// (`VICTORY_WC_BAR=1`; off by default). Honor the write-back size policy:
/// small shader results can feed title CPU reads or refreshes of other copies.
/// `VICTORY_WC_BAR=2` selects the original policy for comparison.
///
/// Refreshes write title memory into the mapping through the bus (as they
/// write a CPU's side now); shaders read and write the card's memory; there
/// is no CPU's side, no send of what changed (a copy on the card before each
/// submission), no hashes and no compare, and what shaders write stays
/// there as with [`wc_no_back`], whose risks it takes: the CPU reading the
/// mapping would cross the bus a few bytes at a time, so nothing of ours
/// reads it for shader writes. A refresh writes whole pages, so a page the
/// title writes takes back what shaders wrote in it.
///
/// What it costs: the same card memory as the card's side of a copy with
/// two sides, counted with them ([`card_limits`]) and made only while a
/// fifth of the budget is free; the PC's memory of the CPU's side is saved.
/// Copies already made, or turned down for room, keep their two sides or
/// stay in the PC's memory.
fn wc_bar(len: u64) -> bool {
    static MODE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let mode = MODE.get_or_init(|| std::env::var("VICTORY_WC_BAR").ok());
    wc_bar_allowed(mode.as_deref(), wc_no_back_cutoff(), len)
}

fn wc_bar_allowed(mode: Option<&str>, cutoff: Option<u64>, len: u64) -> bool {
    match mode {
        Some("1") => cutoff.is_some_and(|min| len >= min),
        Some("2") => true,
        _ => false,
    }
}

/// A buffer of `size` bytes in card memory the CPU maps, for [`wc_bar`],
/// counted with the card sides of copies ([`card_limits`]).
fn wc_mapped_for(size: u64) -> Option<(ID3D12Resource, *mut u8)> {
    let (_, most) = card_limits();
    if size >= 1 << 30 {
        return None;
    }
    let host = host()?;
    if let Some([budget, used, ..]) = host.video_memory()
        && used + size > budget / 10 * 8
    {
        return None;
    }
    if CARD_BYTES[0].fetch_add(size, Ordering::Relaxed) + size > most {
        CARD_BYTES[0].fetch_sub(size, Ordering::Relaxed);
        return None;
    }
    let made = host.mapped_card_buffer(size, true);
    if made.is_none() {
        CARD_BYTES[0].fetch_sub(size, Ordering::Relaxed);
    }
    made
}



/// How much of title memory a refresh reads a call (`VICTORY_READ_CHUNK_KB`; 64 KiB by
/// default; 4 = a page a time, as before). One `copy_mapped` is one `ReadProcessMemory`
/// call, and the refresh reads some 40 MB a frame: a page a call is some 10,000 kernel
/// calls, a chunk 64 KiB one 640. The pages are looked at one by one inside the chunk, so
/// what the refresh does with the bytes is unchanged.
fn read_chunk() -> usize {
    static CHUNK: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CHUNK.get_or_init(|| {
        std::env::var("VICTORY_READ_CHUNK_KB")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .filter(|kb| (4..=1024).contains(kb) && kb.is_power_of_two())
            .unwrap_or(64)
            << 10
    })
}

/// [`read_chunk`] in KiB, for the frame line.
pub(crate) fn read_chunk_kb() -> usize {
    read_chunk() >> 10
}

/// Title reads by call site, since the last frame line (`VICTORY_READ_STAT=1`): calls and
/// bytes. The refresh, the landings and the merges each read title memory their own way; this
/// is where the 75,000-235,000 reads a frame are attributed.
pub(crate) static READ_SITES: [[std::sync::atomic::AtomicU64; 2]; 9] =
    [const { [const { std::sync::atomic::AtomicU64::new(0) }; 2] }; 9];

/// [`READ_SITES`]'s sites, in the frame line's order. (The landing echo's `landed` site was removed
/// in stage S4.3 with the echo itself - S4.2 deleted the read path - so the indices below are the
/// ones left.)
pub(crate) const READ_SITE_NAMES: [&str; 9] = [
    "refresh",
    "copy-card",
    "copy-memory",
    "under-writes",
    "card-merge",
    "relay-merge",
    "copy-back",
    "land-back",
    "send-title",
];
pub(crate) const READ_SITE_REFRESH: usize = 0;
pub(crate) const READ_SITE_COPY: usize = 1;
pub(crate) const READ_SITE_UNDER: usize = 3;
pub(crate) const READ_SITE_CARD_MERGE: usize = 4;
pub(crate) const READ_SITE_RELAY_MERGE: usize = 5;
pub(crate) const READ_SITE_COPY_BACK: usize = 6;
pub(crate) const READ_SITE_LAND_BACK: usize = 7;
/// The send bridge's title read (`send::take`): the bytes a submission copies out of title memory
/// into its own upload memory. Counted when `VICTORY_READ_STAT=1`, like every site.
pub(crate) const READ_SITE_SEND_TITLE: usize = 8;

/// [`READ_SITE_COPY`] of a copy outside the card's memory (its CPU side is the only side).
pub(crate) const READ_SITE_COPY_MEMORY: usize = 2;

/// Counts one title read of `len` bytes at `site` (nothing when `VICTORY_READ_STAT` is off).
pub(crate) fn read_site(site: usize, len: usize) {
    if crate::host::read_stat() {
        READ_SITES[site][0].fetch_add(1, Ordering::Relaxed);
        READ_SITES[site][1].fetch_add(len as u64, Ordering::Relaxed);
    }
}

/// [`READ_SITES`], taken.
pub(crate) fn read_site_stats() -> [[u64; 2]; 9] {
    std::array::from_fn(|i| [READ_SITES[i][0].swap(0, Ordering::Relaxed), READ_SITES[i][1].swap(0, Ordering::Relaxed)])
}

/// Since the last frame-rate line, of pages taken into copies in the
/// card's memory: bytes compared, those of pages that held the same, bytes to
/// go up, and the runs they are. Written only by the two-sided by-address
/// arena's refresh/send path (`VICTORY_ARENA_ONE=0`, [`Shadow::take`]); the
/// shipping one-buffer path sends from title memory and writes none of it, so
/// the frame line's "pages taken for the card" reads zero there. History: this
/// counted the deleted `send_changed` pages of the dense mirror.
static SEND: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// [`SEND`], taken.
#[cfg(feature = "diagnostics")]
pub(crate) fn send_stats() -> [u64; 4] {
    [0, 1, 2, 3].map(|i| SEND[i].swap(0, Ordering::Relaxed))
}

/// Whether what shaders wrote goes into title memory run by run
/// ([`put_changed`]; on by default, `VICTORY_EXACT_BACK=0` writes the whole
/// stretch from the first changed byte to the last, as before).
pub(crate) fn exact_back() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_EXACT_BACK").is_none_or(|v| v != "0"))
}

/// Since the last frame-rate line: pieces put back by [`put_changed`], the
/// writes they took, the bytes written, and the pieces whose runs were
/// joined over bytes that had not changed.
pub(crate) static PUT: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The dwords (of title memory from `at` on) where `merged` differs from
/// `title`, as (offset, bytes) in order, joined where at most `gap` bytes
/// lie between.
fn dword_runs(at: usize, title: &[u8], merged: &[u8], gap: usize) -> Vec<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (from, n) in changed_runs(merged, title) {
        // Shaders write dwords: the whole of each.
        let lo = ((at + from) & !3).max(at) - at;
        let hi = ((at + from + n + 3) & !3).min(at + title.len()) - at;
        match runs.last_mut() {
            Some((a, len)) if lo <= *a + *len + gap => *len = (*len).max(hi - *a),
            _ => runs.push((lo, hi - lo)),
        }
    }
    runs
}

/// [`dword_runs`] with no gap, the fast way where it can be: a frame compares
/// 12 MB this way and finds 80,000 runs.
fn word_runs(at: usize, title: &[u8], held: &[u8]) -> Vec<(usize, usize)> {
    #[cfg(target_arch = "x86_64")]
    if at.is_multiple_of(4) && title.len().is_multiple_of(4) && title.len() == held.len() && std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the processor has AVX2, and the lengths are the same.
        return unsafe { word_runs_avx2(title, held) };
    }
    dword_runs(at, title, held, 0)
}

/// # Safety
/// AVX2, and two slices of one length, whole words.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn word_runs_avx2(title: &[u8], held: &[u8]) -> Vec<(usize, usize)> {
    use std::arch::x86_64::*;
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut push = |from: usize, len: usize| match runs.last_mut() {
        Some((a, n)) if *a + *n == from => *n += len,
        _ => {
            if runs.is_empty() {
                runs.reserve(128);
            }
            runs.push((from, len));
        }
    };
    let n = title.len();
    let mut i = 0;
    while i + 256 <= n {
        let mut differ = 0u64;
        for k in 0..8 {
            // SAFETY: inside both slices (`i + 256 <= n`).
            let same = unsafe {
                _mm256_cmpeq_epi32(
                    _mm256_loadu_si256(title.as_ptr().add(i + 32 * k).cast()),
                    _mm256_loadu_si256(held.as_ptr().add(i + 32 * k).cast()),
                )
            };
            differ |= u64::from(!_mm256_movemask_ps(_mm256_castsi256_ps(same)) as u8) << (8 * k);
        }
        while differ != 0 {
            let first = differ.trailing_zeros();
            let count = (differ >> first).trailing_ones();
            push(i + 4 * first as usize, 4 * count as usize);
            if first + count >= 64 {
                break;
            }
            differ &= u64::MAX << (first + count);
        }
        i += 256;
    }
    while i + 4 <= n {
        if title[i..i + 4] != held[i..i + 4] {
            push(i, 4);
        }
        i += 4;
    }
    runs
}

/// Fused single-pass [`word_runs`] + in-place update of `held` from `title`:
/// writes each differing 32-byte AVX2 chunk into `held` during the compare
/// pass itself, avoiding a second pass and tens of thousands of tiny
/// `copy_from_slice` calls per frame.
fn word_runs_and_update(at: usize, title: &[u8], held: &mut [u8]) -> Vec<(usize, usize)> {
    #[cfg(target_arch = "x86_64")]
    if at.is_multiple_of(4) && title.len().is_multiple_of(4) && title.len() == held.len() && std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the processor has AVX2, and the lengths are the same.
        return unsafe { word_runs_and_update_avx2(title, held) };
    }
    let runs = dword_runs(at, title, held, 0);
    for &(a, len) in &runs {
        held[a..a + len].copy_from_slice(&title[a..a + len]);
    }
    runs
}

/// # Safety
/// AVX2, and two slices of one length, whole words.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn word_runs_and_update_avx2(title: &[u8], held: &mut [u8]) -> Vec<(usize, usize)> {
    use std::arch::x86_64::*;
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut push = |from: usize, len: usize| match runs.last_mut() {
        Some((a, n)) if *a + *n == from => *n += len,
        _ => {
            if runs.is_empty() {
                runs.reserve(128);
            }
            runs.push((from, len));
        }
    };
    let n = title.len();
    let mut i = 0;
    while i + 256 <= n {
        let mut differ = 0u64;
        for k in 0..8 {
            // SAFETY: inside both slices (`i + 256 <= n`).
            let mask = unsafe {
                let tv = _mm256_loadu_si256(title.as_ptr().add(i + 32 * k).cast());
                let hp = held.as_mut_ptr().add(i + 32 * k).cast();
                let hv = _mm256_loadu_si256(hp);
                let same = _mm256_cmpeq_epi32(tv, hv);
                let m = !_mm256_movemask_ps(_mm256_castsi256_ps(same)) as u8;
                if m != 0 {
                    // Matching dwords in `tv` equal `hv`, so storing all 32
                    // bytes updates only the differing dwords in one instruction.
                    _mm256_storeu_si256(hp, tv);
                }
                m
            };
            differ |= u64::from(mask) << (8 * k);
        }
        while differ != 0 {
            let first = differ.trailing_zeros();
            let count = (differ >> first).trailing_ones();
            push(i + 4 * first as usize, 4 * count as usize);
            if first + count >= 64 {
                break;
            }
            differ &= u64::MAX << (first + count);
        }
        i += 256;
    }
    while i + 4 <= n {
        if title[i..i + 4] != held[i..i + 4] {
            held[i..i + 4].copy_from_slice(&title[i..i + 4]);
            push(i, 4);
        }
        i += 4;
    }
    runs
}

/// Whether the pages of [`Shadow::merge_under_writes`] are compared on several
/// threads (`VICTORY_UNDER_WIDE=0`: on the submitting one).
fn under_wide() -> bool {
    crate::toggled!("VICTORY_UNDER_WIDE")
}

/// What shaders wrote goes into title memory from `at` on: `title` is what
/// was read there, `merged` the same with their bytes put in. Only the
/// dwords that differ are written. The whole stretch from the first changed
/// byte to the last was: between the read and the write the title's own
/// threads, or data streamed in, may have written the bytes between (a heap
/// holds what shaders write beside what the CPU does), and those writes were
/// undone. Beside running title threads (the relay) that is a piece of
/// memory going back in time now and then: runs pool1, blame1 and seriess2
/// ended in the title decoding garbage.
///
/// shortcut: a piece with very many runs has them joined over small gaps,
/// where the old race is left.
fn put_changed(at: usize, title: &[u8], merged: &[u8]) -> usize {
    // A size answered at the builder's call stays: the builder's own store
    // lands frames later (`crate::dxr`).
    let kept = crate::dxr::keep_answers(at, title, merged);
    let merged = kept.as_deref().unwrap_or(merged);
    crate::watch::landing(at, title.len());
    if !exact_back() {
        crate::host::write_mapped(at as *mut u8, merged.as_ptr(), merged.len());
        return merged.len();
    }
    if crate::safecopy::on() {
        PUT[0].fetch_add(1, Ordering::Relaxed);
        PUT[2].fetch_add(merged.len() as u64, Ordering::Relaxed);
        let since = crate::watch::changes();
        // SAFETY: title memory; a page of it that is not there fails the
        // put, and the rest is put page by page.
        if unsafe { crate::safecopy::put_changed(at as *mut u8, title, merged) } {
            return merged.len();
        }
        let mut from = 0;
        while from < merged.len() {
            let n = (4096 - (at + from) % 4096).min(merged.len() - from);
            let (was, now) = (&title[from..from + n], &merged[from..from + n]);
            // SAFETY: as above.
            let put = || unsafe { crate::safecopy::put_changed((at + from) as *mut u8, was, now) };
            // A page that is away only while the runtime changes a mapping
            // beside it gets its bytes when that is done.
            if !put() && !crate::watch::again_after_change(since, put) {
                crate::watch::lost("what shaders wrote", at + from, n);
            }
            from += n;
        }
        return merged.len();
    }
    let mut runs = word_runs(at, title, merged);
    if runs.len() > 64 {
        runs = dword_runs(at, title, merged, 32);
        PUT[3].fetch_add(1, Ordering::Relaxed);
    }
    let mut written = 0;
    for &(from, n) in &runs {
        crate::host::write_mapped((at + from) as *mut u8, merged[from..].as_ptr(), n);
        written += n;
    }
    PUT[0].fetch_add(1, Ordering::Relaxed);
    PUT[1].fetch_add(runs.len() as u64, Ordering::Relaxed);
    PUT[2].fetch_add(written as u64, Ordering::Relaxed);
    written
}

/// For `crate::land`'s measurement: a piece as [`Shadow::card_merge_relay`]
/// lands it without `VICTORY_LAND`: `n` bytes at `now`, `held` what the CPU's
/// side held, both the caller's alone.
#[cfg(test)]
pub(crate) fn land_as_before(start: usize, now: usize, held: usize, n: usize, title: &mut Vec<u8>) {
    // SAFETY: the caller's.
    let (gpu, held) = unsafe { (std::slice::from_raw_parts(now as *const u8, n), std::slice::from_raw_parts_mut(held as *mut u8, n)) };
    let Some(first) = first_difference(gpu, held) else {
        return;
    };
    let last = last_difference(gpu, held).unwrap_or(first);
    let n = last + 1 - first;
    title.clear();
    title.resize(n, 0);
    assert!(crate::host::read_into((start + first) as *const u8, title));
    let was = title.clone();
    if merge_piece(&gpu[first..=last], &mut held[first..=last], title) {
        put_changed(start + first, &was, title);
    }
}

#[cfg(test)]
mod merge_tests {
    use super::{PIECE, back_piece, changed_runs, dword_runs, put_changed, word_runs};

    /// A piece put back takes the GPU's bytes where the copy changed and
    /// the title's everywhere else, reads and writes title memory only from
    /// the first change to the last, and its scratch holds that stretch and
    /// no more: not the 64 KiB per range it once was.
    #[test]
    fn a_piece_put_back_reads_only_its_stretch() {
        let old: Vec<u8> = (0..PIECE).map(|i| (i * 7 + i / 251) as u8).collect();
        // The title wrote 7 and 40,000 since the snapshot; the GPU wrote 5,
        // 9 and 40,000 (the GPU's byte wins where both wrote).
        let mut title_memory = old.clone();
        title_memory[7] ^= 0x11;
        title_memory[40_000] ^= 0x22;
        let mut host = old.clone();
        for at in [5, 9] {
            host[at] ^= 0x33;
        }
        let gpu = host.clone();
        let mut scratch = Vec::new();
        let (mut mask, mut runs) = (Vec::new(), Vec::new());
        let mut asked = None;
        let read = |first: usize, into: &mut [u8]| {
            asked = Some((first, into.len()));
            into.copy_from_slice(&title_memory[first..first + into.len()]);
            true
        };
        assert_eq!(back_piece(&mut host, &old, &mut scratch, &mut mask, &mut runs, read), Some((5, 5)));
        assert_eq!(asked, Some((5, 5)));
        let mut wanted = title_memory[5..10].to_vec();
        wanted[0] = gpu[5];
        wanted[4] = gpu[9];
        assert_eq!(scratch, wanted);
        assert_eq!(host[5..10], wanted);
        // Only the GPU's two bytes are written back (upstream #2009).
        assert_eq!(runs, [(0, 1), (4, 1)]);
        // The copy outside the stretch is left as it was.
        assert!(host[..5] == gpu[..5] && host[10..] == gpu[10..]);
        assert!(scratch.capacity() < PIECE / 2, "scratch of {} bytes for a stretch of 5", scratch.capacity());

        // Nothing differs: title memory is not read.
        let mut same = old.clone();
        assert_eq!(back_piece(&mut same, &old, &mut scratch, &mut mask, &mut runs, |_, _| unreachable!()), None);
        // Title memory not there: nothing to write, the copy unchanged.
        let mut host = gpu.clone();
        assert_eq!(back_piece(&mut host, &old, &mut scratch, &mut mask, &mut runs, |_, _| false), None);
        assert!(host == gpu);
        // The GPU wrote what the title holds already: nothing to write.
        let mut title_memory = old.clone();
        title_memory[5] = gpu[5];
        title_memory[9] = gpu[9];
        let mut host = gpu.clone();
        let read = |first: usize, into: &mut [u8]| {
            into.copy_from_slice(&title_memory[first..first + into.len()]);
            true
        };
        assert_eq!(back_piece(&mut host, &old, &mut scratch, &mut mask, &mut runs, read), None);
        // A whole piece changed: the scratch grows to it.
        let mut host: Vec<u8> = old.iter().map(|b| !b).collect();
        assert_eq!(back_piece(&mut host, &old, &mut scratch, &mut mask, &mut runs, |_, into| into.len() == PIECE), Some((0, PIECE)));
        assert_eq!(scratch.len(), PIECE);
    }

    /// A byte the shader and the title both changed while the GPU ran keeps
    /// the title's (the shader computed it from the copy's older data); a
    /// byte only the shader changed goes back, and only such bytes are in
    /// the runs to write (PalmVIDev e0b70476, upstream #2009).
    #[test]
    fn a_byte_both_changed_keeps_the_titles_and_only_gpu_bytes_are_written() {
        let old = vec![1u8, 2, 3, 4, 5, 6];
        let mut host = old.clone();
        host[1] = 20; // the GPU alone
        host[3] = 40; // both
        host[4] = 50; // the GPU alone
        let mut title_memory = old.clone();
        title_memory[3] = 44;
        title_memory[5] = 66; // the title alone
        let (mut scratch, mut mask, mut runs) = (Vec::new(), Vec::new(), Vec::new());
        let read = |first: usize, into: &mut [u8]| {
            into.copy_from_slice(&title_memory[first..first + into.len()]);
            true
        };
        assert_eq!(back_piece(&mut host, &old, &mut scratch, &mut mask, &mut runs, read), Some((1, 4)));
        assert_eq!(scratch, [20, 3, 44, 50], "the title's byte where both changed");
        assert_eq!(host[1..5], [20, 3, 44, 50], "the copy takes the result");
        assert_eq!(runs, [(0, 1), (3, 1)], "the GPU's bytes only");
    }


    /// What shaders wrote reaches a page that is away only while the runtime
    /// changes a mapping; a page that stays away loses it, and nothing else.
    #[test]
    fn a_put_waits_for_a_change_of_mapping() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, PAGE_READWRITE, VirtualAlloc, VirtualFree,
        };
        // SAFETY: a reservation of ours, nothing of it committed.
        let at = unsafe { VirtualAlloc(std::ptr::null(), 1 << 16, MEM_RESERVE, PAGE_NOACCESS) } as usize;
        assert_ne!(at, 0);
        put_changed(at, &[0; 64], &[3; 64]);
        let (began, wait) = std::sync::mpsc::channel();
        let change = std::thread::spawn(move || {
            let _changing = crate::watch::title_memory_remapping();
            began.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(50));
            // SAFETY: the reservation's first page.
            assert!(!unsafe { VirtualAlloc(at as _, 4096, MEM_COMMIT, PAGE_READWRITE) }.is_null());
        });
        wait.recv().unwrap();
        put_changed(at, &[0; 64], &[1; 64]);
        change.join().unwrap();
        // SAFETY: committed by now.
        assert_eq!(unsafe { std::slice::from_raw_parts(at as *const u8, 64) }, [1; 64]);
        // SAFETY: our reservation.
        unsafe { VirtualFree(at as _, 0, MEM_RELEASE) };
    }

    /// Whole dwords around every changed byte and no other, whatever the
    /// alignment; small gaps joined only when asked.
    #[test]
    fn dword_runs_hold_the_dwords_that_changed() {
        let title: Vec<u8> = (0..200u32).map(|i| (i * 7 + 3) as u8).collect();
        for at in [0x1000usize, 0x1001, 0x1002, 0x1003] {
            for changes in [vec![0], vec![199], vec![5, 6], vec![8, 12, 40, 41, 43, 120]] {
                let mut merged = title.clone();
                for &c in &changes {
                    merged[c] ^= 0x55;
                }
                let runs = dword_runs(at, &title, &merged, 0);
                let held: Vec<usize> = runs.iter().flat_map(|&(a, n)| a..a + n).collect();
                let mut expect: Vec<usize> = (0..200).filter(|i| changes.iter().any(|c| (at + c) / 4 == (at + i) / 4)).collect();
                expect.dedup();
                assert_eq!(held, expect, "{at:#x} {changes:?}");
                let joined = dword_runs(at, &title, &merged, 32);
                assert!(joined.len() <= runs.len());
                assert!(runs.iter().all(|r| joined.iter().any(|j| j.0 <= r.0 && r.0 + r.1 <= j.0 + j.1)));
            }
        }
        assert!(dword_runs(0, &title, &title, 0).is_empty());
    }

    /// The runs hold exactly the bytes that differ: putting them into the
    /// old bytes gives the new ones, and no run holds an equal byte.
    /// What looking at a page that did not change costs, against the look
    /// eight bytes at a time that it was (a frame has some 250 of them, on
    /// the submitting thread). Run with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn runs_of_equal_pages() {
        let (a, b) = (vec![7u8; 64 << 10], vec![7u8; 64 << 10]);
        let eights = || {
            let (now, was) = (std::hint::black_box(&a), std::hint::black_box(&b));
            let mut i = 0;
            while i + 8 <= now.len() && now[i..i + 8] == was[i..i + 8] {
                i += 8;
            }
            std::hint::black_box(i);
        };
        let best = |f: &dyn Fn()| {
            (0..500)
                .map(|_| {
                    let t = std::time::Instant::now();
                    f();
                    t.elapsed().as_secs_f64() * 1e6
                })
                .fold(f64::MAX, f64::min)
        };
        let runs = || drop(std::hint::black_box(changed_runs(std::hint::black_box(&a), std::hint::black_box(&b))));
        println!("64 KiB that are the same: {:.1} us by eights, {:.1} us now", best(&eights), best(&runs));
    }

    #[test]
    fn word_runs_are_the_dword_runs() {
        let mut seed = 7u32;
        let mut random = move || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed >> 8
        };
        for round in 0..200 {
            let n = 4 * (random() as usize % 400);
            let was: Vec<u8> = (0..n).map(|_| random() as u8).collect();
            let mut now = was.clone();
            for _ in 0..random() % 200 {
                if n == 0 {
                    break;
                }
                let at = random() as usize % n;
                let len = (random() as usize % 24).min(n - at);
                for b in &mut now[at..at + len] {
                    *b = random() as u8;
                }
            }
            assert_eq!(word_runs(0x1000, &now, &was), dword_runs(0x1000, &now, &was, 0), "round {round}");
        }
    }

    #[test]
    fn word_runs_and_update_matches_word_runs_and_copies_exactly() {
        let mut seed = 19u32;
        let mut random = move || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed >> 8
        };
        let check = |at: usize, title: &[u8], was: &[u8], tag: &str| {
            let expected_runs = word_runs(at, title, was);
            let mut held = was.to_vec();
            let got_runs = super::word_runs_and_update(at, title, &mut held);
            assert_eq!(got_runs, expected_runs, "runs mismatch ({tag})");
            assert_eq!(held, title, "updated bytes mismatch ({tag})");
        };
        for round in 0..200 {
            let n = 4 * (random() as usize % 512);
            let was: Vec<u8> = (0..n).map(|_| random() as u8).collect();
            let mut title = was.clone();
            for _ in 0..random() % 200 {
                if n == 0 {
                    break;
                }
                let at = random() as usize % n;
                let len = (random() as usize % 32).min(n - at);
                for b in &mut title[at..at + len] {
                    *b = random() as u8;
                }
            }
            check(0x1000, &title, &was, &format!("aligned round {round}"));
        }
        // Fallback path: unaligned `at` and odd lengths.
        for &(at, n) in &[(0x1001, 0), (0x1001, 1), (0x1001, 19), (0x1003, 275), (0x1000, 37)] {
            let was: Vec<u8> = (0..n).map(|i| (i * 7 + 3) as u8).collect();
            let title: Vec<u8> = was.iter().enumerate().map(|(i, &b)| if i % 3 == 0 { b ^ 0x5a } else { b }).collect();
            check(at, &title, &was, &format!("fallback at={at:#x} n={n}"));
        }
        // All-differ (exercises 64-word `first + count >= 64` break) and none-differ.
        for &n in &[0usize, 4, 256, 512, 772] {
            let was: Vec<u8> = (0..n).map(|i| i as u8).collect();
            let all_diff: Vec<u8> = was.iter().map(|&b| b ^ 0xff).collect();
            check(0x1000, &all_diff, &was, &format!("all-differ n={n}"));
            check(0x1000, &was, &was, &format!("none-differ n={n}"));
        }
    }

    #[test]
    fn changed_runs_are_exactly_the_bytes_that_differ() {
        let was: Vec<u8> = (0..300u32).map(|i| (i * 13 + 5) as u8).collect();
        for changes in [vec![], vec![0], vec![299], vec![7, 8, 9], vec![7, 9], vec![15, 16, 17, 23, 24, 64, 65, 66, 67, 68, 69, 70, 71, 72, 298, 299]] {
            let mut now = was.clone();
            for &at in &changes {
                now[at] ^= 0x41;
            }
            let runs = changed_runs(&now, &was);
            let mut put = was.clone();
            let mut held = Vec::new();
            for &(at, n) in &runs {
                assert!(n > 0);
                put[at..at + n].copy_from_slice(&now[at..at + n]);
                held.extend(at..at + n);
            }
            assert_eq!(put, now, "{changes:?}");
            assert_eq!(held, changes, "{changes:?}");
            // Runs do not touch: two that did would be one.
            assert!(runs.windows(2).all(|w| w[0].0 + w[0].1 < w[1].0), "{changes:?}");
        }
        assert!(changed_runs(&[], &[]).is_empty());
    }
}

/// Host copies alive (also those only a list, a descriptor pass or a
/// snapshot still holds) and the bytes of title memory they copy.
static LIVE: [std::sync::atomic::AtomicU64; 2] = [const { std::sync::atomic::AtomicU64::new(0) }; 2];

impl Drop for Shadow {
    fn drop(&mut self) {
        if self.place.is_some() {
            // Never counted with the copies (`Shadow::placed`); counted as directly backed.
            crate::inplace::gone(self.window, self.len);
            crate::residency::direct_freed(self.window, self.len);
            return;
        }
        crate::residency::fallback_freed(self.fallback.0, self.fallback.1);
        LIVE[0].fetch_sub(1, Ordering::Relaxed);
        LIVE[1].fetch_sub(self.len, Ordering::Relaxed);
        if self.kept.get_mut().unwrap_or_else(|e| e.into_inner()).1 {
            KEPT_BYTES.fetch_sub(self.len, Ordering::Relaxed);
        }
        let window = self.window;
        if self.mapped && window {
            WINDOW_MAPPED_BYTES.fetch_sub(self.len, Ordering::Relaxed);
        } else if self.mapped && self.mapped_card.is_none() {
            // A write-combined buffer's (`wc_bar`), counted with card sides.
            CARD_BYTES[0].fetch_sub(self.width(), Ordering::Relaxed);
        }
        if self.mapped_own != 0 {
            MAPPED_READONLY_BYTES.fetch_sub(self.mapped_own, Ordering::Relaxed);
        }
        if self.arena_one == Arena::OnCard {
            ARENA_CARD_BYTES.fetch_sub(self.len, Ordering::Relaxed);
        } else if self.arena_one == Arena::Spilled {
            ARENA_SPILLED_BYTES.fetch_sub(self.len, Ordering::Relaxed);
        }
        let unpromoted = self.pre_state.is_none();
        if let Some(card) = &mut self.card {
            if unpromoted {
                // It never got its pre-state: the copies-with-no-CPU-side figure goes with it.
                PRE_STATE_NONE_BYTES.fetch_sub(card.size, Ordering::Relaxed);
                PRE_STATE_NONE_COPIES.fetch_sub(1, Ordering::Relaxed);
            }
            if card.arena == Arena::OnCard {
                ARENA_CARD_BYTES.fetch_sub(card.size, Ordering::Relaxed);
            } else if card.arena == Arena::Spilled {
                ARENA_SPILLED_BYTES.fetch_sub(card.size, Ordering::Relaxed);
            } else if window && self.fallback.0 == 0 {
                // Only a device-local side is charged to the windows' budget: a window whose
                // second side is system memory is in the placement ledger instead.
                WINDOW_CARD_BYTES.fetch_sub(card.size, Ordering::Relaxed);
            } else {
                CARD_BYTES[0].fetch_sub(card.size, Ordering::Relaxed);
            }
            if card.before.get_mut().is_some() {
                CARD_BYTES[1].fetch_sub(card_hash_bytes(card.size), Ordering::Relaxed);
            }
        }
        // A read-only Mapped-class copy has no Card to give its card-budget charge back from.
        if self.card.is_none() && let Some(mapped) = &self.mapped_card {
            CARD_BYTES[0].fetch_sub(mapped.bytes, Ordering::Relaxed);
        }
    }
}

/// Whether a copy's snapshot is kept from one submission to the next and
/// only the pieces that changed in between are taken again
/// (`VICTORY_KEEP_SNAPSHOTS=1`; off by default).
///
/// A snapshot is the copy's bytes before a submission, to find what its
/// shaders wrote. Taken anew for every submission it is 1,050 MB of copying
/// a frame (72-86 ms in gameplay, runs 61 and 62) for buffers of which
/// 100 MB changed. Kept, a piece of it is taken again only after something
/// changed the copy there: a refresh from title memory ([`Shadow::copy`]),
/// shader writes found after a submission, or the bytes put back then
/// ([`Shadow::copy_back`]).
///
/// What it assumes, and why it is not on by default: that nothing else
/// writes a copy. A shader that writes a buffer through a view we did not
/// declare as written (we declare the unordered-access views of shaders
/// that can store) changes the copy unseen; with a fresh snapshot that
/// write is simply never put back, with a kept one it would be taken for a
/// write of a later submission and put back then, over whatever the title
/// wrote there since.
fn keeps() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_KEEP_SNAPSHOTS").is_some_and(|v| v == "1"))
}

/// Bytes of the snapshots kept, and the most that may be.
static KEPT_BYTES: AtomicU64 = AtomicU64::new(0);
/// `VICTORY_KEEP_SNAPSHOTS_MB`, 256 unless set (it was 768: run 80, with
/// kept snapshots beside copies in the card's memory, ran the PC out of
/// memory in 27 s; kept snapshots are the PC's memory, all of it resident).
fn kept_most() -> u64 {
    static MOST: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MOST.get_or_init(|| {
        std::env::var("VICTORY_KEEP_SNAPSHOTS_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(256) << 20
    })
}

/// The 64 KiB pieces, cut at multiples of 64 KiB of title memory, that
/// hold offsets `[from, to)` of a copy of memory from `start` on
/// (`from < to`); piece 0 holds offset 0.
fn pieces_of(start: usize, from: usize, to: usize) -> std::ops::Range<usize> {
    let first = start / PIECE;
    (start + from) / PIECE - first..(start + to - 1) / PIECE - first + 1
}

/// The offsets that piece `piece` holds of a copy of `len` bytes of memory
/// from `start` on.
fn piece_at(start: usize, len: usize, piece: usize) -> (usize, usize) {
    let first = start / PIECE;
    let lo = ((first + piece) * PIECE).saturating_sub(start);
    let hi = ((first + piece + 1) * PIECE - start).min(len);
    (lo, hi)
}

#[cfg(test)]
mod piece_tests {
    use super::{PIECE, piece_at, pieces_of};

    /// The pieces cover a copy without gaps, each cut where the compare
    /// cuts (at multiples of 64 KiB of title memory).
    #[test]
    fn pieces_cover_the_copy_as_the_compare_cuts_it() {
        for start in [0usize, 1, 4096, PIECE - 1, PIECE, PIECE + 77, 5 * PIECE + 12345] {
            for len in [1usize, 100, PIECE - 1, PIECE, PIECE + 1, 3 * PIECE + 500] {
                let count = pieces_of(start, 0, len).end;
                let mut at = 0;
                for piece in 0..count {
                    let (lo, hi) = piece_at(start, len, piece);
                    assert_eq!(lo, at, "{start} {len} {piece}");
                    // As `Shadow::differing` cuts: to the next multiple.
                    let n = (PIECE - (start + at) % PIECE).min(len - at);
                    assert_eq!(hi, at + n, "{start} {len} {piece}");
                    assert_eq!(pieces_of(start, lo, hi), piece..piece + 1);
                    assert_eq!(pieces_of(start, hi - 1, hi), piece..piece + 1);
                    at = hi;
                }
                assert_eq!(at, len, "{start} {len}");
                assert_eq!(pieces_of(start, 0, len), 0..count);
            }
        }
    }
}

/// The under-write merges of the stage-2/3 path (`Shadow::merge_under_writes`): pages merged, the
/// bytes they carried, and the pages left unread because their pre-state had no piece there (a
/// shader write no declaration covered) - design section 133.
static UNDER_PAGES: AtomicU64 = AtomicU64::new(0);
static UNDER_UNREAD: AtomicU64 = AtomicU64::new(0);
static UNDER_BYTES: AtomicU64 = AtomicU64::new(0);

/// The under-write merges' line, when any happened: what the stage-2/3-only path did with the
/// title's writes under flights, and how often it had no pre-state to compare a page against.
pub(crate) fn under_writes_line() -> Option<String> {
    let pages = UNDER_PAGES.load(Ordering::Relaxed);
    let unread = UNDER_UNREAD.load(Ordering::Relaxed);
    if pages == 0 && unread == 0 {
        return None;
    }
    Some(format!(
        "under-write merges: {pages} pages, {} MB merged; {unread} pages left unread (their pre-state had no piece)",
        UNDER_BYTES.load(Ordering::Relaxed) >> 20
    ))
}

/// The pages of `[a, e)` (title addresses, `a < e`) that a copy whose
/// first page is `base` must take from title memory before it holds the
/// title's bytes: those it never took (`copied` 0), whether or not the
/// title wrote them since tracking began, and those `written` (as
/// `crate::watch::writes` gives it, by page in order) shows written after
/// the copy took them. As [`Shadow::copy_stale`] decides it.
///
/// [`Shadow::stale_under_writes`] and [`Shadow::merge_under_writes`] looked
/// at `written` alone, so a page of a range shaders may be writing that the
/// copy never took, and the title had not written lately, was neither
/// merged nor a reason to settle; the refresh leaves such ranges alone, and
/// shaders read zeros there (fxceless/victory-fork#206: missing geometry
/// with `VICTORY_LATE_WAIT`/`VICTORY_RELAY`).
#[cfg(test)]
fn stale_pages_in(base: usize, copied: &[u64], a: usize, e: usize, written: &[(usize, u64)]) -> Vec<usize> {
    let lo = (a / PAGE).max(base);
    let hi = e.div_ceil(PAGE).min(base + copied.len());
    if lo >= hi {
        return Vec::new();
    }
    // `written`: by page, each once.
    let mut wi = written.partition_point(|&(p, _)| p < lo);
    let mut out = Vec::new();
    for page in lo..hi {
        let at = copied[page - base];
        if at == 0 {
            out.push(page);
            continue;
        }
        while wi < written.len() && written[wi].0 < page {
            wi += 1;
        }
        if wi < written.len() && written[wi].0 == page && written[wi].1 > at {
            out.push(page);
        }
    }
    out
}

fn stale_pages_in_atomic(base: usize, copied: &[AtomicU64], a: usize, e: usize, written: &[(usize, u64)]) -> Vec<usize> {
    (a / PAGE..e.div_ceil(PAGE))
        .filter(|&page| page >= base)
        .filter(|&page| match copied.get(page - base).map(|a| a.load(Ordering::Acquire)) {
            None => false,
            Some(0) => true,
            Some(at) => written
                .binary_search_by_key(&page, |&(p, _)| p)
                .is_ok_and(|i| written[i].1 > at),
        })
        .collect()
}

/// `runs` (from, to, whether the copy held it before), cut in those of pages
/// held before (`pages`: page number and asking, in order) to the parts of
/// each page that were written since (`parts`: a bit for each 4 KiB).
fn by_parts(runs: Vec<(usize, usize, bool)>, pages: &[(usize, u64)], parts: &[u16]) -> Vec<(usize, usize, bool)> {
    const PART: usize = PAGE / 16;
    if parts.iter().all(|&p| p == u16::MAX) {
        return runs;
    }
    let mut out: Vec<(usize, usize, bool)> = Vec::with_capacity(runs.len() + pages.len());
    let mut pages = pages.iter().zip(parts).peekable();
    for (from, to, known) in runs {
        if !known {
            out.push((from, to, known));
            continue;
        }
        while let Some((&(page, _), &parts)) = pages.next_if(|((page, _), _)| page * PAGE < to) {
            for k in (0..16).filter(|k| parts >> k & 1 != 0) {
                let (a, b) = ((page * PAGE + k * PART).max(from), (page * PAGE + (k + 1) * PART).min(to));
                if a >= b {
                    continue;
                }
                match out.last_mut() {
                    Some((_, end, true)) if *end == a => *end = b,
                    _ => out.push((a, b, true)),
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod parts_tests {
    use super::{PAGE, by_parts};

    #[test]
    fn runs_are_cut_to_the_parts_written() {
        const P: usize = PAGE / 16;
        let at = |page: usize, part: usize| page * PAGE + part * P;
        // Pages 10 and 11 again (from the middle of 10's part 1 on), 12
        // never taken, 14 again.
        let runs = vec![
            (at(10, 1) + 100, at(12, 0), true),
            (at(12, 0), at(13, 0), false),
            (at(14, 0), at(14, 9) + 7, true),
        ];
        let pages = [(10, 5), (11, 5), (14, 6)];
        assert_eq!(by_parts(runs.clone(), &pages, &[u16::MAX; 3]), runs);
        assert_eq!(
            by_parts(runs, &pages, &[0b1000_0000_0000_0011, 0b11, 0b10_0000_0000]),
            [
                (at(10, 1) + 100, at(10, 2), true),
                (at(10, 15), at(11, 2), true),
                (at(12, 0), at(13, 0), false),
                (at(14, 9), at(14, 9) + 7, true),
            ]
        );
    }
}

#[cfg(test)]
mod stale_tests {
    use super::*;

    #[test]
    fn pages_never_taken_are_stale_written_or_not() {
        let base = 0x100;
        let copied = [5, 0, 5, 5];
        let at = |page: usize| page * PAGE;
        // Page 0x101 was never taken; page 0x102 was written after it was
        // taken, page 0x103 before.
        let written = [(0x102, 6), (0x103, 4)];
        assert_eq!(stale_pages_in(base, &copied, at(0x100), at(0x104), &written), [0x101, 0x102]);
        // Part of a page counts as the page; pages outside the copy do not.
        assert_eq!(stale_pages_in(base, &copied, at(0x101) + 8, at(0x101) + 16, &[]), [0x101]);
        assert!(stale_pages_in(base, &copied, at(0x104), at(0x106), &[(0x104, 9)]).is_empty());
        // Cursor skips entries below `lo`, gaps between written pages, and entries past `hi`.
        let copied6 = [5, 5, 0, 5, 5, 5];
        let sparse = [(0x0f0, 9), (0x0ff, 9), (0x100, 4), (0x103, 9), (0x105, 7), (0x110, 9)];
        assert_eq!(stale_pages_in(base, &copied6, at(0x100), at(0x106), &sparse), [0x102, 0x103, 0x105]);
    }
}

/// Copies of windows outside buffers let go since the start, and their
/// bytes.
static LET_GO: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Asks of draws on the 4 MiB grid that took a longer window of their cell
/// there was already instead of making the cell's own, since the start, and
/// the bytes of the windows not made ([`find_any`]). Each would have been
/// more of the PC's memory shared with the card while both lived, and the
/// same memory copied twice.
static TAKEN: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// For the memory line: [`TAKEN`], then what windows cut nearer to what is
/// asked for would not hold of the windows alive ([`trim`]).
#[cfg(feature = "diagnostics")]
pub(crate) fn window_trim() -> [u64; 5] {
    let cut = {
        let loose = LOOSE.write().unwrap_or_else(|e| e.into_inner());
        trim(loose.iter().map(|(&(start, bytes), s)| {
            let asked = [s.asked[0].load(Ordering::Relaxed), s.asked[1].load(Ordering::Relaxed)];
            (start, bytes, asked, s.unsized_asks.load(Ordering::Relaxed) > 0)
        }))
    };
    [TAKEN[0].load(Ordering::Relaxed), TAKEN[1].load(Ordering::Relaxed), cut[0], cut[1], cut[2]]
}

/// Of `windows` (start, bytes, the lowest and highest address asked for,
/// whether an ask gave no length): the bytes below the tail step of the
/// lowest ask ([`TAIL_STEP`]), memory nothing ever asked for; of them, those
/// in windows asked for without a length, which `VICTORY_WINDOW_TAILS=1`
/// would not make; and the bytes past the 1 MiB line above the highest ask
/// in windows only asked for with a length, which `VICTORY_WINDOW_KB=1024`
/// would not make. Root views read to their cell's end, so nothing is cut
/// above theirs.
#[cfg_attr(not(any(test, feature = "diagnostics")), allow(dead_code))]
fn trim(windows: impl Iterator<Item = (u64, u64, [u64; 2], bool)>) -> [u64; 3] {
    let mut out = [0u64; 3];
    for (start, bytes, [low, high], unsized_ask) in windows {
        if low >= high {
            continue;
        }
        let below = (low & !(TAIL_STEP - 1)).saturating_sub(start).min(bytes);
        out[0] += below;
        if unsized_ask {
            out[1] += below;
        } else {
            out[2] += (start + bytes).saturating_sub(high.next_multiple_of(1 << 20).max(start + below));
        }
    }
    out
}

/// For the memory line: the windows let go since the start and their
/// bytes, and of the bytes of the windows alive, how many lie between the
/// lowest and the highest address ever asked for in each.
#[cfg(feature = "diagnostics")]
pub(crate) fn windows() -> [u64; 3] {
    let asked: u64 = {
        let loose = LOOSE.write().unwrap_or_else(|e| e.into_inner());
        loose
            .values()
            .map(|s| {
                let low = s.asked[0].load(Ordering::Relaxed);
                let high = s.asked[1].load(Ordering::Relaxed);
                high.saturating_sub(low)
            })
            .sum()
    };
    [LET_GO[0].load(Ordering::Relaxed), LET_GO[1].load(Ordering::Relaxed), asked]
}

/// For the memory line, of the windows alive: the bytes of their pages
/// ever copied from title memory (the rest of each window is memory the
/// host zeroed and nothing read: what a window made no bigger than what is
/// read would not hold); the windows a descriptor slot shows and their
/// bytes (they stay until the title writes the slot again); the windows a
/// list or a pass over the heap holds and their bytes; the windows asked
/// for without a length (root views, which keep the 4 MiB grid) and their
/// bytes; and the window grid in bytes ([`window`]).
#[cfg(feature = "diagnostics")]
pub(crate) fn window_use() -> [u64; 8] {
    let mut out = [0u64; 8];
    let loose = LOOSE.write().unwrap_or_else(|e| e.into_inner());
    for s in loose.values() {
        let pages = s.copied.iter().filter(|at| at.load(Ordering::Relaxed) != 0).count() as u64;
        out[0] += (pages * PAGE as u64).min(s.len);
        if crate::host::references(&s.buffer) > 1 {
            out[1] += 1;
            out[2] += s.len;
        }
        if Arc::strong_count(s) > 1 {
            out[3] += 1;
            out[4] += s.len;
        }
        if s.unsized_asks.load(Ordering::Relaxed) > 0 {
            out[5] += 1;
            out[6] += s.len;
        }
    }
    out[7] = window();
    out
}

/// Lets go of the copies of windows outside buffers that nothing names any
/// more. They were never freed, and the world's streaming keeps asking for
/// new ones: 648 windows (2.8 GB) when the cutscene began, 974 (4.3 GB)
/// eight minutes later (run 24). A window goes when
/// - only the table of windows holds its copy: no list not yet reset reads
///   or writes it, no pass over the heap keeps its range, no submission is
///   comparing it;
/// - only the copy holds its host buffer: no descriptor slot views it (a
///   slot keeps the buffer it views, `HostHeap::kept`), so no draw can read
///   it through a slot made earlier;
/// - nothing asked for it for `IDLE_MS` and `IDLE_FRAMES` frames.
///
/// The next read of that memory makes a new copy and copies the window
/// again. Called before a submission starts, by the thread that submits.
pub(crate) fn let_go_idle() {
    const IDLE_FRAMES: u64 = 4;
    trim_exact_pool(crate::residency::pressured());
    let_go_taken_over();
    let gone: Vec<Arc<Shadow>> = {
        // Held from the look to the removal: `loose` hands a copy out
        // under the same lock, so none is handed out in between.
        let mut map = LOOSE.write().unwrap_or_else(|e| e.into_inner());
        if map.is_empty() {
            return;
        }
        let idle_ms = crate::host::ram_idle_ms(crate::host::available_physical_ram());
        let idle: Vec<(u64, u64)> = map
            .iter()
            .filter(|(_, s)| {
                Arc::strong_count(s) == 1
                    && crate::host::long_ago(s.used.load(Ordering::Relaxed), idle_ms, IDLE_FRAMES)
                    && crate::host::references(&s.buffer) == 1
            })
            .map(|(key, _)| *key)
            .collect();
        idle.into_iter().filter_map(|key| map.remove(&key)).collect()
    };
    if !gone.is_empty() {
        let (went, bytes) = (gone.len(), gone.iter().map(|s| s.len).sum::<u64>());
        crate::host::trail(|| {
            format!("sweep: {went} host copies of windows of title memory let go ({} KiB), held by no list and no slot", bytes >> 10)
        });
    }
    for shadow in gone {
        LET_GO[0].fetch_add(1, Ordering::Relaxed);
        LET_GO[1].fetch_add(shadow.len, Ordering::Relaxed);
        // Nothing runs now and nothing names it: freed at once unless a
        // submission is running after all.
        crate::host::retire(shadow);
    }
}

/// Host copies alive and the bytes of title memory they copy (counters only:
/// the always-on process memory: line, crate::procmem).
pub(crate) fn live_copies() -> [u64; 2] {
    [LIVE[0].load(Ordering::Relaxed), LIVE[1].load(Ordering::Relaxed)]
}

/// For the memory line: host copies alive and their bytes, of them the
/// windows of memory outside buffers and their bytes, and the snapshot
/// buffers kept for reuse and the bytes they reserve.
#[cfg(feature = "diagnostics")]
pub(crate) fn memory() -> [u64; 6] {
    #[cfg(feature = "diagnostics")]
    if census_due() {
        same_bytes();
    }
    let (windows, window_bytes) = {
        let loose = LOOSE.write().unwrap_or_else(|e| e.into_inner());
        // Each copy once: a window may stand under several keys.
        let mut seen = std::collections::HashSet::new();
        let bytes: u64 = loose
            .values()
            .filter(|s| seen.insert(Arc::as_ptr(s) as usize))
            .map(|s| s.len)
            .sum();
        (seen.len() as u64, bytes)
    };
    let (kept, kept_bytes) = {
        let pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        (pool.len() as u64, pool.iter().map(|v| v.capacity() as u64).sum::<u64>())
    };
    [
        LIVE[0].load(Ordering::Relaxed),
        LIVE[1].load(Ordering::Relaxed),
        windows,
        window_bytes,
        kept,
        kept_bytes,
    ]
}

/// Whether [`same_bytes`] is to run now: once, at the first memory line
/// `VICTORY_DUP_CENSUS` seconds or more after the first (off without it).
#[cfg(feature = "diagnostics")]
fn census_due() -> bool {
    static AFTER: std::sync::OnceLock<Option<(std::time::Instant, u64)>> = std::sync::OnceLock::new();
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let Some((first, after)) = *AFTER.get_or_init(|| {
        let after = std::env::var("VICTORY_DUP_CENSUS").ok()?.parse().ok()?;
        Some((std::time::Instant::now(), after))
    }) else {
        return false;
    };
    first.elapsed().as_secs() >= after && !DONE.swap(true, Ordering::Relaxed)
}

/// Logs how much of the host copies of title memory holds the same bytes
/// as another copy: whole copies, and 64 KiB pieces (from each copy's
/// first byte) the same as a piece seen before or all zeros; the title
/// memory under more than one copy; and the bytes the host buffers take
/// beyond the title's (each is its own committed resource: 64 KiB lines,
/// and no buffer goes on the 4 KiB line, on any card). Windows in card
/// memory the CPU maps are not read (reads there are slow), copies placed
/// on title memory are no copies. A one-off: it reads every copy, about
/// 4 GB, on the thread of the memory line, and bytes changing meanwhile
/// only blur it.
#[cfg(feature = "diagnostics")]
fn same_bytes() {
    let started = std::time::Instant::now();
    let mut copies: Vec<Arc<Shadow>> = Vec::new();
    {
        let mut seen = std::collections::HashSet::new();
        let mut take = |s: &Arc<Shadow>| {
            if seen.insert(Arc::as_ptr(s) as usize) {
                copies.push(s.clone());
            }
        };
        BUFFERS.read().unwrap_or_else(|e| e.into_inner()).values().filter_map(|e| e.shadow.as_ref()).for_each(&mut take);
        LOOSE.read().unwrap_or_else(|e| e.into_inner()).values().for_each(&mut take);
        EXACT.map.read().unwrap_or_else(|e| e.into_inner()).values().for_each(|(s, _)| take(s));
    }
    copies.retain(|s| s.place.is_none());
    let mapped = copies.iter().filter(|s| s.mapped).count();
    // Stage S4.2: a carded copy has no CPU side to read; the reference is the pre-state. Report
    // them skipped, with their pieces' bytes, instead of implying they are alike.
    let mut carded_skipped = 0u64;
    let mut carded_pieces = 0u64;
    for s in &copies {
        if s.card.is_some() {
            carded_skipped += 1;
            if let Some(pieces) = s.sparse_pieces() {
                carded_pieces += pieces.iter().map(|&(lo, hi)| (hi - lo) as u64).sum::<u64>();
            }
        }
    }
    copies.retain(|s| !s.mapped && s.card.is_none() && !s.data().is_null());

    // Bytes: looked at, whole copies alike, pieces alike (windows,
    // buffers, card copies), pieces of zeros; then the host buffers'
    // width, of copies under 64 KiB their bytes, width and 4 KiB lines.
    let mut b = [0u64; 10];
    // Of the zeros and of the copies alike whole: bytes in windows, buffers
    // and card copies.
    let (mut zero_in, mut alike_in) = ([0u64; 3], [0u64; 3]);
    let mut alike_copies = 0u64;
    let mut small = 0u64;
    let mut wholes = std::collections::HashSet::new();
    let mut pieces = std::collections::HashSet::new();
    let mut zeros: std::collections::HashMap<usize, blake3::Hash> = std::collections::HashMap::new();
    let mut spans = Vec::with_capacity(copies.len());
    for s in &copies {
        let len = s.len as usize;
        let kind = if s.card.is_some() { 2 } else if s.window { 0 } else { 1 };
        // SAFETY: the copy is alive (held here) and its mapping `len` bytes.
        let bytes = unsafe { std::slice::from_raw_parts(s.data().cast_const(), len) };
        let mut whole = blake3::Hasher::new();
        for piece in bytes.chunks(PIECE) {
            let hash = blake3::hash(piece);
            whole.update(hash.as_bytes());
            let zero = *zeros.entry(piece.len()).or_insert_with(|| blake3::hash(&vec![0u8; piece.len()]));
            let n = piece.len() as u64;
            if hash == zero {
                b[4] += n;
                zero_in[kind] += n;
            } else if !pieces.insert((piece.len(), hash)) {
                b[1 + kind] += n;
            }
        }
        if !wholes.insert((len, whole.finalize())) {
            alike_copies += 1;
            b[5] += s.len;
            alike_in[kind] += s.len;
        }
        b[0] += s.len;
        b[6] += s.width();
        if s.len < PIECE as u64 {
            small += 1;
            b[7] += s.len;
            b[8] += s.width();
            b[9] += s.len.next_multiple_of(KERNEL_PAGE as u64);
        }
        spans.push((s.start, s.start + s.len));
    }
    spans.sort_unstable();
    let mut under = 0u64;
    let mut reach = 0u64;
    for (start, end) in spans {
        under += end.saturating_sub(start.max(reach));
        reach = reach.max(end);
    }
    let mb = |v: u64| v >> 20;
    tracing::info!(
        "memory, the same bytes in host copies of title memory (VICTORY_DUP_CENSUS, once, {} ms): {} copies {} MB read, \
         {carded_skipped} copies in the card's memory not read (their reference is the pre-state: {} MB of declared pieces), \
         {mapped} windows in card memory the CPU maps not read; {alike_copies} copies the same as another whole, {} MB \
         ({} MB windows, {} MB buffers, {} MB card copies); of 64 KiB pieces, the same as another: {} MB in windows, \
         {} MB in buffers, {} MB in copies in the card's memory, and {} MB all zeros ({} MB windows, {} MB buffers, \
         {} MB card copies); title memory under more than one copy: {} MB; host buffers {} MB for {} MB of title memory, \
         of them {small} under 64 KiB {} MB for {} KB (on 4 KiB lines {} KB)",
        started.elapsed().as_millis(),
        copies.len(),
        mb(b[0]),
        mb(carded_pieces),
        mb(b[5]),
        mb(alike_in[0]),
        mb(alike_in[1]),
        mb(alike_in[2]),
        mb(b[1]),
        mb(b[2]),
        mb(b[3]),
        mb(b[4]),
        mb(zero_in[0]),
        mb(zero_in[1]),
        mb(zero_in[2]),
        mb(b[0] - under),
        mb(b[6]),
        mb(b[0]),
        mb(b[8]),
        b[7] >> 10,
        b[9] >> 10,
    );
}

// SAFETY: D3D12 resources are free-threaded; `data` is a persistent mapping
// written only on the submitting thread.
unsafe impl Send for Shadow {}
// SAFETY: as above.
unsafe impl Sync for Shadow {}

impl Shadow {
    /// The host GPU address of a title address inside the buffer.
    pub(crate) fn gpu(&self, address: u64) -> u64 {
        self.gpu + (address - self.start)
    }

    /// Cached GPU virtual address shaders bind for host and card copies
    /// (`self.buffer`'s own VA; in-place copies include their window offset).
    #[inline]
    pub(crate) fn buffer_gpu(&self) -> u64 {
        debug_assert!(self.place.is_none(), "buffer_gpu on an in-place copy");
        self.gpu
    }

    /// The title memory the copy is of: its start and length.
    pub(crate) fn span(&self) -> (u64, u64) {
        (self.start, self.len)
    }

    /// The offset of a title address in the copy, if it lies in it.
    pub(crate) fn offset_in(&self, address: u64) -> Option<u64> {
        address.checked_sub(self.start).filter(|&at| at < self.len)
    }

    /// Bytes from a title address to the buffer's end.
    pub(crate) fn left(&self, address: u64) -> u64 {
        (self.start + self.len).saturating_sub(address)
    }

    /// Whether the memory behind the copy turned out not to be write-watched:
    /// every refresh then copies its whole range.
    pub(crate) fn unwatched(&self) -> bool {
        self.watched.load(Ordering::Relaxed) == NOT_WATCHED
    }

    /// Whether a submission asks the kernel about the copy's ranges ahead:
    /// not of memory that is not watched, nor of view memory, which the
    /// kernel would refuse (and with it the ranges asked about together).
    pub(crate) fn asked_ahead(&self) -> bool {
        let watched = self.watched.load(Ordering::Relaxed);
        watched != NOT_WATCHED && (watched != GUARDED || !crate::watch::light())
    }

    /// The copy's own number (see the field).
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// Whether it is no copy but title memory in place (`crate::inplace`).
    pub(crate) fn in_place(&self) -> bool {
        self.place.is_some()
    }

    /// Offset of a title address from the buffer's start.
    pub(crate) fn offset(&self, address: u64) -> u64 {
        address - self.start + self.place.as_ref().map_or(0, |place| place.1)
    }

    /// Title memory `[start, start + len)` in place: `placed` is a buffer
    /// over it in a heap opened on it. Shaped as a copy so that everything
    /// that binds, views or keeps a copy works on it unchanged; what
    /// copies does nothing ([`Shadow::update`], [`Shadow::gpu_writes`]).
    fn placed(placed: crate::inplace::Placed, start: u64, len: u64, window: bool) -> Shadow {
        crate::host::name(&placed.buffer, || format!("title memory {start:#x}+{len:#x} in place"));
        let mut shadow = Shadow::new(placed.buffer, start as *mut u8, placed.gpu, start, len);
        // Not a copy: not counted with them, and nothing asks what the
        // title wrote there.
        LIVE[0].fetch_sub(1, Ordering::Relaxed);
        LIVE[1].fetch_sub(len, Ordering::Relaxed);
        *shadow.watched.get_mut() = NOT_WATCHED;
        shadow.window = window;
        shadow.place = Some((placed.heap, placed.bias));
        shadow.place_keep = placed.keep;
        shadow.place_charge = placed.charge;
        crate::residency::direct_add(window, len);
        shadow
    }

    /// Brings `len` bytes at `address` up to date when `list` is submitted,
    /// and keeps the copy alive until the list is reset.
    pub(crate) fn refresh(self: &Arc<Self>, list: &HostList, address: u64, len: u64) {
        crate::host::upcheck::note_writer_shadow("refresh", self, format!("{address:#x}+{len:#x}"));
        // A caller keying a title address against a copy whose span is not that memory (the one-buffer
        // arena's GPU-VA span, round-152 F1 of `docs/research/s4-residual-audit.md`) used to underflow
        // here; the window branch that did it now asks for `window_page` instead. Fail loudly if a
        // future caller mixes them again.
        debug_assert!(address < self.start + self.len, "refresh at {:#x}+{:#x} past a copy spanning {:#x}+{:#x}", address, len, self.start, self.len);
        let len = len.min(self.start + self.len - address);
        #[cfg(feature = "diagnostics")]
        crate::facewatch::asked(self.face_side(), address, len);
        list.defer_refresh(self, address as usize, len as usize);
        self.forward(address, len, |before, address, len| before.refresh(list, address, len));
    }

    /// With [`grow`]: `f` for each window this one took the place of that a
    /// descriptor slot still shows, with the part of `[address, address +
    /// len)` it holds. Only those: [`TAKEN_OVER`] holds each until it is let
    /// go, and forwarding to one no slot shows would put it in this list
    /// too, so that one in use every frame would keep it for good.
    fn forward(&self, address: u64, len: u64, f: impl Fn(&Arc<Shadow>, u64, u64)) {
        if !long_windows() {
            return;
        }
        let before: Vec<Arc<Shadow>> = {
            let mut before = self.before_me.lock().unwrap_or_else(|e| e.into_inner());
            if before.is_empty() {
                return;
            }
            before.retain(|w| w.strong_count() > 0);
            before
                .iter()
                .filter_map(std::sync::Weak::upgrade)
                .filter(|s| crate::host::references(&s.buffer) > 1)
                .collect()
        };
        for shadow in before {
            if let Some((from, bytes)) = overlap(address, len, shadow.start, shadow.len) {
                f(&shadow, from, bytes);
            }
        }
    }

    /// With [`grow`]: whether a longer window took this one's place.
    pub(crate) fn is_taken_over(&self) -> bool {
        self.taken_over.load(Ordering::Relaxed)
    }

    #[cfg(feature = "diagnostics")]
    fn face_side(&self) -> crate::facewatch::Side {
        crate::facewatch::Side {
            id: self.id,
            in_place: self.place.is_some(),
            window: self.window,
            card: self.card.is_some(),
            start: self.start,
            len: self.len,
        }
    }

    /// The bytes of the host buffer.
    pub(crate) fn width(&self) -> u64 {
        // SAFETY: a live buffer.
        *self.width.get_or_init(|| unsafe { self.buffer.GetDesc() }.Width)
    }

    fn new(buffer: ID3D12Resource, data: *mut u8, gpu: u64, start: u64, len: u64) -> Shadow {
        let pages = (start + len).div_ceil(PAGE as u64) - start / PAGE as u64;
        LIVE[0].fetch_add(1, Ordering::Relaxed);
        LIVE[1].fetch_add(len, Ordering::Relaxed);
        Shadow {
            width: Default::default(),
            buffer,
            pre_state: PreState::dense(data, len),
            gpu,
            start,
            len,
            copy_lock: Mutex::new(()),
            copied: (0..pages as usize).map(|_| AtomicU64::new(0)).collect(),
            ranged_seq: AtomicU64::new(0),
            ranged: [const { (AtomicUsize::new(0), AtomicUsize::new(0), AtomicU64::new(0)) }; 2],
            watched: AtomicU8::new(0),
            pending: Mutex::default(),
            has_pending: std::sync::atomic::AtomicBool::new(false),
            ref_writing: AtomicU32::new(0),
            flights: Mutex::default(),
            before: Mutex::default(),
            merging: RwLock::default(),
            kept: Mutex::default(),
            used: AtomicU64::new(crate::host::moment()),
            asked: [AtomicU64::new(u64::MAX), AtomicU64::new(0)],
            unsized_asks: AtomicU64::new(0),
            written: Default::default(),
            sent_once: Default::default(),
            undefined: Default::default(),
            id: {
                static NEXT: AtomicU64 = AtomicU64::new(1);
                NEXT.fetch_add(1, Ordering::Relaxed)
            },
            card: None,
            arena_one: Arena::No,
            window: false,
            changes_only: Default::default(),
            wc: AtomicU8::new(0),
            mapped: false,
            mapped_own: 0,
            mapped_card: None,
            send_source: Mutex::new(None),
            place: None,
            place_keep: None,
            place_charge: None,
            fallback: (0, crate::residency::Fallback::ViewCopy),
            before_me: Mutex::default(),
            taken_over: Default::default(),
        }
    }

    /// `[address, address + len)` cut to the buffer, as offsets in the copy.
    fn inside(&self, address: usize, len: usize) -> (usize, usize) {
        let (start, end) = (self.start as usize, (self.start + self.len) as usize);
        let from = address.clamp(start, end);
        (from - start, (address + len).clamp(from, end) - start)
    }

    /// Shaders of `list` may write `[address, address + len)` of the copy
    /// (unordered access): after the list's submission has run, the range
    /// is copied back into title memory, where the title reads it; until
    /// then no refresh copies title memory over it. Call after the
    /// [`Shadow::refresh`] that gives the shaders the title's data.
    ///
    /// shortcut: what shaders wrote is found by keeping the range's bytes
    /// before the submission (a copy per declared range and submission);
    /// a GPU-side dirty mask would save that if big ranges make it slow.
    pub(crate) fn gpu_writes(self: &Arc<Self>, list: &HostList, address: u64, len: u64) {
        crate::host::upcheck::note_writer_shadow("gpu_writes", self, format!("{address:#x}+{len:#x}"));
        // A slot made before a longer window took the place of this one's
        // window may be what the shaders write through.
        self.forward(address, len, |before, address, len| before.gpu_writes(list, address, len));
        #[cfg(feature = "diagnostics")]
        crate::facewatch::wrote(self.face_side(), address, len);
        // In place the shaders write title memory itself: no snapshot, no
        // compare, nothing to copy back, and no wait on its account.
        // shortcut: another host copy of the same bytes (a title buffer
        // inside this one with a copy of its own, a texture in it) is not
        // told: the card's writes are not seen by write watching.
        if self.place.is_some() {
            list.note_batch_write(address, len);
            // In place the shaders write title memory itself: no snapshot, no compare and nothing
            // to copy back. The range is still declared, so the copy machinery and the late waits
            // know a flight may write these title bytes: a CPU step that reads them (a refresh of
            // an overlapping copy, a fill of upload memory, a buffer copy) then waits for the
            // flight instead of reading ahead of the GPU's writes.
            // shortcut (pre-existing, not placement's): a host copy of the same bytes that a
            // shader writes through a *different* copy is not told: the card's writes are not
            // seen by write watching.
            self.written.store(true, Ordering::Relaxed);
            let len = len.min(self.left(address));
            list.defer_gpu_write(self, address as usize, len as usize);
            return;
        }
        // Write-combined title memory, which the title's CPU does not read
        // (`VICTORY_WC_NO_BACK`, and always for `VICTORY_WC_BAR`'s copies,
        // which the CPU would read through the bus): what shaders write stays
        // on the card.
        if (self.card.is_some() && wc_no_back_cutoff().is_some_and(|min| self.len >= min)
            || self.mapped && self.mapped_card.is_none() && !self.window)
            && self.write_combined()
        {
            self.written.store(true, Ordering::Relaxed);
            WC_LEFT.fetch_add(len.min(self.left(address)), Ordering::Relaxed);
            return;
        }
        self.written.store(true, Ordering::Relaxed);
        let len = len.min(self.left(address));
        // A read-only buffer the layer itself writes (a copy into it): D3D12 keeps shaders from
        // writing it, so the class has no GPU-side copy-back; the stock snapshot path still keeps
        // the title's bytes right, at what it costs, and the ledger counts what went through it.
        if self.mapped && self.card.is_none() && !self.window {
            MAPPED_READONLY_WRITTEN.fetch_add(len as u64, Ordering::Relaxed);
        }
        list.defer_gpu_write(self, address as usize, len as usize);
    }

    /// Shaders of `list` may write `[address, address + len)` through an
    /// unordered-access view. Unlike [`Shadow::gpu_writes`] (which also serves
    /// explicit host-recorded `CopyBufferRegion` destinations), this subtracts
    /// sub-ranges whose title page protection forbids GPU writes
    /// ([`title_memory_gpu_readonly`]) when `VICTORY_GPU_RO_SKIP` is enabled.
    pub(crate) fn shader_writes(self: &Arc<Self>, list: &HostList, address: u64, len: u64, pipeline: usize) {
        crate::host::upcheck::note_writer_shadow("shader_writes", self, format!("{address:#x}+{len:#x}"));
        let _ = pipeline;
        if self.place.is_some() {
            return;
        }
        if (self.card.is_some() && wc_no_back() && self.len >= wc_no_back_min()
            || self.mapped && self.mapped_card.is_none() && !self.window)
            && self.write_combined()
        {
            self.written.store(true, Ordering::Relaxed);
            WC_LEFT.fetch_add(len.min(self.left(address)), Ordering::Relaxed);
            return;
        }
        let len = len.min(self.left(address));
        if len == 0 {
            return;
        }
        if gpu_ro_skip()
            && let Some(ranges) = writable_subranges(address, len)
        {
            let kept: u64 = ranges.iter().map(|&(a, b)| b - a).sum();
            let clipped = len - kept;
            GPU_RO_LEFT.fetch_add(clipped, Ordering::Relaxed);
            {
                static LOGGED: Mutex<Option<std::collections::HashSet<(u64, u64)>>> = Mutex::new(None);
                let mut seen = LOGGED.lock().unwrap_or_else(|e| e.into_inner());
                let set = seen.get_or_insert_with(Default::default);
                if set.len() < 64 && set.insert((address, len)) {
                    let kept_desc: Vec<String> = ranges.iter().map(|&(a, b)| format!("{a:#x}..{b:#x}")).collect();
                    tracing::info!(
                        declared = format_args!("{address:#x}..{:#x}", address + len),
                        clipped_mb = format_args!("{:.1}", clipped as f64 / 1e6),
                        kept = kept_desc.join(", "),
                        "shader UAV write clipped GPU-read-only prefix/sub-range (VICTORY_GPU_RO_SKIP=0 disables)"
                    );
                }
            }
            if !ranges.is_empty() {
                self.written.store(true, Ordering::Relaxed);
                for (a, b) in ranges {
                    #[cfg(feature = "diagnostics")]
                    crate::host::wide_write(a, b - a, pipeline);
                    list.defer_gpu_write(self, a as usize, (b - a) as usize);
                }
            }
            return;
        }
        self.written.store(true, Ordering::Relaxed);
        #[cfg(feature = "diagnostics")]
        crate::host::wide_write(address, len, pipeline);
        list.defer_gpu_write(self, address as usize, len as usize);
    }

    /// Whether all of the copy's title memory was asked for write-combined
    /// ([`title_memory_write_combined`]); found once.
    fn write_combined(&self) -> bool {
        // 0 unknown, 1 no, 2 yes.
        match self.wc.load(Ordering::Relaxed) {
            1 => false,
            2 => true,
            _ => {
                let wc = is_write_combined(self.start, self.len);
                self.wc.store(if wc { 2 } else { 1 }, Ordering::Relaxed);
                if wc {
                    tracing::info!(
                        start = format_args!("{:#x}", self.start),
                        len = format_args!("{:#x}", self.len),
                        "write-combined title memory: what shaders write in its copy is not copied back (VICTORY_WC_NO_BACK)"
                    );
                }
                wc
            }
        }
    }

    /// At submission, after the range's refresh: a submitted list's shaders
    /// write this range. Its bytes are kept to tell later what the GPU wrote:
    /// one snapshot per copy and submission, each byte taken once, when the
    /// first range holding it is declared (the world declares overlapping
    /// views of its 174 MB heap dozens of times, from different offsets: a
    /// snapshot grown to cover each was copied whole every time), in reused
    /// memory (fresh snapshots cost ~2.3 million page faults per world
    /// frame).
    pub(crate) fn writing(&self, address: usize, len: usize) {
        if self.place.is_some() {
            return;
        }
        let range = (address, address + len);
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        // With the copy-back on its own thread: counted for this submission
        // (once), whether or not an earlier one still holds the range.
        if relay() {
            self.flights.lock().unwrap_or_else(|e| e.into_inner()).declare(range, PREPARED.load(Ordering::Relaxed));
        }
        // Dispatches declare the same ranges thousands of times.
        if pending.contains(&range) {
            return;
        }
        // In the card's memory: no snapshot. What shaders wrote is found on
        // the card (`Host::card_before` reads the declared ranges from the
        // lists).
        if self.card.is_some() {
            if pre_state_census::on() {
                note_declared_pieces(self, address, len);
            }
            pending.push(range);
            self.has_pending.store(true, Ordering::Release);
            return;
        }
        // The parts no declared range holds yet: their bytes are taken now,
        // just after the range's refresh (a part declared earlier has not
        // been refreshed since, and keeps the bytes taken then).
        let mut parts = vec![self.inside(address, len)];
        for &(a, e) in pending.iter() {
            let (a, e) = self.inside(a, e - a);
            let mut rest = Vec::with_capacity(parts.len() + 1);
            for (from, to) in parts {
                if e <= from || a >= to {
                    rest.push((from, to));
                    continue;
                }
                if from < a {
                    rest.push((from, a));
                }
                if e < to {
                    rest.push((e, to));
                }
            }
            parts = rest;
        }
        pending.push(range);
        self.has_pending.store(true, Ordering::Release);
        let taken: usize = parts.iter().map(|&(from, to)| to.saturating_sub(from)).sum();
        BACK_CLASS[usize::from(!self.window)].fetch_add(taken as u64, Ordering::Relaxed);
        let total = self.len as usize;
        let mut before = self.before.lock().unwrap_or_else(|e| e.into_inner());
        let snapshot = before.get_or_insert_with(|| pooled(total));
        if keeps() {
            // Piece by piece, and only the pieces not known current. A
            // piece the part holds whole is current from now on; of a
            // piece it holds partly only the part's bytes are taken, as
            // without the switch, and it is taken again next time (the
            // rest of it may belong to a range declared earlier, whose
            // bytes stay as they were taken).
            let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
            if kept.0.is_empty() {
                kept.0 = vec![false; self.pieces(0, total.max(1)).end];
            }
            for (from, to) in parts {
                if from >= to {
                    continue;
                }
                for piece in self.pieces(from, to) {
                    if kept.0[piece] {
                        continue;
                    }
                    let (lo, hi) = self.piece(piece);
                    let whole = from <= lo && hi <= to;
                    let (lo, hi) = (lo.max(from), hi.min(to));
                    // SAFETY: as below; `hi <= total`.
                    unsafe {
                        std::ptr::copy_nonoverlapping(self.data().add(lo), snapshot.as_mut_ptr().add(lo), hi - lo);
                    }
                    kept.0[piece] = whole;
                }
            }
            return;
        }
        if wide_back() {
            // Noted, and taken with the submission's other snapshots when
            // its refreshes are done (`take_snapshots`): the range is
            // declared from here on, so nothing changes its bytes before
            // then. The snapshot's memory stays where it is until the
            // range is done with (`copy_back_done`).
            let mut snaps = SNAPS.lock().unwrap_or_else(|e| e.into_inner());
            let (data, snapshot) = (self.data() as usize, snapshot.as_mut_ptr() as usize);
            snaps.extend(parts.into_iter().filter(|&(from, to)| from < to).map(|(from, to)| (data + from, snapshot + from, to - from)));
            return;
        }
        for (from, to) in parts {
            if from < to {
                // SAFETY: the copy's mapping and the snapshot's allocation
                // (`pooled`) both hold `total` bytes, and `to <= total`.
                unsafe {
                    copy_wide(self.data().add(from), snapshot.as_mut_ptr().add(from), to - from);
                }
            }
        }
    }

    /// After the submission ran: copies the bytes its shaders wrote back
    /// into title memory (unmapped pages left alone), and only those: the
    /// title's threads write the same buffers while the GPU runs (its
    /// command memory shares the big GPU heap with what shaders write), and
    /// putting back the copy's older bytes there broke the title's own
    /// records (a fence list read as -1, title+0x4e9b54a). Returns the bytes
    /// written. The range must lie in ranges declared with
    /// [`Shadow::writing`] and not yet done: `Host::execute` passes the
    /// union of a submission's ranges, each byte once, then calls
    /// [`Shadow::copy_back_done`].
    pub(crate) fn copy_back(&self, address: usize, len: usize) -> usize {
        self.copy_back_with(address, len, None)
    }

    /// Verification mode (`VICTORY_GPU_RO_CHECK=1`): warns if any GPU-to-title
    /// copy-back/merge writes changed bytes inside a GPU-read-only region.
    /// Covers card and non-card copies, compared and uncompared ranges, and
    /// both relay and synchronous paths.
    fn check_gpu_ro_merge(&self, title_at: usize, len: usize, path: &'static str) {
        if !gpu_ro_check() || len == 0 {
            return;
        }
        let at = title_at as u64;
        let len = len as u64;
        if overlaps_gpu_readonly(at, len) {
            static WARNED: AtomicU64 = AtomicU64::new(0);
            let n = WARNED.fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 16 || n.is_power_of_two() {
                tracing::warn!(
                    hit = n,
                    path,
                    range = format_args!("{at:#x}..{:#x}", at + len),
                    shadow = format_args!("{:#x}+{:#x}", self.start, self.len),
                    card = self.card.is_some(),
                    "VICTORY_GPU_RO_CHECK: GPU write merged into a GPU-read-only region"
                );
            }
        }
    }

    /// [`Shadow::copy_back`]; `found`, if given, is the pieces of the range
    /// that differ from the snapshot, found beforehand ([`find_all`]).
    pub(crate) fn copy_back_with(&self, address: usize, len: usize, found: Option<Vec<(usize, usize)>>) -> usize {
        if self.place.is_some() {
            return 0;
        }
        let snapshot = self.before.lock().unwrap_or_else(|e| e.into_inner());
        let mut written = 0;
        let (from, to) = self.inside(address, len);
        let start = self.start as usize;
        self.compared(from, to);
        if let Some(before) = &*snapshot
            && from < to
        {
            // SAFETY: `writing` set the snapshot's bytes of every declared
            // range, at the copy's offsets.
            let before = unsafe { std::slice::from_raw_parts(before.as_ptr().add(from), to - from) };
            // By 64 KiB piece: the copy compared with its bytes before the
            // submission (on several threads: gigabytes a frame, bound by
            // memory speed), title memory read only where the GPU wrote.
            #[cfg(feature = "diagnostics")]
            let scanning = std::time::Instant::now();
            let differing = match found {
                Some(found) => found,
                None => self.differing(from, to, before),
            };
            #[cfg(feature = "diagnostics")]
            let syncing = {
                use crate::copystat::{C, add};
                add(C::BackScanUs, scanning.elapsed().as_micros() as u64);
                add(C::BackDiffer, differing.len() as u64);
                std::time::Instant::now()
            };
            // Where the copy changes (the GPU wrote, and below the title's
            // bytes come in), a kept snapshot is no longer current.
            for &(at, n) in &differing {
                self.changed(at, at + n);
            }
            // Sized to each stretch read (`back_piece`): a zeroed 64 KiB per
            // range, most of whose ranges differ nowhere, was most of the
            // work for small ranges.
            let (mut title, mut mask, mut runs) = (Vec::new(), Vec::new(), Vec::new());
            for (at, n) in differing {
                // SAFETY: inside the mapping; only the submitting thread
                // writes it.
                let host = unsafe { std::slice::from_raw_parts_mut(self.data().add(at), n) };
                let old = &before[at - from..at - from + n];
                let read = |first: usize, title: &mut [u8]| {
                    read_site(READ_SITE_COPY_BACK, title.len());
                    crate::host::read_into((start + at + first) as *const u8, title)
                };
                let Some((first, n)) = back_piece(host, old, &mut title, &mut mask, &mut runs, read) else {
                    continue;
                };
                // Title memory as read, beside it with the card's bytes put
                // in: only the dwords that differ are written.
                let was: Vec<u8> = title.iter().zip(&mask).map(|(now, changed)| now ^ changed).collect();
                if !runs.is_empty() {
                    let put = put_changed(start + at + first, &was[..n], &title[..n]);
                    if put > 0 {
                        self.check_gpu_ro_merge(start + at + first, n, "copy_back");
                    }
                    written += put;
                }
            }
            // Our write shows as a title write at the copy's next refresh,
            // which copies those pages once more (some dozens of MB a
            // frame). Asking about the whole range here, to note them
            // current, cost more: 19-31 askings a frame over 110-174 MB of
            // view memory, each a walk of its guards.
            #[cfg(feature = "diagnostics")]
            crate::copystat::add(crate::copystat::C::BackSyncUs, syncing.elapsed().as_micros() as u64);
        }
        written
    }

    /// Offsets `[from, to)` of the copy are compared with the snapshot: for
    /// the frame line's counts.
    fn compared(&self, from: usize, to: usize) {
        #[cfg(feature = "diagnostics")]
        crate::copystat::add(crate::copystat::C::BackCompared, (to - from) as u64);
        let (bytes, ranges) = if self.window { (2, 5) } else { (3, 6) };
        BACK_CLASS[bytes].fetch_add((to - from) as u64, Ordering::Relaxed);
        BACK_CLASS[ranges].fetch_add(1, Ordering::Relaxed);
        if !self.window && self.len >= 1 << 20 {
            BACK_CLASS[4].fetch_add((to - from) as u64, Ordering::Relaxed);
        }
    }

    /// [`relay`]: the declared range `[address, address + len)` of a copy
    /// in the PC's memory is about to be looked through
    /// (`crate::shadow::find_all`) by the thread that settles: counted as
    /// [`Shadow::copy_back_with`] counts it.
    pub(crate) fn relay_compared(&self, address: usize, len: usize) {
        let (from, to) = self.inside(address, len);
        self.compared(from, to);
    }

    /// [`relay`], for a copy in the PC's memory: offsets `[at, at + n)`
    /// are a 64 KiB piece of a declared range that differed from the
    /// snapshot when it was looked through. What the card wrote there
    /// since the snapshot was last brought up goes into title memory, from
    /// the first to the last such byte, and into the snapshot, so that the
    /// next flight's merge finds only what the card writes from now on.
    /// The copy is read once and never written: a later flight's shaders
    /// may be writing it at this moment. Under the snapshot's lock, which
    /// [`Shadow::merge_under_writes`] holds while it reads title memory
    /// and puts the title's bytes into the copy and the snapshot: the two
    /// never see each other half done. `now` and `title` are scratch
    /// memory. Returns the bytes written to title memory.
    pub(crate) fn relay_merge(&self, at: usize, n: usize, now: &mut Vec<u8>, title: &mut Vec<u8>) -> usize {
        let start = self.start as usize;
        if self.card.is_some() || n == 0 || at + n > self.len as usize {
            return 0;
        }
        let mut snapshot = self.before.lock().unwrap_or_else(|e| e.into_inner());
        let Some(before) = snapshot.as_mut() else {
            return 0;
        };
        now.clear();
        now.reserve(n);
        // SAFETY: inside the copy's mapping (checked above), read into
        // room just reserved; the card may write the mapping meanwhile, and
        // each byte read is one it held at some moment.
        unsafe {
            std::ptr::copy_nonoverlapping(self.data().add(at), now.as_mut_ptr(), n);
            now.set_len(n);
        }
        // SAFETY: the snapshot's allocation holds the copy's length
        // (`writing`), and these offsets are in a range declared and not
        // done with, whose bytes it holds; nothing else touches them
        // without the lock held here.
        let held = unsafe { std::slice::from_raw_parts_mut(before.as_mut_ptr().add(at), n) };
        let Some(first) = first_difference(now, held) else {
            return 0;
        };
        #[cfg(feature = "diagnostics")]
        crate::copystat::add(crate::copystat::C::BackDiffer, 1);
        let last = last_difference(now, held).unwrap_or(first);
        let (at, n) = (at + first, last + 1 - first);
        let (now, held) = (&now[first..=last], &mut held[first..=last]);
        title.clear();
        title.resize(n, 0);
        // Title memory not there: looked at again when the next flight
        // that declared the range lands (the snapshot stays as it is).
        read_site(READ_SITE_LAND_BACK, n);
        if !crate::host::read_into((start + at) as *const u8, title) {
            return 0;
        }
        let was = title.clone();
        if !merge_piece(now, held, title) {
            return 0;
        }
        let put = put_changed(start + at, &was, title);
        if put > 0 {
            self.check_gpu_ro_merge(start + at, n, "relay_merge");
        }
        put
    }

    /// The 64 KiB pieces (cut at multiples of 64 KiB of title memory) of
    /// `[from, to)` of the copy that differ from `before` (the bytes from
    /// `from` on), as (offset, bytes) in order; compared on several threads
    /// when the range is big.
    fn differing(&self, from: usize, to: usize, before: &[u8]) -> Vec<(usize, usize)> {
        let (start, data) = (self.start as usize, self.data() as usize);
        let scan = |a: usize, b: usize| -> Vec<(usize, usize)> {
            let mut found = Vec::new();
            let mut at = a;
            while at < b {
                let n = (PIECE - (start + at) % PIECE).min(b - at);
                // SAFETY: inside the mapping, which nothing writes while a
                // submission's results are compared.
                let host = unsafe { std::slice::from_raw_parts((data + at) as *const u8, n) };
                if host != &before[at - from..at - from + n] {
                    found.push((at, n));
                }
                at += n;
            }
            found
        };
        const PER_THREAD: usize = 16 << 20;
        let threads = ((to - from) / PER_THREAD).clamp(1, 8);
        if threads == 1 {
            return scan(from, to);
        }
        // Cut on piece boundaries, so that every thread sees whole pieces.
        let cut = |i: usize| {
            if i == threads {
                return to;
            }
            let at = from + (to - from) / threads * i;
            scan_boundary(start, from, at)
        };
        let scan = &scan;
        std::thread::scope(|s| {
            let parts: Vec<_> = (0..threads)
                .map(|i| {
                    let (a, b) = (cut(i), cut(i + 1));
                    s.spawn(move || scan(a, b))
                })
                .collect();
            parts
                .into_iter()
                .flat_map(|part| match part.join() {
                    Ok(found) => found,
                    Err(panic) => std::panic::resume_unwind(panic),
                })
                .collect()
        })
    }

    /// After [`Shadow::copy_back`] of a submission's ranges: every submitted
    /// step that declared one of `ranges` (`(address, end)`, as declared) is
    /// done with it (one submission runs at a time), and the snapshot with
    /// the last range.
    ///
    /// With [`relay`] several submissions may hold a range: `ranges` are
    /// those of one of them (each once), and a range is done with when the
    /// last submission that declared it is ([`Flights`]).
    pub(crate) fn copy_back_done(&self, ranges: &[(usize, usize)]) {
        #[cfg(feature = "diagnostics")]
        crate::facewatch::landed(self.face_side(), ranges);
        if self.place.is_some() {
            return;
        }
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if relay() {
            let free = self.flights.lock().unwrap_or_else(|e| e.into_inner()).done(ranges);
            pending.retain(|r| free.binary_search(r).is_err());
        } else {
            pending.retain(|r| !ranges.contains(r));
        }
        self.has_pending.store(!pending.is_empty(), Ordering::Release);
        if !pending.is_empty() || self.card.is_some() {
            return;
        }
        if keeps() {
            // Kept for the next submission, if it is worth it (a megabyte
            // or more) and there is room.
            let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
            if !kept.1 && self.len >= 1 << 20 {
                if KEPT_BYTES.fetch_add(self.len, Ordering::Relaxed) + self.len <= kept_most() {
                    kept.1 = true;
                } else {
                    KEPT_BYTES.fetch_sub(self.len, Ordering::Relaxed);
                }
            }
            if kept.1 {
                return;
            }
            // Given back: nothing of it is current next time. (The lock
            // on the pieces ends here: `copy_back` takes it while it holds
            // the snapshot's.)
            kept.0.clear();
        }
        if let Some(bytes) = self.before.lock().unwrap_or_else(|e| e.into_inner()).take() {
            give_back(bytes);
        }
    }

    /// The 64 KiB pieces (cut at multiples of 64 KiB of title memory, as
    /// [`Shadow::differing`] cuts them) that hold offsets `[from, to)` of
    /// the copy; `from < to`.
    fn pieces(&self, from: usize, to: usize) -> std::ops::Range<usize> {
        pieces_of(self.start as usize, from, to)
    }

    /// The offsets in the copy that piece `piece` holds.
    fn piece(&self, piece: usize) -> (usize, usize) {
        piece_at(self.start as usize, self.len as usize, piece)
    }

    /// The copy's bytes at offsets `[from, to)` change: a kept snapshot is
    /// not current there any more.
    fn changed(&self, from: usize, to: usize) {
        if !keeps() || from >= to {
            return;
        }
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        if kept.0.is_empty() {
            return;
        }
        for piece in self.pieces(from, to) {
            kept.0[piece] = false;
        }
    }

    /// Whether shaders of a submission not yet copied back may be writing
    /// the copy.
    pub(crate) fn writes_pending(&self) -> bool {
        self.has_pending.load(Ordering::Acquire)
    }

    /// Whether one of those submissions may be writing in title memory
    /// `[from, to)`.
    pub(crate) fn writes_pending_in(&self, from: usize, to: usize) -> bool {
        self.has_pending.load(Ordering::Acquire)
            && self.pending.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|&(a, e)| a < to && e > from)
    }

    /// Whether [`Shadow::update`] of `[address, address + len)` would leave
    /// title bytes behind: a range shaders may be writing holds a page the
    /// title wrote since the copy last took it. The answer comes from the
    /// write-watch journal alone, as the submission's one asking left it
    /// (`crate::watch::asked`); where the journal cannot say (memory not
    /// write-watched, a range not asked about) it is yes. A page the copy
    /// never took whole counts as written if the title ever wrote it.
    ///
    /// For submissions sent to the card without a wait
    /// (`crate::host::late`): the ranges are those of flights in the air,
    /// which are then settled before this refresh.
    pub(crate) fn stale_under_writes(&self, address: usize, len: usize) -> bool {
        let (start, end) = (self.start as usize, (self.start + self.len) as usize);
        let (from, to) = (address.max(start), (address + len).min(end));
        if from >= to {
            return false;
        }
        let busy: Vec<(usize, usize)> = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|&&(a, e)| a < to && e > from)
            .map(|&(a, e)| (a.max(from), e.min(to)))
            .collect();
        if busy.is_empty() {
            return false;
        }
        if self.watched.load(Ordering::Relaxed) == NOT_WATCHED {
            return true;
        }
        let base = start / PAGE;
        let _lock = self.copy_lock.lock().unwrap_or_else(|e| e.into_inner());
        busy.into_iter().any(|(a, e)| match crate::watch::asked(a, e) {
            Some((_, written)) => !stale_pages_in_atomic(base, &self.copied, a, e, &written).is_empty(),
            None => true,
        })
    }

    /// Where [`Shadow::stale_under_writes`] says yes: puts the bytes the
    /// title changed into the copy, in the ranges shaders may be writing,
    /// and only those bytes, so that what the shaders write beside them
    /// stays (`crate::host::late_exact`). For each page of such a range
    /// that the title wrote since the copy last took it, title memory as
    /// it is now is compared with what the copy held when the range was
    /// given to the shaders: the copy's CPU side for a copy in the card's
    /// memory (the changed runs go up before the next submission, each a
    /// copy of its own bytes, `runs_left` of them at most), the snapshot
    /// for the others (the changed bytes go into the copy and into the
    /// snapshot, so the compare after the card ran takes them for the
    /// title's and not the shaders').
    ///
    /// Whether the caller must still settle the flights: the journal
    /// cannot say what was written, a snapshot is missing, or `runs_left`
    /// ran out. Pages done before that stay done.
    pub(crate) fn merge_under_writes(&self, address: usize, len: usize, runs_left: &mut usize) -> bool {
        crate::host::upcheck::mark_if_on(9, self.id);
        let (start, end) = (self.start as usize, (self.start + self.len) as usize);
        let (from, to) = (address.max(start), (address + len).min(end));
        if from >= to {
            return false;
        }
        let busy: Vec<(usize, usize)> = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|&&(a, e)| a < to && e > from)
            .map(|&(a, e)| (a.max(from), e.min(to)))
            .collect();
        if busy.is_empty() {
            return false;
        }
        if self.watched.load(Ordering::Relaxed) == NOT_WATCHED {
            note_stale(0);
            return true;
        }
        // The declared ranges overlap (views of the title's whole heap from
        // dozens of offsets): as one range each page is asked about and
        // compared once. Every byte of it is in a declared range, and of a
        // copy in the PC's memory in the snapshot.
        let busy = if crate::watch::light() { joined(busy) } else { busy };
        let base = start / PAGE;
        for (a, e) in busy {
            // As the refresh itself asks (`update_free`): the journal if
            // the submission's asking covered the range, else the kernel,
            // else the guards. The journal alone said nothing for copies
            // of view memory, which is guarded and not write-watched, and
            // those were all of run 99's cases: the flights were settled
            // 4-5 times a frame for "0 pages looked at".
            let Some((now, written)) = crate::watch::writes(a, e, true) else {
                note_stale(1);
                return true;
            };
            let stale: Vec<usize> = {
                let _lock = self.copy_lock.lock().unwrap_or_else(|e| e.into_inner());
                stale_pages_in_atomic(base, &self.copied, a, e, &written)
            };
            if stale.is_empty() {
                continue;
            }
            // The lock of the copy's reference (the snapshot, or the
            // CPU's side of a copy in the card's memory), from before
            // title memory is read until the title's bytes are in: with
            // the copy-back on its own thread ([`relay`]) that thread
            // puts what the card wrote into title memory and into the
            // reference under the same lock, and a page read before
            // such a merge and compared after it would take the card's
            // bytes for the title's.
            let merging = self.merging.write().unwrap_or_else(|e| e.into_inner());
            let mut before = self.before.lock().unwrap_or_else(|e| e.into_inner());
            // A copy in the card's memory reads its page's bytes through the pre-state holder: the
            // dense holder's whole copy, or the sparse holder's piece that page is in. A page
            // without a piece (a write no declaration covered) is settled, not compared.
            let carded = self.card.is_some();
            if carded && self.pre_state.is_none() {
                note_stale(3);
                return true;
            }
            let snapshot = (!carded).then(|| before.as_mut().map_or(0, |snapshot| snapshot.as_mut_ptr() as usize));
            if snapshot == Some(0) {
                note_stale(3);
                return true;
            }
            // A page's part in the range, compared and put in: the runs it
            // changed; unread if the page is not there (left as it is, and
            // looked at again next time), or over if it had too many.
            enum PageMerge {
                Unread,
                Over,
                Merged(Vec<(usize, usize)>, u64),
            }
            struct UnderSlots(Vec<std::cell::UnsafeCell<PageMerge>>);
            // SAFETY: each worker writes exclusively to its own index `i`.
            unsafe impl Sync for UnderSlots {}
            impl UnderSlots {
                unsafe fn write(&self, index: usize, value: PageMerge) {
                    // SAFETY: caller guarantees exclusive access to `index`.
                    unsafe { *self.0[index].get() = value };
                }
            }
            let left = std::sync::atomic::AtomicI64::new(*runs_left as i64);
            let over = std::sync::atomic::AtomicBool::new(false);
            let done = UnderSlots((0..stale.len()).map(|_| std::cell::UnsafeCell::new(PageMerge::Unread)).collect());
            let page_of = |i: usize| -> (usize, usize) { ((stale[i] * PAGE).max(a), ((stale[i] + 1) * PAGE).min(e)) };
            // The race witness is taken once for the range's pages (VICTORY_SPARSE_RACE_CHECK; off
            // by default, and then the pages below take none of its atomics).
            let race = sparse_race_check();
            let one = |i: usize| {
                let (lo, hi) = page_of(i);
                if lo < hi && !over.load(Ordering::Relaxed) {
                    // The race witness around this page: the stamp before, again after the merge,
                    // the merge's own stamp of its write, and the per-copy count a declaration fill
                    // reads. The lock held above (`merging` alone) is the write lock, but a
                    // declaration fill takes only a try-probe of it (E6) and does not stay out by it.
                    let _ref_writing = race.then(|| RefWriting::begin(&self.ref_writing));
                    let off = lo - self.start as usize;
                    let watch = RaceWatch::new(self, RACE_GEN_CHANGED_MERGE, off, hi - lo, "merge_under_writes");
                    let held = if carded {
                        match self.pre_state.ptr(off) {
                            Some(ptr) => ptr,
                            None => {
                                if watch.before().is_some() {
                                    race_seen(RACE_PIECE_GONE, self, off, hi - lo, watch.before(), None, "merge_under_writes");
                                }
                                watch.disarm();
                                UNDER_UNREAD.fetch_add(1, Ordering::Relaxed);
                                note_stale(4);
                                return;
                            }
                        }
                    } else {
                        // SAFETY: inside the snapshot, at the page's offset in the copy.
                        unsafe { (snapshot.expect("a snapshot") as *mut u8).add(lo - self.start as usize) }
                    };
                    // SAFETY: the reference holds the copy's bytes at the
                    // copy's offsets, and these are in a declared range; the
                    // locks held above keep out what else writes them, and
                    // no two pages are the same.
                    let outcome = match unsafe { self.merge_page_under_writes(lo, hi - lo, held, &left) } {
                        Ok(Some((runs, bytes))) => {
                            UNDER_PAGES.fetch_add(1, Ordering::Relaxed);
                            UNDER_BYTES.fetch_add(bytes, Ordering::Relaxed);
                            PageMerge::Merged(runs, bytes)
                        }
                        Ok(None) => PageMerge::Unread,
                        Err(()) => {
                            over.store(true, Ordering::Relaxed);
                            PageMerge::Over
                        }
                    };
                    // The race witness: the stamp after the page's merge and the merge's own stamp
                    // of the bytes it wrote into the reference.
                    let wrote = match &outcome {
                        PageMerge::Merged(runs, _) => !runs.is_empty(),
                        PageMerge::Unread | PageMerge::Over => false,
                    };
                    watch.finish();
                    if race && wrote {
                        self.pre_state.stamp(off, hi - lo, W_UNDER);
                    }
                    // SAFETY: index `i` is written exclusively by this worker.
                    unsafe { done.write(i, outcome) };
                }
            };
            // (Not on the threads of `wide`: the thread that waits there
            // takes whatever work comes, and a landing's takes the lock.)
            if stale.len() > 2 && under_wide() {
                crate::land::each_under(stale.len(), &one);
            } else {
                (0..stale.len()).for_each(one);
            }
            *runs_left = left.into_inner().max(0) as usize;
            let done: Vec<PageMerge> = done.0.into_iter().map(std::cell::UnsafeCell::into_inner).collect();
            let mut total_runs = 0usize;
            for entry in &done {
                if let PageMerge::Merged(runs, _) = entry {
                    total_runs += runs.len();
                }
            }
            if total_runs > 0
                && let Some(card) = &self.card
            {
                let mut dirty = card.dirty.lock().unwrap_or_else(|e| e.into_inner());
                dirty.reserve(total_runs);
                for (i, entry) in done.iter().enumerate() {
                    let PageMerge::Merged(runs, _) = entry else {
                        continue;
                    };
                    if runs.is_empty() {
                        continue;
                    }
                    let lo = (stale[i] * PAGE).max(a);
                    let base_off = lo - start;
                    push_dirty_runs(&mut dirty, runs.iter().map(|&(r, m)| (base_off + r, base_off + r + m)));
                }
                // (Under the lock: what takes the list sees it or finds it set.)
                if !card.touched.swap(true, Ordering::AcqRel)
                    && let Some(me) = card.me.get()
                {
                    TOUCHED.lock().unwrap_or_else(|e| e.into_inner()).push(me.clone());
                }
            }
            drop(before);
            drop(merging);
            let mut pages_read = 0u64;
            let mut total_bytes = 0u64;
            {
                let _lock = self.copy_lock.lock().unwrap_or_else(|e| e.into_inner());
                for (i, entry) in done.iter().enumerate() {
                    match entry {
                        PageMerge::Unread => continue,
                        PageMerge::Over => {
                            pages_read += 1;
                            continue;
                        }
                        PageMerge::Merged(_, bytes) => {
                            pages_read += 1;
                            total_bytes += *bytes;
                        }
                    }
                    let (lo, hi) = ((stale[i] * PAGE).max(a), ((stale[i] + 1) * PAGE).min(e));
                    // Taken, if the range holds all of the page that is in the
                    // copy; else the rest of it is the refresh's, which notes
                    // only whole pages, and the page is looked at again.
                    if lo < hi
                        && (stale[i] * PAGE).max(start) >= a
                        && ((stale[i] + 1) * PAGE).min(end) <= e
                        && let Some(at) = self.copied.get(stale[i] - base)
                    {
                        at.store(now, Ordering::Release);
                    }
                }
            }
            if pages_read > 0 {
                MERGED[0].fetch_add(pages_read, Ordering::Relaxed);
            }
            if total_runs > 0 {
                MERGED[1].fetch_add(total_runs as u64, Ordering::Relaxed);
            }
            if total_bytes > 0 {
                MERGED[2].fetch_add(total_bytes, Ordering::Relaxed);
            }
            drop(done);
            if over.into_inner() {
                note_stale(2);
                return true;
            }
        }
        false
    }

    /// Of [`Shadow::merge_under_writes`]: title memory `[lo, lo + n)`, in one
    /// page, compared with the reference, which begins at `held`, and put in.
    /// The runs that changed and their total bytes, none if it cannot be read,
    /// and an error if there were more to copy one by one than `left`.
    ///
    /// # Safety
    /// The reference holds the copy's length, and nothing else writes these
    /// bytes of it during the call.
    unsafe fn merge_page_under_writes(
        &self,
        lo: usize,
        n: usize,
        held: *mut u8,
        left: &std::sync::atomic::AtomicI64,
    ) -> Result<Option<(Vec<(usize, usize)>, u64)>, ()> {
        thread_local! {
            static TITLE: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        TITLE.with_borrow_mut(|title| {
            title.resize(PAGE, 0);
            let title = &mut title[..n];
            read_site(READ_SITE_UNDER, n);
            if !crate::host::read_into(lo as *const u8, title) {
                return Ok(None);
            }
            let at = lo - self.start as usize;
            // SAFETY: the caller's: the page's bytes in the holder (the dense holder's copy, the
            // sparse holder's piece, or the snapshot), `n` bytes of it.
            let held = unsafe { std::slice::from_raw_parts_mut(held, n) };
            if self.card.is_some() {
                // Whole words go up as pairs, all of them in one
                // dispatch: only what is a copy of its own counts.
                let words_under = crate::host::words_under();
                let runs = if words_under { word_runs(lo, title, held) } else { changed_runs(title, held) };
                let copies = if words_under {
                    runs.iter().filter(|&&(r, m)| !crate::host::goes_as_words(at + r, m)).count() as i64
                } else {
                    runs.len() as i64
                };
                if copies > 0 && left.fetch_sub(copies, Ordering::Relaxed) < copies {
                    return Err(());
                }
                let was = (!runs.is_empty() && crate::host::upcheck::on()).then(|| held.to_vec());
                let mut bytes = 0u64;
                for &(r, m) in &runs {
                    held[r..r + m].copy_from_slice(&title[r..r + m]);
                    bytes += m as u64;
                }
                if let Some(was) = was {
                    crate::host::upcheck::note(self.id, at, &was, held);
                }
                return Ok(Some((runs, bytes)));
            }
            let runs = changed_runs(title, held);
            let mut bytes = 0u64;
            for &(r, m) in &runs {
                // SAFETY: inside the copy's mapping. The card may be
                // writing the copy beside these bytes; they are
                // written here and nothing around them.
                unsafe { std::ptr::copy_nonoverlapping(title.as_ptr().add(r), self.data().add(at + r), m) };
                held[r..r + m].copy_from_slice(&title[r..r + m]);
                bytes += m as u64;
            }
            Ok(Some((runs, bytes)))
        })
    }

    /// At submission: copies what changed of `[address, address + len)`
    /// since it was last copied (all of it if the memory is not
    /// write-watched). Returns the bytes copied.
    pub(crate) fn update(&self, address: usize, len: usize) -> usize {
        let n = self.update_ranges(address, len);
        #[cfg(feature = "diagnostics")]
        if !self.data().is_null() {
            crate::facewatch::looked(self.face_side(), address as u64, len as u64, self.data().cast_const());
        }
        n
    }

    fn update_ranges(&self, address: usize, len: usize) -> usize {
        // In place: the card reads title memory itself.
        if self.place.is_some() {
            return 0;
        }
        let (start, end) = (self.start as usize, (self.start + self.len) as usize);
        let (from, to) = (address.max(start), (address + len).min(end));
        if from >= to {
            return 0;
        }
        let mut busy: Vec<(usize, usize)> = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .copied()
            .filter(|&(a, e)| a < to && e > from)
            .collect();
        if !busy.is_empty() {
            // Around ranges shaders are writing: the gaps, each as below
            // (in the world most submissions have such ranges; copying the
            // gaps whole cost ~1 s per frame).
            busy.sort_unstable();
            let (mut at, mut bytes) = (from, 0);
            for (a, e) in busy {
                if a > at {
                    bytes += self.update_free(at, a);
                }
                at = at.max(e);
            }
            if at < to {
                bytes += self.update_free(at, to);
            }
            return bytes;
        }
        self.update_free(from, to)
    }

    /// Whether [`Shadow::update`] of `[address, address + len)` would copy
    /// nothing, and knows it without asking anything
    /// (`crate::watch::nothing_new`). `false` if it would have to ask.
    pub(crate) fn nothing_new(&self, address: usize, len: usize) -> bool {
        if self.place.is_some() {
            return true;
        }
        let (start, end) = (self.start as usize, (self.start + self.len) as usize);
        let (from, to) = (address.max(start), (address + len).min(end));
        if from >= to {
            return true;
        }
        if !matches!(self.watched.load(Ordering::Relaxed), 1 | GUARDED) {
            return false;
        }
        if self.has_pending.load(Ordering::Acquire)
            && self.pending.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|&(a, e)| a < to && e > from)
        {
            return false;
        }
        let same = crate::watch::nothing_new_single(from, to, start / PAGE, &self.copied, self.ranged_lockfree(from, to));
        #[cfg(feature = "diagnostics")]
        if same {
            use crate::copystat::{C, add};
            add(C::Checked, (to - from) as u64);
            add(C::Unchanged, (to - from) as u64);
        }
        same
    }

    /// What [`Shadow::nothing_new`] of `[from, to)` reads under this copy's
    /// locks: the answer, or the range cut to the buffer with its pages'
    /// notes from `copied`, for [`nothing_new_all`] to answer
    /// with others'. Notes copied out can only be older than the copy's, so
    /// the answer can only be `false` more often.
    fn new_look(&self, from: usize, to: usize) -> Result<(usize, usize, Vec<u64>, u64), bool> {
        if self.place.is_some() {
            return Err(true);
        }
        let (start, end) = (self.start as usize, (self.start + self.len) as usize);
        let (from, to) = (from.max(start), to.min(end));
        if from >= to {
            return Err(true);
        }
        if !matches!(self.watched.load(Ordering::Relaxed), 1 | GUARDED) {
            return Err(false);
        }
        if self.has_pending.load(Ordering::Acquire)
            && self.pending.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|&(a, e)| a < to && e > from)
        {
            return Err(false);
        }
        let (first, last, base) = (from / PAGE, to.div_ceil(PAGE), start / PAGE);
        // The notes as the lock-free readers take them ([`Shadow::nothing_new_with`]).
        let Some(taken) = first.checked_sub(base).and_then(|at| self.copied.get(at..last - base)) else {
            return Err(false);
        };
        Ok((from, to, taken.iter().map(|at| at.load(Ordering::Acquire)).collect(), self.ranged_lockfree(from, to)))
    }

    /// Lock-free [`Shadow::nothing_new`] using a pre-snapshotted `ahead` list
    /// from [`crate::watch::ahead_snapshot_into`]. Acquires zero locks on the
    /// common (no pending shader writes) path.
    pub(crate) fn nothing_new_with(&self, ahead: &[(usize, usize)], address: usize, len: usize) -> bool {
        if self.place.is_some() {
            return true;
        }
        let (start, end) = (self.start as usize, (self.start + self.len) as usize);
        let (from, to) = (address.max(start), (address + len).min(end));
        if from >= to {
            return true;
        }
        if !matches!(self.watched.load(Ordering::Relaxed), 1 | GUARDED) {
            return false;
        }
        // Around ranges shaders are writing the refresh asks gap by gap.
        if self.has_pending.load(Ordering::Acquire)
            && self.pending.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|&(a, e)| a < to && e > from)
        {
            return false;
        }
        let same = crate::watch::nothing_new_with(ahead, from, to, start / PAGE, &self.copied, self.ranged_lockfree(from, to));
        #[cfg(feature = "diagnostics")]
        if same {
            use crate::copystat::{C, add};
            add(C::Checked, (to - from) as u64);
            add(C::Unchanged, (to - from) as u64);
        }
        same
    }

    /// Lock-free SeqLock read of `ranged` for [`Shadow::nothing_new_with`].
    fn ranged_lockfree(&self, from: usize, to: usize) -> u64 {
        loop {
            let s1 = self.ranged_seq.load(Ordering::Acquire);
            if s1 & 1 != 0 {
                std::hint::spin_loop();
                continue;
            }
            let mut best = 0u64;
            for slot in &self.ranged {
                let a = slot.0.load(Ordering::Relaxed);
                let b = slot.1.load(Ordering::Relaxed);
                let t = slot.2.load(Ordering::Relaxed);
                if a <= from && to <= b && t > best {
                    best = t;
                }
            }
            std::sync::atomic::fence(Ordering::Acquire);
            if self.ranged_seq.load(Ordering::Relaxed) == s1 {
                return best;
            }
        }
    }

    /// The latest asking after which a range that holds `[from, to)` was
    /// taken whole (0: none is known). The caller holds `copy_lock`.
    fn ranged(&self, from: usize, to: usize) -> u64 {
        let mut best = 0u64;
        for slot in &self.ranged {
            let a = slot.0.load(Ordering::Relaxed);
            let b = slot.1.load(Ordering::Relaxed);
            let t = slot.2.load(Ordering::Relaxed);
            if a <= from && to <= b && t > best {
                best = t;
            }
        }
        best
    }
    /// [`Shadow::update`] of `[from, to)` (inside the buffer) where no
    /// shader writes.
    fn update_free(&self, from: usize, to: usize) -> usize {
        if self.watched.load(Ordering::Relaxed) != NOT_WATCHED {
            if let Some((now, written)) = crate::watch::writes(from, to, true) {
                // (A range whose blocks rest after a write has no guard now.)
                let guarded = crate::watch::guarded(from, to) || self.watched.load(Ordering::Relaxed) == GUARDED;
                self.watched.store(if guarded { GUARDED } else { 1 }, Ordering::Relaxed);
                let copied = self.copy_stale(from, to, now, &written);
                self.refresh_check(from, to);
                #[cfg(feature = "diagnostics")]
                {
                    use crate::copystat::{C, add};
                    add(C::Checked, (to - from) as u64);
                    add(C::Unchanged, (to - from).saturating_sub(copied) as u64);
                }
                return copied;
            }
            self.watched.store(NOT_WATCHED, Ordering::Relaxed);
            #[cfg(feature = "diagnostics")]
            say_not_watched(from, to);
        }
        #[cfg(feature = "diagnostics")]
        crate::copystat::add(crate::copystat::C::WholeBytes, (to - from) as u64);
        #[cfg(feature = "diagnostics")]
        let started = std::time::Instant::now();
        self.copy(from, to);
        #[cfg(feature = "diagnostics")]
        crate::copystat::whole(from, to - from, started.elapsed().as_micros() as u64);
        to - from
    }

}

/// Diagnostics: what Windows says of memory a copy found not write-watched
/// (copied whole at every refresh), once for each of its first 16
/// allocations: where the allocation starts, its region, kind and
/// protections, to find who made it without write watching.
#[cfg(feature = "diagnostics")]
fn say_not_watched(from: usize, to: usize) {
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
    static SEEN: Mutex<Vec<usize>> = Mutex::new(Vec::new());
    // SAFETY: plain data the query fills in.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a valid out pointer of the right size.
    if unsafe { VirtualQuery(from as *const std::ffi::c_void, &mut info, size_of_val(&info)) } == 0 {
        return;
    }
    let base = info.AllocationBase as usize;
    {
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        if seen.len() >= 16 || seen.contains(&base) {
            return;
        }
        seen.push(base);
    }
    tracing::info!(
        range = format_args!("{from:#x}+{:#x}", to - from),
        allocation = format_args!("{base:#x}"),
        region = format_args!("{:#x}+{:#x}", info.BaseAddress as usize, info.RegionSize),
        kind = format_args!("{:#x}", info.Type),
        state = format_args!("{:#x}", info.State),
        protect = format_args!("{:#x}", info.Protect),
        allocation_protect = format_args!("{:#x}", info.AllocationProtect),
        "memory a copy found not write-watched (copied whole at every refresh)"
    );
}

impl Shadow {
    /// Diagnostic (`VICTORY_REFRESH_CHECK=1`; off by default): after a
    /// refresh of `[from, to)` that trusted the write watch or the guards,
    /// the first 256 bytes of every 64 KiB block of it are read from title
    /// memory and compared with the copy. A block that differs on three
    /// refreshes in a row was changed with nothing to tell of it (a write
    /// through another view of its pages, as DirectStorage's page
    /// destinations make) and the card reads old bytes there: said with
    /// the copy and the address. One that differs once is a write of the
    /// title's that arrived between the refresh and the look.
    fn refresh_check(&self, from: usize, to: usize) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| std::env::var_os("VICTORY_REFRESH_CHECK").is_some_and(|v| v == "1")) {
            return;
        }
        const SAMPLE: usize = 256;
        // Blocks found differing: how many refreshes in a row.
        static DIFFERING: Mutex<Option<std::collections::HashMap<usize, u32>>> = Mutex::new(None);
        static SAID: AtomicU64 = AtomicU64::new(0);
        static UNCHECKED: AtomicU64 = AtomicU64::new(0);
        let start = self.start as usize;
        let mut title = [0u8; SAMPLE];
        let mut at = from;
        while at < to {
            let n = SAMPLE.min(to - at);
            // Stage S4.2: a carded copy is checked where its reference holds the block - the
            // sparse pieces the merge trusts, or the dense fallback. A block the holder has no
            // bytes for is not checked (the copy's sends read title memory for it); counted once.
            let Some(copy) = self.pre_state.bytes(at - start, n) else {
                UNCHECKED.fetch_add(1, Ordering::Relaxed);
                at = (at / PAGE + 1) * PAGE;
                continue;
            };
            if crate::host::read_into(at as *const u8, &mut title[..n]) {
                let mut map = DIFFERING.lock().unwrap_or_else(|e| e.into_inner());
                let map = map.get_or_insert_with(Default::default);
                if copy == &title[..n] {
                    map.remove(&at);
                } else {
                    let times = map.entry(at).or_insert(0);
                    *times += 1;
                    if *times == 3 {
                        let said = SAID.fetch_add(1, Ordering::Relaxed) + 1;
                        if said <= 64 || said.is_power_of_two() {
                            tracing::warn!(
                                said,
                                copy = self.id,
                                copy_start = format_args!("{start:#x}"),
                                copy_bytes = self.len,
                                address = format_args!("{at:#x}"),
                                refreshed = format_args!("{from:#x}..{to:#x}"),
                                on_the_card = self.card.is_some(),
                                window = self.window,
                                "a host copy of title memory is stale after its refresh, three times in a row:                                  the memory changed with nothing to tell of it (VICTORY_REFRESH_CHECK=1)"
                            );
                        }
                    }
                }
            }
            // The first bytes of the next 64 KiB block.
            at = (at / PAGE + 1) * PAGE;
        }
        let unchecked = UNCHECKED.load(Ordering::Relaxed);
        if unchecked > 0 {
            static SAID_UNCHECKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !SAID_UNCHECKED.swap(true, Ordering::Relaxed) {
                tracing::info!(
                    unchecked,
                    copy = self.id,
                    "VICTORY_REFRESH_CHECK: blocks the reference holds no pre-state for are not checked (their sends read title memory)"
                );
            }
        }
    }

    /// Copies the pages of `[from, to)` written after their last copy
    /// (`written`: last writes by page, in page order; `now`: this
    /// asking), whole pages within the buffer.
    fn copy_stale(&self, from: usize, to: usize, now: u64, written: &[(usize, u64)]) -> usize {
        let base = self.start as usize / PAGE;
        let _lock = self.copy_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut writes = written.iter().peekable();
        // Pages the range holds in part are never noted in `copied`, and
        // were copied again at every refresh of the range, written or not:
        // of the heap's buffer views alone two ends for each of 4,400
        // copies, every frame. A range that was taken whole, and not written
        // since, is as it was.
        let ranged = if crate::watch::light() { self.ranged(from, to) } else { 0 };
        let (mut runs, mut run) = (Vec::new(), None::<(usize, bool)>);
        // Pages taken before and written since: in the order of their runs.
        let mut again_at: Vec<(usize, u64)> = Vec::new();
        // Whole pages whose copied epoch becomes `now` once `take_all` finishes:
        // lock-free `nothing_new_with` / `nothing_new_single` readers load `copied`
        // without `copy_lock`, so stamps must be published only after their bytes land.
        let mut stamp: Vec<usize> = Vec::new();
        let last = (to - 1) / PAGE;
        for page in from / PAGE..=last {
            let write = match writes.peek() {
                Some(&&(p, w)) if p == page => {
                    writes.next();
                    w
                }
                _ => 0,
            };
            let cur = self.copied[page - base].load(Ordering::Relaxed);
            let taken = cur.max(ranged);
            if taken == 0 || write > taken {
                // A page only partly in the range is copied in part: it
                // stays stale for the rest.
                let (start, end) = (self.start as usize, (self.start + self.len) as usize);
                if (page * PAGE).max(start) >= from && ((page + 1) * PAGE).min(end) <= to {
                    stamp.push(page - base);
                }
                // Cut where pages taken before meet pages never taken.
                let again = taken != 0;
                if again {
                    again_at.push((page, taken));
                }
                if let Some((first, known)) = run
                    && known != again
                {
                    runs.push(((first * PAGE).max(from), (page * PAGE).min(to), known));
                    run = None;
                }
                run.get_or_insert((page, again));
            } else if let Some((first, known)) = run.take() {
                runs.push(((first * PAGE).max(from), (page * PAGE).min(to), known));
            }
        }
        // Cut to the range: next to it shaders may be writing the copy.
        if let Some((first, known)) = run {
            runs.push(((first * PAGE).max(from), ((last + 1) * PAGE).min(to), known));
        }
        let runs = by_parts(runs, &again_at, &crate::watch::parts_written(&again_at));
        let bytes = self.take_all(runs);
        for i in stamp {
            self.copied[i].store(now, Ordering::Release);
        }
        if crate::watch::light() {
            // All of the range is in the copy as of this asking.
            let prev1_len = self.ranged[1].1.load(Ordering::Relaxed).saturating_sub(self.ranged[1].0.load(Ordering::Relaxed));
            let update_longest = to - from >= prev1_len;
            let seq = self.ranged_seq.load(Ordering::Relaxed);
            self.ranged_seq.store(seq + 1, Ordering::Relaxed);
            std::sync::atomic::fence(Ordering::Release);
            self.ranged[0].0.store(from, Ordering::Relaxed);
            self.ranged[0].1.store(to, Ordering::Relaxed);
            self.ranged[0].2.store(now, Ordering::Relaxed);
            if update_longest {
                self.ranged[1].0.store(from, Ordering::Relaxed);
                self.ranged[1].1.store(to, Ordering::Relaxed);
                self.ranged[1].2.store(now, Ordering::Relaxed);
            }
            self.ranged_seq.store(seq + 2, Ordering::Release);
        }
        bytes
    }

    /// [`Shadow::take`] of `runs` (from, to, known), on several threads if
    /// they are long: the big heap's copy has some 4 MB of them in each of
    /// 14 refreshes a frame, on one thread while the others had nothing.
    fn take_all(&self, runs: Vec<(usize, usize, bool)>) -> usize {
        const LONG: usize = 1 << 20;
        const PART: usize = 256 << 10;
        let bytes = runs.iter().map(|r| r.1 - r.0).sum();
        if bytes < LONG || !crate::watch::light() {
            for (from, to, known) in runs {
                self.take(from, to, known);
            }
            return bytes;
        }
        let mut parts = Vec::with_capacity(bytes / PART + runs.len());
        for (from, to, known) in runs {
            let mut at = from;
            while at < to {
                // Whole pages to a part.
                let next = ((at / PAGE) * PAGE + PART).min(to);
                parts.push((at, next, known));
                at = next;
            }
        }
        let this = std::ptr::from_ref(self) as usize;
        wide_each(parts.len(), move |i| {
            // SAFETY: `wide_each` returns when every part is done, before
            // the borrow of `self` ends. The parts lie apart.
            let this = unsafe { &*(this as *const Shadow) };
            let (from, to, known) = parts[i];
            this.take(from, to, known);
        });
        bytes
    }

    /// `known`: the copy held it before.
    fn take(&self, from: usize, to: usize, known: bool) -> usize {
        crate::host::upcheck::mark_if_on(7, self.id);
        if self.title_sends() {
            // A copy whose sends read title memory has no CPU side to compare against: its refresh
            // notes the range and the send reads title memory for it, whole. (History: the landing
            // echo that used to skip re-sending pages only a landing wrote belonged to the dense
            // mirror path and was deleted with it in stage S4.2; its dead writer half - the
            // `landings`/`landing` bits this branch used to read - was removed by the S4.3
            // residual cleanup.)
            return self.copy(from, to);
        }
        thread_local! {
            /// A page of title memory, as read.
            static TITLE: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        // Every copy in the card's memory whose sends do not read title memory is a two-sided
        // by-address arena (`VICTORY_ARENA_ONE=0`): only the dwords the title changed go up, and
        // its CPU side is its own (`Shadow::card_data`).
        let Some(card) = self.card.as_ref().filter(|_| self.changes_only.load(Ordering::Relaxed)) else {
            return self.copy(from, to);
        };
        let whole = !known && card.before.get().is_none();
        let start = self.start as usize;
        // One `copy_mapped` is one kernel call: read a chunk at a time and look at the pages
        // inside it (see [`read_chunk`]).
        let chunk = read_chunk();
        TITLE.with_borrow_mut(|title| {
            title.resize(chunk, 0);
            let mut at = from;
            while at < to {
                let n = (chunk - at % chunk).min(to - at);
                // (Pages that are not there read as zeros.)
                crate::host::copy_mapped(title.as_mut_ptr(), at as *const u8, n, false);
                read_site(READ_SITE_REFRESH, n);
                let mut page = at;
                while page < at + n {
                    let page_len = (PAGE - page % PAGE).min(at + n - page);
                    let offset = page - at;
                    let title = &mut title[offset..offset + page_len];
                    // SAFETY: inside the mapping of the copy's CPU side, which
                    // nothing else reads or writes there (the card copies from
                    // it): no shader's range holds it, and the parts of a
                    // refresh lie apart.
                    let held = unsafe { std::slice::from_raw_parts_mut(self.cpu_side().add(page - start), page_len) };
                    let was = crate::host::upcheck::on().then(|| held.to_vec());
                    let runs = if whole {
                        held.copy_from_slice(title);
                        self.changed(page - start, page - start + page_len);
                        vec![(0, page_len)]
                    } else {
                        let runs = word_runs_and_update(page, title, held);
                        for &(a, len) in &runs {
                            self.changed(page - start + a, page - start + a + len);
                        }
                        runs
                    };
                    self.card_changed_runs(runs.iter().map(|&(a, len)| (page - start + a, page - start + a + len)));
                    if let Some(was) = was {
                        crate::host::upcheck::note(self.id, page - start, &was, held);
                    }
                    SEND[0].fetch_add(page_len as u64, Ordering::Relaxed);
                    if runs.is_empty() {
                        SEND[1].fetch_add(page_len as u64, Ordering::Relaxed);
                    }
                    SEND[2].fetch_add(runs.iter().map(|r| r.1 as u64).sum(), Ordering::Relaxed);
                    SEND[3].fetch_add(runs.len() as u64, Ordering::Relaxed);
                    page += page_len;
                }
                at += n;
            }
        });
        to - from
    }

    /// Copies title memory `[from, to)`, cut to the buffer, into the copy.
    fn copy(&self, from: usize, to: usize) -> usize {
        crate::host::upcheck::mark_if_on(8, self.id);
        let (start, end) = (self.start as usize, (self.start + self.len) as usize);
        let (from, to) = (from.max(start), to.min(end));
        // A writable copy of the Mapped class: there is no send list. The reference (the pre-state)
        // takes the title's bytes, as the send path's refresh does, and the card side is the mapping
        // itself, which receives exactly those bytes here - so shaders read what a send would have
        // put there and the merge's reference still describes what the card held at flight start.
        if let Some(mapped) = &self.mapped_card
            && self.card.is_some()
        {
            self.pre_state.fill_from_title(from as *const u8, from - start, to - from);
            // SAFETY: inside the mapping (the copy's `len` bytes) and title memory is read
            // fault-safe by copy_mapped.
            unsafe { crate::host::copy_mapped(mapped.data.add(from - start), from as *const u8, to - from, false) };
            read_site(READ_SITE_COPY, to - from);
            self.changed(from - start, to - start);
            return to - from;
        }
        if self.title_sends() {
            // A copy whose sends read title memory: the refresh notes what must go up, and takes
            // the title's bytes into the reference here, on the title's thread - the sends
            // themselves do not fill it under the holder's lock (design section 71). The sparse
            // holder fills the pieces it has; the rare dense fallback refreshes its whole copy, as
            // the mirrors did before stage S4.2.
            //
            // The race witness around the refresh: the piece's generation before, the bytes, the
            // generation after (counted when another writer stamped the piece meanwhile), and then
            // the refresh's own stamp - so the witness never counts the refresh's own write
            // (VICTORY_SPARSE_RACE_CHECK, [`SPARSE_RACE`] 2 and [`W_REFRESH`]).
            let race = sparse_race_check();
            let race_before = if race { self.pre_state.stamp_of(from - start) } else { None };
            self.pre_state.fill_from_title(from as *const u8, from - start, to - from);
            if race {
                let after = self.pre_state.stamp_of(from - start);
                if after != race_before {
                    race_seen(RACE_GEN_CHANGED_REFRESH, self, from - start, to - from, race_before, after, "refresh");
                }
                self.pre_state.stamp(from - start, to - from, W_REFRESH);
            }
            self.changed(from - start, to - start);
            self.card_changed(from - start, to - start);
            return to - from;
        }
        // SAFETY: inside the mapping (`from` and `to` are within the buffer).
        let at = unsafe { self.cpu_side().add(from - start) };
        if self.card.is_some() && from < to && crate::host::upcheck::on() {
            for_pieces_of(from - start, to - start, |a, b| {
                let was = self.card_held(a, b - a);
                // SAFETY: inside the mapping, as above.
                crate::host::copy_mapped(unsafe { self.cpu_side().add(a) }, (start + a) as *const u8, b - a, false);
                read_site(if self.card.is_some() { READ_SITE_COPY } else { READ_SITE_COPY_MEMORY }, b - a);
                crate::host::upcheck::note(self.id, a, &was, &self.card_held(a, b - a));
            });
        } else {
            crate::host::copy_mapped(at, from as *const u8, to - from, false);
            read_site(if self.card.is_some() { READ_SITE_COPY } else { READ_SITE_COPY_MEMORY }, to - from);
        }
        // After the bytes are in: a snapshot taken meanwhile is not current.
        self.changed(from - start, to - start);
        self.card_changed(from - start, to - start);
        to - from
    }

    /// Whether shaders read and write this copy in the card's own memory
    /// ([`cards`]).
    pub(crate) fn carded(&self) -> bool {
        self.card.is_some()
    }

    /// Whether this is a by-address arena's one host-visible buffer (`VICTORY_ARENA_ONE`): its
    /// CPU side is the mapping of the buffer the shaders use, so it is not refreshed from title
    /// memory and has no send path (its start is not a title address).
    pub(crate) fn one_buffer_arena(&self) -> bool {
        self.arena_one != Arena::No
    }

    /// Shaders store in it what is not declared ([`by_address`], the two-sided by-address arena
    /// control path): marks the copy's source class for a later buffer copy at its place
    /// (`host::place::owned`). History: the dwords-only send this also changed is unreachable in
    /// the shipping title-send path (`Shadow::take` returns through its title branch first); the
    /// `VICTORY_BVH_SIZE_COPY` control is its only live reader.
    pub(crate) fn keep_stores(&self) {
        self.changes_only.store(true, Ordering::Relaxed);
    }

    /// Whether shaders store in it by address what is not declared
    /// ([`Shadow::keep_stores`], a window by address): the source-classification input of
    /// `host::place::owned` under `VICTORY_BVH_SIZE_COPY` (see [`Shadow::keep_stores`]).
    pub(crate) fn stores_kept(&self) -> bool {
        self.changes_only.load(Ordering::Relaxed)
    }

    /// Offsets `[from, to)` go up again whole, as the CPU's side has them.
    pub(crate) fn resend(&self, from: usize, to: usize) {
        self.card_changed(from, to);
    }

    /// The CPU side's bytes at offsets `[from, to)` changed: they go to the
    /// card's side before the next submission.
    fn card_changed(&self, from: usize, to: usize) {
        self.card_changed_runs(std::iter::once((from, to)));
    }

    /// [`Shadow::card_changed`] of each of `runs`.
    fn card_changed_runs(&self, runs: impl Iterator<Item = (usize, usize)>) {
        let Some(card) = &self.card else {
            return;
        };
        // The Mapped class has no send list: its refresh wrote the card side (the mapping) itself.
        if self.mapped_card.is_some() {
            return;
        }
        let mut runs = runs.filter(|r| r.0 < r.1).peekable();
        if runs.peek().is_none() {
            return;
        }
        let mut dirty = card.dirty.lock().unwrap_or_else(|e| e.into_inner());
        push_dirty_runs(&mut dirty, runs);
        // (Under the lock: what takes the list sees it or finds it set.)
        if !card.touched.swap(true, Ordering::AcqRel)
            && let Some(me) = card.me.get()
        {
            TOUCHED.lock().unwrap_or_else(|e| e.into_inner()).push(me.clone());
        }
    }

    /// Whether shaders were ever declared to write it.
    pub(crate) fn written(&self) -> bool {
        self.written.load(Ordering::Relaxed)
    }

    /// `bytes` were put into title memory at `address`, and the submission
    /// being prepared copies the same to the copy at that copy's place in its
    /// list: the reference (the CPU's side of a copy in the card's memory, the
    /// snapshot) takes them and nothing is sent. What the card makes of them
    /// is then what differs from them when the submission has run. The range
    /// is declared written by it, and its sends are taken.
    pub(crate) fn placed_copy(&self, address: usize, bytes: &[u8]) {
        let (from, to) = self.inside(address, bytes.len());
        if from >= to || self.place.is_some() {
            return;
        }
        let bytes = &bytes[self.start as usize + from - address..][..to - from];
        if self.card.is_some() && self.pre_state.is_none() {
            // The copy has no pre-state yet and no declared writes this submission (a copy with
            // them was promoted at the card work): the bytes of a buffer copy at its place still
            // need a reference for the compare. Promote it now, before the lock.
            if !self.promote(&[(address + from, address + to)]) {
                crate::host::fail(format_args!(
                    "the pre-state of a copy in the card's memory could not be made for a buffer copy at its place"
                ));
            }
        }
        let _merging = self.merging.write().unwrap_or_else(|e| e.into_inner());
        if self.card.is_some() {
            // The race witness around the placed bytes: the declaration side's slot. The write
            // holds the `merging` lock, which keeps the landings and merges under writes out, but a
            // declaration fill ([`Shadow::ensure_declared`]) and a card merge (no `merging` lock)
            // can write the same piece: the generation before and after says whether one did
            // (VICTORY_SPARSE_RACE_CHECK, [`SPARSE_RACE`] 0).
            let race = sparse_race_check();
            let race_before = if race { self.pre_state.stamp_of(from) } else { None };
            // SAFETY: inside the mapping of the CPU's side, in a range no
            // refresh writes; the lock keeps the landing out.
            if !self.pre_state.write(from, bytes) {
                note_pre_state_miss(self, from, to - from, "placed_copy");
            }
            if race {
                let after = self.pre_state.stamp_of(from);
                if after != race_before {
                    race_seen(RACE_GEN_CHANGED_DECL, self, from, bytes.len(), race_before, after, "placed-copy");
                }
                self.pre_state.stamp(from, bytes.len(), W_WRITE);
            }
        } else if let Some(snapshot) = self.before.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            // SAFETY: the snapshot's allocation holds the copy's length.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), snapshot.as_mut_ptr().add(from), bytes.len()) };
        }
        self.changed(from, to);
    }

    /// A shader write to this copy is declared for the first time, and the copy in the card's
    /// memory has no pre-state yet: make it. Stage S4.2: the holder is the sparse 64 KiB pieces of
    /// the declared write ranges, filled from title memory - the bytes the send that follows puts
    /// on the card, so the merge compares the card's fetched bytes against the state the card held
    /// when the flight started. The rare copy whose pieces cannot be made (arena full, temp file
    /// refused, no commit) takes the **lazy dense stock fallback** instead - allocated here, at
    /// this moment, never eagerly with the copy (design section 155, the H4 rule) - counted as
    /// "fell back whole" in the pre-state line. A copy that cannot even get that fails this path,
    /// as before.
    ///
    /// Whether the copy has its pre-state now; false when no holder could be made.
    pub(crate) fn promote(&self, declared: &[(usize, usize)]) -> bool {
        let Some(card) = &self.card else {
            return true;
        };
        if !self.pre_state.is_none() {
            return true;
        }
        // Serialized with the merges and landings that read this copy's reference: two of the
        // title's submitting threads may declare the copy's first write at the same time, and the
        // second must find the holder the first made - not make a second one, free the first with
        // its storage slot, and leave the published pointer to freed bytes.
        let _merging = self.merging.write().unwrap_or_else(|e| e.into_inner());
        if !self.pre_state.is_none() {
            return true;
        }
        let size = card.size;
        if pre_state_sparse() && self.pre_state.install_sparse(self.start) {
            if self.ensure_declared(declared, true) {
                self.note_promotion(size);
                tracing::debug!(
                    copy = self.id,
                    bytes = size,
                    "a copy with no CPU side was given a sparse pre-state at its first declared shader write"
                );
                return true;
            }
            // The pieces could not be made: the lazy dense stock fallback (H4), allocated now and
            // not a moment earlier. `demote_to_dense` gives the partial pieces back and publishes
            // the dense bytes as the reference.
            tracing::warn!(
                copy = self.id,
                bytes = size,
                "the sparse pre-state's pieces were refused: the lazy dense fallback instead"
            );
            if self.dense_fallback(size) {
                self.note_promotion(size);
                return true;
            }
            // Neither holder could be made: the copy keeps no pre-state and the caller fails.
            return false;
        }
        // `VICTORY_PRE_STATE=full|dense|0` names the dense fallback explicitly (a review arm; the
        // shipping shape is sparse). It is the same lazy allocation, at the first declaration.
        if self.dense_fallback(size) {
            self.note_promotion(size);
            return true;
        }
        false
    }

    /// Moves a copy out of the no-pre-state figures: it has its holder now (the sparse pieces or the
    /// lazy dense fallback). Called once, after the holder is in place, so a promotion that fails
    /// leaves the copy's drop to count it as never promoted.
    fn note_promotion(&self, size: u64) {
        PRE_STATE_NONE_BYTES.fetch_sub(size, Ordering::Relaxed);
        PRE_STATE_NONE_COPIES.fetch_sub(1, Ordering::Relaxed);
        PROMOTIONS.fetch_add(1, Ordering::Relaxed);
        PROMOTED_BYTES.fetch_add(size, Ordering::Relaxed);
    }

    /// The lazy dense stock fallback (H4, design section 155): the copy's whole bytes in a dense
    /// CPU side, allocated **now** - at its first declared shader write, never eagerly with the
    /// copy - because its sparse pieces could not be made (or because the dense holder was asked
    /// for explicitly). Filled from title memory and kept as the merge's reference. Counted in the
    /// pre-state line as "fell back whole". False when even this allocation is refused.
    fn dense_fallback(&self, size: u64) -> bool {
        let Some(card) = &self.card else {
            return true;
        };
        let Some((dense_side, data)) = dense_fallback_allocate(size) else {
            return false;
        };
        let start = self.start as usize;
        let len = self.len as usize;
        // SAFETY: the CPU side maps `size` bytes and the copy's `len` are inside it; title memory's
        // pages are read fault-safe, as the refresh reads them.
        crate::host::copy_mapped(unsafe { data.add(0) }, start as *const u8, len, false);
        self.pre_state.demote_to_dense(data);
        let _ = card.dense_side.set(dense_side);
        PRE_STATE_FALLBACK[0].fetch_add(1, Ordering::Relaxed);
        PRE_STATE_FALLBACK[1].fetch_add(size, Ordering::Relaxed);
        tracing::warn!(
            copy = self.id,
            bytes = size,
            "a copy's pre-state fell back whole to a dense CPU side: the sparse holder was refused, or asked not to be used"
        );
        true
    }

    /// Makes the copy's reference for its declared shader writes: the first call installs the
    /// holder (the sparse pieces, or the lazy dense fallback under `VICTORY_PRE_STATE=full`), and
    /// every call ensures the pieces the declared title ranges cover.
    pub(crate) fn declare_pre_state(&self, declared: &[(usize, usize)]) -> bool {
        if self.card.is_none() {
            return true;
        }
        if self.pre_state.is_none() && !self.promote(declared) {
            return false;
        }
        self.ensure_declared(declared, false)
    }

    /// The sparse holder's pieces that the declared title ranges cover: a piece the holder does not
    /// have is made and filled from title memory (the card has received nothing for it yet); a piece
    /// it **already has is left as it is** (design section 148).
    ///
    /// The piece a range already had is the merge reference of the flight that declared that range
    /// last, and a declaration for a new flight may arrive while that one is still in the air - also
    /// when the new declaration repeats the very same range (`ranges_held_before` reads the relay's
    /// per-range flight counts for that; `pending` alone dedups the range and would hide the earlier
    /// flight). Filling it from title memory would replace the card's pre-state for the flight in the
    /// air with the title's bytes; the dense holder has no such refill and its refresh leaves the
    /// ranges of flights in the air alone (`Shadow::update_ranges`). The title's bytes reach the card
    /// through the refresh's send, which reads title memory itself, and the refresh fills the pieces
    /// of the free ranges it saw.
    ///
    /// `locked`: the caller holds this copy's `merging` write lock already ([`Shadow::promote`]):
    /// the lock is this thread's, so the try_write probe below does not take it for another
    /// thread's.
    fn ensure_declared(&self, declared: &[(usize, usize)], locked: bool) -> bool {
        if !self.pre_state.is_sparse() {
            return true;
        }
        // This fill writes the sparse holder's pieces outside `merging`; mark it so that a merge
        // running meanwhile says so ([`SPARSE_ECHO`]'s merge-during-declaration figure), and probe
        // whether another thread holds that lock now - a landing as its reader, or a merge under
        // writes as its writer: a fill that overlaps one is the unsynchronized pair design section
        // 150 is about. Neither probe changes what the fill or the merge does, and the guard drops
        // on every return.
        let _declaring = Declaring::begin();
        if !locked && !declared.is_empty() && matches!(self.merging.try_write(), Err(std::sync::TryLockError::WouldBlock)) {
            SPARSE_ECHO[0].fetch_add(1, Ordering::Relaxed);
        }
        let (start, end) = (self.start as usize, (self.start + self.len) as usize);
        let check = sparse_decl_check();
        // The sparse race witness (VICTORY_SPARSE_RACE_CHECK). This fill is the holder's writer that
        // takes no `merging` lock: a merge writing a piece of this copy meanwhile is counted by
        // [`Shadow::ref_writing`], and the fill's own per-piece stamps are read below. `began_seq` is
        // the sequence before this fill, so a `W_DECL` stamp above it is a newer declaration's.
        let race = sparse_race_check();
        let began_seq = if race { GEN_SEQ.load(Ordering::Relaxed) } else { 0 };
        if race && !declared.is_empty() && self.ref_writing.load(Ordering::Relaxed) != 0 {
            let sample = declared.iter().map(|&(a, b)| (a.max(start), b.min(end))).find(|&(a, b)| a < b);
            let (sample_at, sample_len) = sample.map_or((0, 0), |(a, b)| (a - start, b - a));
            race_seen(RACE_FILL_UNDER_CARD_MERGE, self, sample_at, sample_len, None, None, "declare-under-merge");
        }
        // The ranges of this copy an **earlier** flight has declared and not landed: the pieces
        // there are that flight's merge reference and must not be refilled (design sections 148 and
        // 150). The relay's per-range counts are the authority - a range this submission declares
        // again is counted twice there while pending holds it once - and pending minus this
        // declaration covers what the counts missed.
        let scan_started = std::time::Instant::now();
        let pending: Vec<(usize, usize)> = if self.has_pending.load(Ordering::Acquire) {
            self.pending.lock().unwrap_or_else(|e| e.into_inner()).clone()
        } else {
            Vec::new()
        };
        let flights: Vec<((usize, usize), (u32, u64))> = if relay() {
            self.flights.lock().unwrap_or_else(|e| e.into_inner()).0.iter().map(|(&range, &count)| (range, count)).collect()
        } else {
            Vec::new()
        };
        let earlier = ranges_held_before(PREPARED.load(Ordering::Relaxed), flights, &pending, declared);
        // The part of a declaration that finds what an earlier flight holds (not the fill).
        crate::host::prep_who_add(7, scan_started.elapsed().as_nanos() as u64);
        if check {
            DECL_CHECK[0].fetch_add(1, Ordering::Relaxed);
        }
        thread_local! {
            /// A piece's title-memory bytes, for the declaration check's comparison.
            static TITLE_BYTES: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        for &(a, b) in declared {
            let (from, to) = (a.max(start), b.min(end));
            if from >= to {
                continue;
            }
            let (at, n) = (from - start, to - from);
            if check && pending.iter().any(|&(pa, pb)| pa < to && from < pb) {
                DECL_CHECK[5].fetch_add(1, Ordering::Relaxed);
            }
            for index in pieces_of(start, at, at + n) {
                let (lo, hi) = piece_at(start, self.len as usize, index);
                let had = self.pre_state.has_bytes(lo);
                if !self.pre_state.ensure(lo, hi - lo) {
                    return false;
                }
                let in_earlier = earlier.iter().any(|&(ea, eb)| ea < start + hi && start + lo < eb);
                // The witness's stamp, read after the piece exists and before this fill's write. A
                // `W_DECL` stamp with a sequence above this fill's start is a newer declaration's
                // fill of the same piece, which the write below would replace.
                let before_gen = if race { self.pre_state.stamp_of(lo) } else { None };
                if had {
                    if check {
                        DECL_CHECK[1].fetch_add(1, Ordering::Relaxed);
                        if in_earlier {
                            DECL_CHECK[2].fetch_add(1, Ordering::Relaxed);
                            let Some(ptr) = self.pre_state.ptr(lo) else {
                                return false;
                            };
                            TITLE_BYTES.with_borrow_mut(|title| {
                                title.resize(hi - lo, 0);
                                // (A page of title memory that is not there is left out, as the
                                // refresh reads such pages as zeros and the compare never sees them.)
                                if !crate::host::read_into((start + lo) as *const u8, title) {
                                    return;
                                }
                                // SAFETY: the piece's mapping is `hi - lo` bytes (the holder has
                                // the piece), and the comparison writes neither side.
                                let piece = unsafe { std::slice::from_raw_parts(ptr.cast_const(), hi - lo) };
                                let differed = piece.iter().zip(title.iter()).filter(|(a, b)| a != b).count();
                                if differed > 0 {
                                    DECL_CHECK[3].fetch_add(1, Ordering::Relaxed);
                                    DECL_CHECK[4].fetch_add(differed as u64, Ordering::Relaxed);
                                }
                            });
                        }
                    }
                    // A piece in an earlier flight's range is that flight's merge reference: it is
                    // left alone. Every other piece is filled from title memory as before - the send
                    // that follows puts title memory's bytes on the card, and the reference must be
                    // what the card receives. (VICTORY_SPARSE_DECL_REFILL=1 is the pre-fix control
                    // arm and refills even those.)
                    if in_earlier && !sparse_decl_refill() {
                        continue;
                    }
                }
                if race
                    && let Some(generation) = before_gen
                    && gen_writer(generation) == W_DECL
                    && gen_seq(generation) > began_seq
                {
                    race_seen(RACE_DECL_FILL_AFTER_NEW_DECL, self, lo, hi - lo, Some(generation), None, "declare-after-declare");
                }
                let Some(ptr) = self.pre_state.ptr(lo) else {
                    return false;
                };
                // SAFETY: the piece's mapping is `hi - lo` bytes, and title memory is read
                // fault-safe; the copy's lines are inside its buffer.
                crate::host::copy_mapped(ptr, (start + lo) as *const u8, hi - lo, false);
                // The Mapped class has no send: the card side (the mapping) must receive the same
                // bytes the reference just took, or the first flight's compare would find the card
                // side differing from the reference by the title's own bytes.
                if let Some(mapped) = &self.mapped_card {
                    // SAFETY: inside the mapping (piece offsets of the copy) and title memory is read
                    // fault-safe by copy_mapped.
                    // SAFETY: as above: inside the mapping, and title memory read fault-safe.
                    unsafe { crate::host::copy_mapped(mapped.data.add(lo), (start + lo) as *const u8, hi - lo, false) };
                }
                if race {
                    let after_gen = self.pre_state.stamp_of(lo);
                    if after_gen != before_gen {
                        race_seen(RACE_GEN_CHANGED_DECL, self, lo, hi - lo, before_gen, after_gen, "declare");
                    }
                    // A fill into a range a flight in the air holds, that `ranges_held_before`
                    // named no earlier flight for: the fill this witness exists for.
                    if pending.iter().any(|&(pa, pb)| pa < start + hi && start + lo < pb) && !in_earlier {
                        race_seen(RACE_FILL_INTO_PENDING_RANGE, self, lo, hi - lo, before_gen, after_gen, "declare-into-pending");
                    }
                    self.pre_state.stamp(lo, hi - lo, W_DECL);
                }
            }
        }
        true
    }

    /// The copy-only placement the send bridge reads this copy's dirty runs from
    /// (`VICTORY_SEND_DIRECT`): made at the first send for a copy whose title memory is openable
    /// whole, kept while the copy lives, dropped when the title frees the memory. `None` leaves the
    /// send on the checked CPU read.
    pub(crate) fn send_direct_source(self: &Arc<Self>) -> Option<std::sync::Arc<crate::inplace::SendSource>> {
        if !crate::inplace::send_direct_on() || !self.title_sends() {
            return None;
        }
        let mut slot = self.send_source.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(source) = slot.as_ref() {
            if source.dead.load(Ordering::Relaxed) {
                *slot = None;
                return None;
            }
            return Some(source.clone());
        }
        let (start, len) = self.span();
        let source = crate::inplace::send_source(start, len)?;
        crate::inplace::register_send_source(self);
        *slot = Some(source.clone());
        Some(source)
    }

    /// Drops the copy's send source (the title memory under it is gone): the heap closes here. The
    /// caller has settled the flights. Returns whether there was one.
    pub(crate) fn drop_send_source(&self) -> bool {
        self.send_source.lock().unwrap_or_else(|e| e.into_inner()).take().is_some()
    }

    /// Marks the copy's send source dead (the title memory is being remapped): the next take drops
    /// it, and no send reads it meanwhile.
    pub(crate) fn invalidate_send_source(&self) {
        if let Some(source) = self.send_source.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            source.dead.store(true, Ordering::Relaxed);
        }
    }

    /// Whether this copy's sends read title memory: every copy in the card's memory but the
    /// two-sided by-address arena's (`VICTORY_ARENA_ONE=0`), whose bytes are its own CPU side's, not
    /// title memory's. Stage S4.2: the title-memory send was measured at 459-597 ms of preparing a
    /// frame against 76-161 ms for the old mirror sends only while the dense side was kept current
    /// (design section 56); with the sparse holder the send reads title memory and the refresh fills
    /// the reference, which is the shipping path.
    pub(crate) fn title_sends(&self) -> bool {
        self.card.as_ref().is_some_and(|c| c.arena == Arena::No)
    }

    /// The copy's CPU side as a whole-copy mapping: a one-sided copy's own buffer bytes. **Null for
    /// every copy in the card's memory** (stage S4.2): what the merge compares against is the
    /// pre-state, reached through [`PreState`]; the two-sided by-address arena's own CPU side is
    /// internal to its refresh/send machinery and is not a "CPU side" of a carded copy in this
    /// sense ([`Shadow::cpu_side`] has it).
    pub(crate) fn data(&self) -> *mut u8 {
        if self.card.is_some() {
            return std::ptr::null_mut();
        }
        self.pre_state.base()
    }

    /// The dense CPU side where the copy's own refresh and send machinery write it: a one-sided
    /// copy's buffer mapping, the two-sided by-address arena's CPU side, and the pre-state's dense
    /// fallback for a promoted copy. Not for a carded copy's sends or merges: those read the
    /// pre-state ([`Shadow::data`] is deliberately null for every copy in the card's memory).
    fn cpu_side(&self) -> *mut u8 {
        self.pre_state.base()
    }

    /// Whether this copy in the card's memory has no pre-state yet (its sends read title memory).
    pub(crate) fn has_no_pre_state(&self) -> bool {
        self.card.is_some() && self.pre_state.is_none()
    }

    /// Of a copy in the card's memory: where its own CPU side is, for the two-sided by-address
    /// arena's send path (a title-address copy's sends read title memory: null).
    pub(crate) fn card_data(&self) -> *const u8 {
        if self.title_sends() {
            return std::ptr::null();
        }
        self.pre_state.base()
    }

    /// Diagnostics: of a copy in the card's memory, what its reference holds at offsets
    /// `[at, at + len)` (cut to the copy): the pre-state's pieces or dense fallback. Empty where the
    /// holder has no bytes there.
    pub(crate) fn card_held(&self, at: usize, len: usize) -> Vec<u8> {
        let to = (at + len).min(self.len as usize);
        if self.card.is_none() || at >= to {
            return Vec::new();
        }
        self.pre_state.bytes(at, to - at).map_or_else(Vec::new, <[u8]>::to_vec)
    }

    /// Diagnostics (\`VICTORY_INDIRECT_WATCH\`): whether a flight has \`[at, at + len)\` of this copy
    /// declared written and not yet landed - the range a refresh must not read as if it were the
    /// title's (design section 137).
    pub(crate) fn pending_covers(&self, at: usize, len: usize) -> bool {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .copied()
            .any(|(a, b)| a < at + len && b > at)
    }

    /// Diagnostics: the offsets whose bytes have not gone to the card's side
    /// yet.
    pub(crate) fn card_dirty_now(&self) -> Vec<(usize, usize)> {
        self.card.as_ref().map_or_else(Vec::new, |c| c.dirty.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    /// Of a copy in the card's memory: the dense CPU side's resource when the copy has one (only
    /// the lazy dense fallback can be shared; its mapping is the pre-state's bytes), the card side's
    /// bytes from before if made yet, and their size.
    pub(crate) fn card_sides(&self) -> Option<(Option<&ID3D12Resource>, Option<&ID3D12Resource>, u64)> {
        let card = self.card.as_ref()?;
        let before = card.before.get().map(|(b, _)| b);
        Some((card.dense_side.get().and_then(|cpu| cpu.shared()), before, card.size))
    }

    /// The sparse holder's existing piece spans (copy offsets), for the up-copy check's sparse
    /// adapter (design section 78); None for a copy without a sparse holder.
    pub(crate) fn sparse_pieces(&self) -> Option<Vec<(usize, usize)>> {
        self.pre_state.sparse_pieces()
    }

    /// The CPU side's bytes at copy offsets `[at, at + n)` of the pre-state, when the holder keeps
    /// them (the sparse pieces, or the dense fallback) - the up-copy check's sparse adapter reads the
    /// pieces through this (design section 78).
    pub(crate) fn pre_state_bytes(&self, at: usize, n: usize) -> Option<&[u8]> {
        self.pre_state.bytes(at, n)
    }

    /// Lock-free check for whether this card copy has its hash-comparison
    /// `before` buffer created.
    #[inline]
    pub(crate) fn card_has_before(&self) -> bool {
        self.card.as_ref().is_some_and(|c| c.before.get().is_some())
    }

    /// Lock-free cached GPU virtual address of this card copy's `before`
    /// hash buffer, if created.
    #[inline]
    pub(crate) fn card_before_gpu(&self) -> Option<u64> {
        self.card.as_ref()?.before.get().map(|&(_, gpu)| gpu)
    }

    /// Shader writes are declared for a copy in the card's memory: makes
    /// its "before" twin with `make` (bytes to buffer) if it has none.
    /// Whether one was made now: the caller fills it, whole, from the
    /// card's side before the submission's lists run. Without one (no
    /// memory) every piece of a declared range is fetched.
    pub(crate) fn card_make_before(&self, make: impl FnOnce(u64) -> Option<ID3D12Resource>) -> bool {
        let Some(card) = &self.card else {
            return false;
        };
        if card.before.get().is_some() {
            return false;
        }
        // Defensive double-check lock (the sole current caller already holds `CARD_WORK`;
        // does not add reader-side ordering beyond `OnceLock`'s acquire/release).
        let _lock = card.before_lock.lock().unwrap_or_else(|e| e.into_inner());
        if card.before.get().is_some() {
            return false;
        }
        let Some(buf) = make(card.size) else {
            return false;
        };
        // SAFETY: `buf` is a live D3D12 buffer created by `make`.
        let gpu = unsafe { buf.GetGPUVirtualAddress() };
        let set = card.before.set((buf, gpu));
        debug_assert!(set.is_ok());
        CARD_BYTES[1].fetch_add(card_hash_bytes(card.size), Ordering::Relaxed);
        true
    }

    /// The declared range `[address, end)` as the compare on the card
    /// takes it; `None` if none of it lies in the copy.
    pub(crate) fn card_span(&self, address: usize, end: usize) -> Option<CardSpan> {
        let (from, to) = self.inside(address, end.saturating_sub(address));
        (from < to).then(|| card_span_of(self.start as usize, from, to))
    }

    /// The pieces that hold offsets `[from, to)` of the copy (cut to it),
    /// as the card's hashing takes them.
    pub(crate) fn card_run(&self, from: usize, to: usize) -> CardSpan {
        let to = to.min(self.len as usize);
        card_span_of(self.start as usize, from.min(to.saturating_sub(1)), to)
    }

    /// Pieces of `ranges` as sorted disjoint runs.
    pub(crate) fn card_piece_runs(&self, ranges: &[(usize, usize)]) -> Vec<CardSpan> {
        card_piece_runs_of(self.start as usize, self.len as usize, ranges)
    }

    /// The offsets of piece `i` of `span` that lie in the span.
    pub(crate) fn card_piece(&self, span: &CardSpan, i: u32) -> (usize, usize) {
        card_piece_of(self.start as usize, self.len as usize, span, i)
    }

    /// The piece that holds offset `at`.
    pub(crate) fn card_piece_of(&self, at: usize) -> u32 {
        self.pieces(at, at + 1).start as u32
    }

    /// The offsets the compare on the card hashes of a piece: what lies of
    /// it in the card's buffer (which may be longer than the copy), widened
    /// to 16 bytes.
    pub(crate) fn card_hashed(&self, piece: u32) -> (usize, usize) {
        let size = self.card_hash_size() as usize;
        card_hashed_of(self.start as usize, size, piece as usize)
    }

    /// The bytes of the copy the card's hashes cover: the title buffer's own,
    /// rounded up to the hash's 16-byte step. The card's buffer is the title
    /// buffer rounded up to 64 KiB, of which a title buffer of 288 bytes can
    /// give nothing back but those (after fxceless c36971b2).
    /// `VICTORY_CARD_HASH_LEN=0`: the whole buffer.
    pub(crate) fn card_hash_size(&self) -> u64 {
        static OWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let size = self.card.as_ref().map_or(self.len, |c| c.size);
        if *OWN.get_or_init(|| std::env::var_os("VICTORY_CARD_HASH_LEN").is_none_or(|v| v != "0")) {
            self.len.next_multiple_of(16).min(size)
        } else {
            size
        }
    }

    /// The walls trace (`crate::host::walls_trace`): a piece of `fetched`
    /// bytes of this copy came back from the card and `written` of them
    /// went into title memory. Summed per buffer and logged once a frame:
    /// which shader-written buffers the title's CPU could see fresh in
    /// that frame, and how much of each changed.
    pub(crate) fn walls_merged(&self, fetched: usize, written: usize) {
        if !crate::host::walls_trace() {
            return;
        }
        static SEEN: Mutex<(u64, BTreeMap<u64, (u64, u32, u64, u64)>)> = Mutex::new((0, BTreeMap::new()));
        let frame = crate::frame::current();
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        if seen.0 != frame {
            let buffers: Vec<String> = seen
                .1
                .iter()
                .map(|(at, v)| format!("{at:#x}+{:#x}: {} pieces, {} fetched, {} written", v.0, v.1, v.2, v.3))
                .take(32)
                .collect();
            if !buffers.is_empty() {
                tracing::info!(
                    frame = seen.0,
                    count = seen.1.len(),
                    buffers = ?buffers,
                    "walls trace: shader-written card buffers merged into title memory in this frame"
                );
            }
            seen.1.clear();
            seen.0 = frame;
        }
        let entry = seen.1.entry(self.start).or_insert((self.len, 0, 0, 0));
        entry.1 += 1;
        entry.2 += fetched as u64;
        entry.3 += written as u64;
    }

    /// After a submission, for a copy in the card's memory: `gpu` is what
    /// the card's side holds at offset `at` on, in a piece the compare
    /// found differing. The bytes shaders wrote (those that differ from the
    /// CPU's side, which is what the card's side held when they started)
    /// go into title memory, from the first to the last of them, as
    /// [`Shadow::copy_back`] puts them; the CPU's side takes the result and
    /// sends it up before the next submission. `title` is scratch memory.
    /// Returns the bytes written to title memory.
    pub(crate) fn card_merge(&self, at: usize, gpu: &[u8], title: &mut Vec<u8>) -> usize {
        let start = self.start as usize;
        if self.card.is_none() || at + gpu.len() > self.len as usize {
            return 0;
        }
        // A declaration fill on another thread writes the sparse holder's piece outside the copy's
        // `merging` lock: this merge is the reader that can overlap it, and the count says whether
        // it happens in a run ([`SPARSE_ECHO`]'s merge-during-declaration figure). This merge takes
        // no `merging` lock itself, which is why a declaration fill under it is counted by
        // [`Shadow::ref_writing`] too ([`SPARSE_RACE`] 4).
        let race = sparse_race_check();
        let watch = RaceWatch::new(self, RACE_GEN_CHANGED_MERGE, at, gpu.len(), "card_merge");
        let _ref_writing = race.then(|| RefWriting::begin(&self.ref_writing));
        // The fetched piece's range in the copy, before `at`/`gpu` are cut below to the bytes that
        // differ: the race witness's stamp is the piece's.
        let (piece_at, piece_len) = (at, gpu.len());
        if self.pre_state.is_sparse() && DECLARING.load(Ordering::Relaxed) != 0 {
            SPARSE_ECHO[1].fetch_add(1, Ordering::Relaxed);
        }
        // The reference for the fetched piece: a dense holder's slice there, or the sparse
        // holder's piece. A piece without a reference is never taken (see PRE_STATE_MISSES).
        let Some(old) = self.pre_state.bytes_mut(at, gpu.len()) else {
            // The witness's stamp, read before the lookup, said a piece was there: it was freed
            // under the merge (`demote_to_dense`, or the copy going).
            if watch.before().is_some() {
                race_seen(RACE_PIECE_GONE, self, piece_at, piece_len, watch.before(), None, "card_merge");
            }
            watch.disarm();
            note_pre_state_miss(self, at, gpu.len(), "card_merge");
            return 0;
        };
        let Some(first) = first_difference(gpu, old) else {
            return 0;
        };
        #[cfg(feature = "diagnostics")]
        crate::copystat::add(crate::copystat::C::BackDiffer, 1);
        let last = last_difference(gpu, old).unwrap_or(first);
        let (at, n) = (at + first, last + 1 - first);
        let (gpu, old) = (&gpu[first..=last], &mut old[first..=last]);
        title.clear();
        title.resize(n, 0);
        let mut written = 0;
        read_site(READ_SITE_CARD_MERGE, n);
        if crate::host::read_into((start + at) as *const u8, title) {
            // The stretch as read: what the card did not change is the
            // title's, and may have been written again since.
            // As in `copy_back`: the card's byte where it is not what it
            // was before the submission, else the title's.
            let mut differs = 0u8;
            let was = title.clone();
            for ((t, g), o) in title.iter_mut().zip(gpu).zip(old.iter_mut()) {
                let wrote = if *g != *o { 0xffu8 } else { 0 };
                let merged = (*t & !wrote) | (*g & wrote);
                differs |= merged ^ *t;
                *t = merged;
                *o = merged;
            }
            if differs != 0 {
                written = put_changed(start + at, &was, title);
                if written > 0 {
                    self.check_gpu_ro_merge(start + at, n, "card_merge");
                }
            }
        } else {
            // Title memory is not mapped there: the copy keeps what the
            // card wrote, as before.
            old.copy_from_slice(gpu);
        }
        // The race witness: the stamp after the merge, the stamp of the merge's own write, and the
        // per-copy count a declaration fill reads (VICTORY_SPARSE_RACE_CHECK).
        watch.finish();
        if race {
            self.pre_state.stamp(piece_at, piece_len, W_CARD_MERGE);
        }
        // The card's side and its "before" take the result.
        self.card_changed(at, at + n);
        written
    }

    /// [`relay`], for a copy in the card's memory: `gpu` is what the
    /// card's side held at offset `at` on when a fetch sent after send
    /// `fetched_after` (`crate::host`'s order of the queue) ran, in a piece
    /// the compare found differing. The bytes that differ from the CPU's
    /// side are what shaders wrote; they go into title memory, from the
    /// first to the last of them, and into the CPU's side. Nothing is sent
    /// up afterwards (the card holds these bytes or newer ones: sending
    /// them up could undo a later flight's write), and the title's other
    /// bytes are left to the refresh.
    ///
    /// Left out: bytes of the CPU's side that hold title bytes the card
    /// had not received when the fetch ran, those still to go up and those
    /// that went up with a later send. There the card's side is the older
    /// one, and taking it for a shader's write would put it over what the
    /// title wrote. Under the CPU side's lock (the snapshot's, which such
    /// a copy has no other use for), as [`Shadow::merge_under_writes`].
    /// `title` is scratch memory. Returns the bytes written to title
    /// memory.
    pub(crate) fn card_merge_relay(&self, at: usize, gpu: &[u8], fetched_after: u64, title: &mut Vec<u8>) -> usize {
        let start = self.start as usize;
        let Some(card) = &self.card else {
            return 0;
        };
        if at + gpu.len() > self.len as usize {
            return 0;
        }
        // As [`Shadow::card_merge`]: a declaration fill for the sparse holder can run while this
        // merge reads its piece ([`SPARSE_ECHO`]'s merge-during-declaration figure). This merge's
        // only lock is the copy's `before`, not `merging`: a declaration fill is kept out of the
        // bytes it compares by neither ([`SPARSE_RACE`] 1 and 4).
        let race = sparse_race_check();
        let watch = RaceWatch::new(self, RACE_GEN_CHANGED_MERGE, at, gpu.len(), "card_merge_relay");
        let _ref_writing = race.then(|| RefWriting::begin(&self.ref_writing));
        let (piece_at, piece_len) = (at, gpu.len());
        if self.pre_state.is_sparse() && DECLARING.load(Ordering::Relaxed) != 0 {
            SPARSE_ECHO[1].fetch_add(1, Ordering::Relaxed);
        }
        let _side = self.before.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: inside the mapping (checked above). The offsets are in a
        // range declared and not done with, which no refresh writes; what
        // does write it (the title's bytes put in under shader writes)
        // holds the lock held here.
        let Some(held) = self.pre_state.bytes_mut(at, gpu.len()) else {
            if watch.before().is_some() {
                race_seen(RACE_PIECE_GONE, self, piece_at, piece_len, watch.before(), None, "card_merge_relay");
            }
            watch.disarm();
            note_pre_state_miss(self, at, gpu.len(), "card_merge_relay");
            return 0;
        };
        let Some(first) = first_difference(gpu, held) else {
            return 0;
        };
        #[cfg(feature = "diagnostics")]
        crate::copystat::add(crate::copystat::C::BackDiffer, 1);
        let last = last_difference(gpu, held).unwrap_or(first);
        let (at, n) = (at + first, last + 1 - first);
        let (gpu, held) = (&gpu[first..=last], &mut held[first..=last]);
        let skip: Vec<(usize, usize)> = {
            let dirty = card.dirty.lock().unwrap_or_else(|e| e.into_inner());
            let sent = card.sent.lock().unwrap_or_else(|e| e.into_inner());
            let mut skip: Vec<(usize, usize)> = dirty.iter().copied().filter(|&(a, b)| a < at + n && b > at).collect();
            sent.near(fetched_after, at, at + n, &mut skip);
            skip
        };
        title.clear();
        title.resize(n, 0);
        read_site(READ_SITE_RELAY_MERGE, n);
        let mapped = crate::host::read_into((start + at) as *const u8, title);
        let was = title.clone();
        let mut changed = false;
        for (a, b) in outside(at, at + n, skip) {
            let (a, b) = (a - at, b - at);
            // Title memory that is not mapped: the CPU's side keeps what
            // the card wrote, as before; `title` is scratch then.
            changed |= merge_piece(&gpu[a..b], &mut held[a..b], &mut title[a..b]);
        }
        // The race witness: the stamp after the merge and the merge's own stamp of its write, even
        // when no title byte changed (the piece's bytes were written above).
        watch.finish();
        if race {
            self.pre_state.stamp(piece_at, piece_len, W_RELAY);
        }
        if !mapped || !changed {
            return 0;
        }
        let put = put_changed(start + at, &was, title);
        if put > 0 {
            self.check_gpu_ro_merge(start + at, n, "card_merge_relay");
        }
        put
    }
}

/// For tests: copies with no host buffer behind them.
#[cfg(test)]
impl Shadow {
    /// A copy at `data` of title memory `[start, start + len)` with **no card side**: the
    /// one-sided copies (role N of the phase-4 audit), whose own buffer is the `data` mapping. It is
    /// never let go: there is no buffer to release.
    pub(crate) fn unbacked(start: u64, data: *mut u8, len: u64) -> Arc<Shadow> {
        // SAFETY: an interface pointer nothing calls.
        let none = || unsafe { std::mem::transmute::<usize, ID3D12Resource>(8) };
        let shadow = Arc::new(Shadow::new(none(), data, 0, start, len));
        std::mem::forget(shadow.clone());
        shadow
    }

    /// A carded copy of title memory `[start, start + len)` with the **lazy H4 fallback's** dense
    /// stock side installed: the shape `VICTORY_PRE_STATE=full` and a refused sparse pre-state
    /// produce (stage S4.2; the shipping holder is sparse, see `unbacked_lazy`). `data` is the
    /// caller's dense storage, which must live as long as the copy; the copy's `Shadow::data` stays
    /// null and its reference is reached through the pre-state. Test-only: the runtime path is
    /// `Shadow::dense_fallback`.
    pub(crate) fn unbacked_dense_fallback(start: u64, data: *mut u8, len: u64) -> Arc<Shadow> {
        // SAFETY: an interface pointer nothing calls.
        let none = || unsafe { std::mem::transmute::<usize, ID3D12Resource>(8) };
        let mut shadow = Shadow::new(none(), data, 0, start, len);
        shadow.card = Some(Card {
            dense_side: std::sync::OnceLock::from(CardCpu::Shared(none(), len)),
            before: std::sync::OnceLock::new(),
            before_lock: Mutex::new(()),
            dirty: Mutex::default(),
            sent: Mutex::default(),
            touched: Default::default(),
            me: std::sync::OnceLock::new(),
            size: len.next_multiple_of(PIECE as u64),
            arena: Arena::No,
        });
        let shadow = Arc::new(shadow);
        std::mem::forget(shadow.clone());
        shadow
    }

    /// A carded copy of title memory `[start, start + len)` as `buffer_sides` makes one: no
    /// pre-state yet, so `data` is null and the dense storage is empty until `promote`.
    pub(crate) fn unbacked_lazy(start: u64, len: u64) -> Arc<Shadow> {
        // SAFETY: an interface pointer nothing calls.
        let none = || unsafe { std::mem::transmute::<usize, ID3D12Resource>(8) };
        let mut shadow = Shadow::new(none(), std::ptr::null_mut(), 0, start, len);
        shadow.card = Some(Card {
            dense_side: std::sync::OnceLock::new(),
            before: std::sync::OnceLock::new(),
            before_lock: Mutex::new(()),
            dirty: Mutex::default(),
            sent: Mutex::default(),
            touched: Default::default(),
            me: std::sync::OnceLock::new(),
            size: len.next_multiple_of(PIECE as u64),
            arena: Arena::No,
        });
        // As `buffer_sides` counts a copy with no pre-state yet (a promotion moves the counters on).
        PRE_STATE_NONE_BYTES.fetch_add(shadow.card.as_ref().unwrap().size, Ordering::Relaxed);
        PRE_STATE_NONE_COPIES.fetch_add(1, Ordering::Relaxed);
        let shadow = Arc::new(shadow);
        std::mem::forget(shadow.clone());
        shadow
    }

    /// A test installs the dense holder of a carded copy explicitly, the shape
    /// `VICTORY_PRE_STATE=full` and the lazy H4 fallback produce (the shipping holder is sparse):
    /// `data` is the caller's memory, which must live as long as the copy.
    pub(crate) fn dense_pre_state_for_test(&self, data: *mut u8) {
        assert!(self.card.is_some(), "a carded copy");
        assert!(self.pre_state.is_none(), "one holder at a time");
        self.pre_state.set(data);
    }

    /// What shaders wrote goes into title memory ([`put_changed`]).
    pub(crate) fn put(at: usize, title: &[u8], merged: &[u8]) {
        put_changed(at, title, merged);
    }

    /// The race witness's per-copy merge count ([`Shadow::ref_writing`], [`SPARSE_RACE`] 4): a
    /// test sets it to see a declaration fill counted under a merge without a second thread.
    pub(crate) fn ref_writing_for_test(&self, now: u32) {
        self.ref_writing.store(now, Ordering::Relaxed);
    }

    /// What is to go up to the card, noted as sent with `number`, as
    /// [`card_dirty`] does; notes of sends up to `merged` go.
    pub(crate) fn send_up(&self, number: u64, merged: u64) -> Vec<(usize, usize)> {
        let card = self.card.as_ref().unwrap();
        let mut dirty = card.dirty.lock().unwrap();
        let ranges = std::mem::take(&mut *dirty);
        let mut sent = card.sent.lock().unwrap();
        sent.forget(merged);
        sent.note(number, ranges.clone());
        ranges
    }

    /// What is to go up to the card, taken.
    pub(crate) fn take_dirty(&self) -> Vec<(usize, usize)> {
        std::mem::take(&mut *self.card.as_ref().unwrap().dirty.lock().unwrap())
    }
}

impl Shadow {
    /// [`Shadow::card_merge_relay`] of several pieces, each within one
    /// 64 KiB block of title memory: from and to (offsets in the copy), and
    /// where the fetched bytes are. On any thread: several may land pieces
    /// of one copy, no two the same bytes. Returns the bytes put into title
    /// memory.
    ///
    /// What is left out is as there, asked once for all of them: the notes
    /// of bytes that went up (or are to go up) behind the fetch only move
    /// from `dirty` to `sent`, with a later number, and grow only by
    /// [`Shadow::merge_under_writes`], which the lock held here keeps out.
    ///
    /// # Safety
    /// The third of each piece is the address of its bytes, which stay as
    /// they are during the call.
    pub(crate) unsafe fn land_card(&self, pieces: &[(usize, usize, usize)], fetched_after: u64, notes: &mut crate::land::Notes) -> u64 {
        let Some(card) = &self.card else {
            return 0;
        };
        // The race witness's merge slot and the per-copy merge count this landing holds while it
        // writes the holder's pieces (VICTORY_SPARSE_RACE_CHECK).
        let race = sparse_race_check();
        let _ref_writing = race.then(|| RefWriting::begin(&self.ref_writing));
        let waiting = std::time::Instant::now();
        let _merging = self.merging.read().unwrap_or_else(|e| e.into_inner());
        crate::land::spent(crate::land::stat::LOCK, waiting);
        let (from, to) = pieces.iter().fold((usize::MAX, 0), |(a, b), p| (a.min(p.0), b.max(p.1)));
        let skip: Vec<(usize, usize)> = {
            let dirty = card.dirty.lock().unwrap_or_else(|e| e.into_inner());
            let sent = card.sent.lock().unwrap_or_else(|e| e.into_inner());
            let mut skip: Vec<(usize, usize)> = dirty.iter().copied().filter(|&(a, b)| a < to && b > from).collect();
            sent.near(fetched_after, from, to, &mut skip);
            skip
        };
        let skip = if skip.is_empty() { skip } else { joined(skip) };
        let mut parts: Vec<(usize, usize)> = Vec::new();
        let mut put = 0;
        for &(lo, hi, now) in pieces {
            if lo >= hi || hi > self.len as usize {
                continue;
            }
            let slice: &[(usize, usize)] = if skip.is_empty() {
                &[(0, hi - lo)]
            } else {
                outside_sorted_into(lo, hi, &skip, &mut parts);
                &parts
            };
            // The race witness around this piece: the stamp before, again after the landing, and
            // the landing's own stamp of its write.
            let watch = RaceWatch::new(self, RACE_GEN_CHANGED_MERGE, lo, hi - lo, "land_card");
            // SAFETY: inside the mapping (checked above), in a range
            // declared and not done with, which no refresh writes; the
            // title's bytes are kept out by the lock; the caller's.
            // Where title memory is not mapped the CPU's side keeps what
            // the card wrote, as before.
            let Some(held) = self.pre_state.ptr(lo) else {
                if watch.before().is_some() {
                    race_seen(RACE_PIECE_GONE, self, lo, hi - lo, watch.before(), None, "land_card");
                }
                watch.disarm();
                note_pre_state_miss(self, lo, hi - lo, "land_card");
                continue;
            };
            let merged = unsafe { crate::land::piece(self.start as usize + lo, now as *const u8, held, slice, true, notes, self) };
            watch.finish();
            // The piece's bytes were candidates for a write even when the title's were not put
            // (title memory unmapped there): the landing's bytes went into the reference.
            if race && !slice.is_empty() {
                self.pre_state.stamp(lo, hi - lo, W_LAND_CARD);
            }
            self.walls_merged(hi - lo, merged as usize);
            if merged > 0 {
                self.check_gpu_ro_merge(self.start as usize + lo, hi - lo, "land_card");
            }
            put += merged;
        }
        put
    }

    /// [`Shadow::relay_merge`] of a piece `[at, at + n)` (within one 64 KiB
    /// block of title memory) of a copy in the PC's memory; on any thread,
    /// as [`Shadow::land_card`]. The copy is read once and never written.
    /// Returns the bytes put into title memory.
    pub(crate) fn land_back(&self, at: usize, n: usize, notes: &mut crate::land::Notes) -> u64 {
        if self.card.is_some() || n == 0 || at + n > self.len as usize {
            return 0;
        }
        let waiting = std::time::Instant::now();
        let _merging = self.merging.read().unwrap_or_else(|e| e.into_inner());
        crate::land::spent(crate::land::stat::LOCK, waiting);
        // The snapshot's memory stays where it is until the range is done
        // with (`copy_back_done`), which comes after this.
        let Some(held) = self.before.lock().unwrap_or_else(|e| e.into_inner()).as_mut().map(Vec::as_mut_ptr) else {
            return 0;
        };
        // SAFETY: inside the copy's mapping (checked above), which only the
        // card writes there, and inside the snapshot's allocation, which
        // holds the copy's length (`writing`): these offsets are in a range
        // declared and not done with, whose bytes it holds, and the lock
        // keeps out what else writes them. Title memory that is not there
        // is looked at again when the next flight that declared the range
        // lands.
        let merged =
            unsafe { crate::land::piece(self.start as usize + at, self.data().add(at), held.add(at), &[(0, n)], false, notes, self) };
        if merged > 0 {
            self.check_gpu_ro_merge(self.start as usize + at, n, "land_back");
        }
        merged
    }

    /// What shaders wrote in 64 KiB block `block` (of title memory) of this
    /// copy was put into title memory beside the guard, which was noted as a
    /// write with number `now`, `before` the number of the block's last write
    /// before. If the copy held title memory's bytes of the block ahead of
    /// that it holds them still, and is noted to ([`crate::land`] says why);
    /// whether it was.
    ///
    /// That it did: it took the whole block after that write, and no other
    /// came that is not noted yet. Looked at after the note, whatever comes
    /// later has a number above it: a write of the title's takes the block's
    /// bit, until an asking has noted it.
    pub(crate) fn landed(&self, block: usize, before: u64, now: u64) -> bool {
        let Some(page) = block.checked_sub(self.start as usize / PAGE) else {
            return false;
        };
        let _lock = self.copy_lock.lock().unwrap_or_else(|e| e.into_inner());
        let Some(slot) = self.copied.get(page) else {
            return false;
        };
        let cur = slot.load(Ordering::Relaxed);
        let held = cur != 0 && cur >= before && crate::watch::block_published(block);
        if held {
            slot.store(cur.max(now), Ordering::Release);
        }
        held
    }
}

#[cfg(test)]
mod land_tests {
    use super::{Card, PIECE, Shadow};
    use std::sync::Arc;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    /// Run this test alone, once with VICTORY_CARD_CPU_HEAP=0 and once with 1.
    /// Each process retains and touches exactly the same eight CPU mirrors.
    #[test]
    #[ignore = "DXGI nonlocal memory measurement on a discrete adapter"]
    fn measure_cpu_mirror_nonlocal_usage() {
        use super::{CardCpu, PRIVATE_CPU_BYTES};
        const MIB: usize = 1 << 20;
        const SIZE: usize = 32 * MIB;
        let host = crate::host::host().expect("D3D12 device for this measurement");
        let expected_private = std::env::var("VICTORY_CARD_CPU_HEAP").as_deref() == Ok("1");
        let nonlocal = || host.video_memory_groups().expect("DXGI memory groups")[1][1];
        let before = nonlocal();
        let mut mirrors = Vec::new();
        for tag in 1u8..=8 {
            let (mirror, data) = CardCpu::allocate(SIZE as u64).expect("allocate CPU mirror");
            assert_eq!(mirror.shared().is_none(), expected_private);
            // SAFETY: the live mirror owns SIZE writable bytes and is exclusive to this test.
            unsafe { std::ptr::write_bytes(data, tag, SIZE) };
            mirrors.push((mirror, data, tag));
        }
        let live = nonlocal();
        for (_, data, tag) in &mirrors {
            // SAFETY: all eight allocations remain alive, initialized and unmodified.
            assert_eq!(unsafe { data.add(SIZE - 1).read_volatile() }, *tag);
        }
        let private = PRIVATE_CPU_BYTES.load(Ordering::Relaxed);
        assert_eq!(private, if expected_private { 8 * SIZE as u64 } else { 0 });
        eprintln!("mirror bytes {}: nonlocal before {before}, live {live}, private {private}", 8 * SIZE);
        drop(mirrors);
        assert_eq!(PRIVATE_CPU_BYTES.load(Ordering::Relaxed), 0);
    }

    /// Which pre-state holder the carded copies these tests make are given: the dense seam (the
    /// lazy H4 fallback's shape) or the sparse holder (the shipping one).
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Holder {
        Dense,
        Sparse,
    }

    /// A copy in the card's memory of title memory at `title` (its card side is never looked at
    /// here), with one of the pre-state holders:
    ///
    /// - `Holder::Dense`: the dense seam's whole-copy reference, all bytes 0 (the H4 fallback's
    ///   storage, installed with `dense_pre_state_for_test`);
    /// - `Holder::Sparse`: the shipping sparse holder, a 64 KiB piece for the whole copy, made and
    ///   filled from title memory by the declaration (`promote` + `declare_pre_state`).
    fn copy_of(title: usize, len: usize, holder: Holder) -> Option<Arc<Shadow>> {
        if holder == Holder::Sparse {
            super::sparse_pre_state_for_test();
            let shadow = Shadow::unbacked_lazy(title as u64, len as u64);
            // The holder first, then the whole copy declared: every piece these tests touch
            // exists, as the dense side's whole copy does.
            assert!(shadow.promote(&[]), "the sparse holder is installed");
            if !shadow.declare_pre_state(&[(title, title + len)]) {
                return None; // no pre-state arena
            }
            return Some(shadow);
        }
        let (buffer, data) = crate::host::host()?.shared_buffer(len as u64)?;
        // SAFETY: the mapping, `len` bytes.
        unsafe { std::ptr::write_bytes(data, 0, len) };
        let mut shadow = Shadow::new(buffer.clone(), std::ptr::null_mut(), 0, title as u64, len as u64);
        shadow.card = Some(Card {
            dense_side: std::sync::OnceLock::from(super::CardCpu::Shared(buffer, len as u64)),
            before: std::sync::OnceLock::new(),
            before_lock: Mutex::new(()),
            dirty: Mutex::default(),
            sent: Mutex::default(),
                touched: Default::default(),
                me: std::sync::OnceLock::new(),
            size: len as u64,
            arena: super::Arena::No,
        });
        // The H4 dense holder, installed explicitly (the shipping holder is sparse; the dense one
        // stays covered where it is still the fallback, `Shadow::dense_fallback`).
        shadow.dense_pre_state_for_test(data);
        Some(Arc::new(shadow))
    }

    /// The copy's pre-state bytes, gathered over its holder's pieces: the dense side's whole copy,
    /// or the sparse holder's existing 64 KiB pieces (a piece exists only where a shader write was
    /// declared, which `copy_of` declares for the whole copy).
    fn holder_bytes(shadow: &Shadow, len: usize) -> Vec<u8> {
        if let Some(spans) = shadow.sparse_pieces() {
            let mut bytes = Vec::with_capacity(len);
            for (lo, hi) in spans {
                bytes.extend_from_slice(shadow.pre_state.bytes(lo, hi - lo).expect("a sparse piece with bytes"));
            }
            bytes
        } else {
            shadow.pre_state.bytes(0, len).expect("the dense side").to_vec()
        }
    }

    /// Puts `bytes` in the copy's pre-state as the modelled refresh/merge writes do: the dense
    /// side whole, or the sparse holder's pieces.
    fn write_holder(shadow: &Shadow, bytes: &[u8]) {
        if let Some(spans) = shadow.sparse_pieces() {
            for (lo, hi) in spans {
                shadow.pre_state.bytes_mut(lo, hi - lo).expect("a sparse piece").copy_from_slice(&bytes[lo..hi]);
            }
        } else {
            shadow.pre_state.bytes_mut(0, bytes.len()).expect("the dense side").copy_from_slice(bytes);
        }
    }

    /// Memory that stays (`crate::watch` knows its addresses): private, or a
    /// view noted as the runtime notes the title's.
    fn memory(len: usize, view: bool) -> usize {
        use windows_sys::Win32::System::Memory as mem;
        // SAFETY: plain allocations of our own.
        unsafe {
            if !view {
                return mem::VirtualAlloc(std::ptr::null(), len, mem::MEM_RESERVE | mem::MEM_COMMIT, mem::PAGE_READWRITE) as usize;
            }
            let section = mem::CreateFileMappingW(-1isize as _, std::ptr::null(), mem::PAGE_READWRITE, 0, len as u32, std::ptr::null());
            let at = mem::MapViewOfFile(section, mem::FILE_MAP_WRITE, 0, 0, len).Value as usize;
            crate::inplace::title_memory_section(section as usize, len as u64, true);
            crate::title_memory_remapped(at, len);
            crate::inplace::title_memory_view(at, len, section as usize, 0);
            at
        }
    }

    fn random(seed: &mut u64) -> usize {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 8) as usize
    }

    /// [`Shadow::land_card`] leaves title memory and the pre-state as
    /// [`Shadow::card_merge_relay`] does, with title bytes that went up
    /// behind the fetch, or have not gone up, left out. Run on both holders:
    /// the dense seam (`Holder::Dense`, the lazy H4 fallback's shape) and the
    /// shipping sparse holder (`Holder::Sparse`), each asserted through its own
    /// pre-state bytes (`holder_bytes`).
    #[test]
    fn pieces_land_as_the_merge_one_by_one_lands_them() {
        assert!(crate::safecopy::on());
        let _serial = super::SPARSE_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        const LEN: usize = 3 * PIECE;
        let mut seed = 0x1234_5678_9abcu64;
        for holder in [Holder::Dense, Holder::Sparse] {
            for view in [false, true] {
                let (a, b) = (memory(LEN, view), memory(LEN, view));
                let (Some(one), Some(many)) = (copy_of(a, LEN, holder), copy_of(b, LEN, holder)) else {
                    return; // no host GPU
                };
                // SAFETY: the two memories and the two mappings.
                let bytes = |at: usize| unsafe { std::slice::from_raw_parts_mut(at as *mut u8, LEN) };
                for round in 0..40u32 {
                    let base: Vec<u8> = (0..LEN).map(|_| random(&mut seed) as u8).collect();
                    let (mut held, mut title, mut now) = (base.clone(), base.clone(), base);
                    let (mut dirty, mut sent) = (Vec::new(), Vec::new());
                    for k in 0..120 {
                        let at = random(&mut seed) % LEN / 4 * 4;
                        let n = (random(&mut seed) % 900 / 4 * 4).min(LEN - at);
                        match k % 4 {
                            0 | 1 => now[at..at + n].fill(random(&mut seed) as u8),
                            2 => title[at..at + n].fill(random(&mut seed) as u8),
                            // Title bytes put into the copy's side meanwhile.
                            _ => {
                                let byte = random(&mut seed) as u8;
                                held[at..at + n].fill(byte);
                                title[at..at + n].fill(byte);
                                if k % 8 == 3 {
                                    dirty.push((at, at + n));
                                } else {
                                    sent.push((at, at + n, u64::from(round % 3) + (k as u64 / 16)));
                                }
                            }
                        }
                    }
                    let after = 4u64;
                    for (shadow, at) in [(&one, a), (&many, b)] {
                        crate::watch::writing(at, LEN);
                        bytes(at).copy_from_slice(&title);
                        write_holder(shadow, &held);
                        let card = shadow.card.as_ref().expect("made with one");
                        *card.dirty.lock().unwrap() = dirty.clone();
                        *card.sent.lock().unwrap() = super::SentRuns::of(&sent);
                    }
                    let pieces: Vec<(usize, usize)> = (0..3).map(|p| (p * PIECE + 16, (p + 1) * PIECE - 4)).collect();
                    let mut scratch = Vec::new();
                    for &(lo, hi) in &pieces {
                        one.card_merge_relay(lo, &now[lo..hi], after, &mut scratch);
                    }
                    let addressed: Vec<(usize, usize, usize)> =
                        pieces.iter().map(|&(lo, hi)| (lo, hi, now.as_ptr() as usize + lo)).collect();
                    let mut notes = crate::land::Notes::default();
                    // SAFETY: the fetched bytes are `now`'s.
                    unsafe { many.land_card(&addressed, after, &mut notes) };
                    notes.flush();
                    assert!(bytes(a) == bytes(b), "title memory, round {round}");
                    assert!(
                        holder_bytes(&one, LEN) == holder_bytes(&many, LEN),
                        "the pre-state, the merge's reference, round {round}"
                    );
                }
            }
        }
    }

    /// Landings of one copy on several threads, the title writing dwords of
    /// the same blocks, and the title's bytes put into the copy's side under
    /// the shaders' writes ([`Shadow::merge_under_writes`]), all at once. The
    /// card has never received the title's bytes: what is fetched holds older
    /// ones there, which must not be taken for shaders' writes. Run on both
    /// holders: the dense seam and the shipping sparse holder.
    #[test]
    fn landings_and_title_bytes_going_in_keep_each_others_bytes() {
        let _serial = super::SPARSE_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        for holder in [Holder::Dense, Holder::Sparse] {
            landings_and_title_bytes_going_in(holder);
        }
    }

    /// [`landings_and_title_bytes_going_in_keep_each_others_bytes`] for one pre-state holder.
    fn landings_and_title_bytes_going_in(holder: Holder) {
        assert!(crate::safecopy::on());
        const BLOCKS: usize = 16;
        const LEN: usize = BLOCKS * PIECE;
        let title = memory(LEN, true);
        let Some(shadow) = copy_of(title, LEN, holder) else {
            return; // no host GPU
        };
        shadow.pending.lock().unwrap().push((title, title + LEN));
        shadow.has_pending.store(true, Ordering::Release);
        // SAFETY: committed, aligned; touched as atomics or by the landing's
        // stores of whole dwords.
        let dword = |i: usize| unsafe { &*((title + i * 4) as *const AtomicU32) };
        let stop = AtomicBool::new(false);
        std::thread::scope(|s| {
            let writer = s.spawn(|| {
                let mut value = 1u32;
                while !stop.load(Ordering::Relaxed) {
                    for i in (1..LEN / 4).step_by(4 * 331) {
                        assert_eq!(dword(i).swap(value, Ordering::Relaxed), value - 1, "dword {i}: undone");
                    }
                    value += 1;
                    std::thread::sleep(std::time::Duration::from_micros(200));
                }
                value - 1
            });
            s.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    let mut runs = usize::MAX;
                    assert!(!shadow.merge_under_writes(title, LEN, &mut runs));
                    // Sent up, as the preparing of a submission would: noted
                    // with a number behind the fetches'.
                    let card = shadow.card.as_ref().expect("made with one");
                    let mut dirty = card.dirty.lock().unwrap();
                    let mut sent = card.sent.lock().unwrap();
                    sent.note(9, std::mem::take(&mut *dirty));
                }
            });
            let mut now = vec![0u8; LEN];
            for round in 1..200u32 {
                for block in (0..BLOCKS).filter(|b| !(*b as u32 * 5 + round).is_multiple_of(3)) {
                    for i in (block * PIECE / 4 + 3..(block + 1) * PIECE / 4).step_by(4) {
                        now[i * 4..i * 4 + 4].copy_from_slice(&(round << 20 | i as u32).to_le_bytes());
                    }
                }
                let at = now.as_ptr() as usize;
                crate::land::each(BLOCKS, &|b| {
                    let mut notes = crate::land::Notes::default();
                    let (lo, hi) = (b * PIECE, (b + 1) * PIECE);
                    // SAFETY: the fetched bytes are `now`'s; each block once.
                    unsafe { shadow.land_card(&[(lo, hi, at + lo)], 8, &mut notes) };
                    notes.flush();
                });
                for i in (3..LEN / 4).step_by(4 * 53) {
                    let expect = u32::from_le_bytes(now[i * 4..i * 4 + 4].try_into().expect("four"));
                    assert_eq!(dword(i).load(Ordering::Relaxed), expect, "round {round} dword {i}");
                }
            }
            stop.store(true, Ordering::Relaxed);
            let last = writer.join().expect("nothing undone");
            assert!((1..LEN / 4).step_by(4 * 331).all(|i| dword(i).load(Ordering::Relaxed) == last));
        });
        // The holder's bytes are the merge's reference on both holders: the dense side's whole copy,
        // or the sparse holder's pieces (a piece for every 64 KiB block, declared for the whole copy).
        assert_eq!(holder_bytes(&shadow, LEN).len(), LEN, "the holder's bytes");
    }
}

struct Entry {
    end: u64,
    shadow: Option<Arc<Shadow>>,
    /// Whether shaders may write the buffer (the title made it with ALLOW_UNORDERED_ACCESS). A
    /// buffer without it can only be read by shaders: the placement policy may keep its GPU copy
    /// in card memory the CPU maps and let the CPU's writes go there directly.
    writable: bool,
}

/// Title buffers by (start address, resource), with their copy once made.
///
/// Read by every view a draw names, on all recording threads at once, and
/// written when a buffer comes, goes or gets its copy: readers share it.
static BUFFERS: std::sync::RwLock<BTreeMap<(u64, usize), Entry>> = std::sync::RwLock::new(BTreeMap::new());

fn buffers() -> std::sync::RwLockWriteGuard<'static, BTreeMap<(u64, usize), Entry>> {
    let map = BUFFERS.write().unwrap_or_else(|e| e.into_inner());
    // What threads remember of it ([`FOUND`]) is of before.
    BUFFERS_CHANGED.fetch_add(1, Ordering::SeqCst);
    map
}

/// How often [`BUFFERS`] was taken to be changed.
static BUFFERS_CHANGED: AtomicU64 = AtomicU64::new(1);

/// [`BUFFERS_CHANGED`]: what [`find`] answers holds while it stays.
pub(crate) fn changes() -> u64 {
    BUFFERS_CHANGED.load(Ordering::SeqCst)
}

/// Answers a thread remembers.
const FOUND_MOST: usize = 1024;

/// An ask (address, bytes), the count of changes it was answered at, and the
/// answer.
type Found = (u64, u64, u64, std::sync::Weak<Shadow>);

thread_local! {
    /// The last answers of [`lookup`] out of [`BUFFERS`], by a hash of the
    /// ask: the same buffers are asked about draw after draw, from five
    /// threads, each time through the map's lock and a dozen of its nodes
    /// (7 % of the recording threads' time, profile waits-1).
    static FOUND: std::cell::RefCell<Vec<Found>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Whether [`FOUND`] is kept (`VICTORY_QUICK_FIND=0`: not).
fn quick_find() -> bool {
    crate::toggled!("VICTORY_QUICK_FIND")
}

fn found_at(address: u64, len: u64) -> usize {
    let h = (address ^ len.rotate_left(32)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    (h >> 54) as usize % FOUND_MOST
}

/// What this thread remembers of an ask, if nothing changed since.
fn found(address: u64, len: u64) -> Option<Arc<Shadow>> {
    let changed = BUFFERS_CHANGED.load(Ordering::SeqCst);
    let shadow = FOUND.with(|f| {
        let f = f.borrow();
        let (a, n, at, shadow) = f.get(found_at(address, len))?;
        ((*a, *n, *at) == (address, len, changed)).then(|| shadow.upgrade()).flatten()
    })?;
    // Whoever takes the map to let a copy go that nobody holds finds it held
    // now, or had counted before: then it is not handed out.
    std::sync::atomic::fence(Ordering::SeqCst);
    (BUFFERS_CHANGED.load(Ordering::SeqCst) == changed).then_some(shadow)
}

/// Remembers an answer given while `changed` was the count.
fn remember(address: u64, len: u64, changed: u64, shadow: &Arc<Shadow>) {
    FOUND.with(|f| {
        let mut f = f.borrow_mut();
        if f.is_empty() {
            f.resize_with(FOUND_MOST, || (0, 0, 0, std::sync::Weak::new()));
        }
        f[found_at(address, len)] = (address, len, changed, Arc::downgrade(shadow));
    });
}

fn buffers_read() -> std::sync::RwLockReadGuard<'static, BTreeMap<(u64, usize), Entry>> {
    BUFFERS.read().unwrap_or_else(|e| e.into_inner())
}

/// A title buffer exists at `start` (`len` bytes).
pub(crate) fn register(resource: usize, start: u64, len: u64) {
    register_with_flags(resource, start, len, true);
}

/// A title buffer exists at `start` (`len` bytes), and shaders may or may not write it
/// (`ALLOW_UNORDERED_ACCESS`: the title's resource flags).
pub(crate) fn register_with_flags(resource: usize, start: u64, len: u64, writable: bool) {
    buffers().insert(
        (start, resource),
        Entry {
            end: start + len,
            shadow: None,
            writable,
        },
    );
}

/// The title released it; lists that still hold its copy keep it alive.
pub(crate) fn unregister(resource: usize, start: u64) {
    buffers().remove(&(start, resource));
}

/// The title buffer holding `address`, as (start, length), without making
/// its copy (which buffer a dropped program's root view names, and what a dispatch's root views touch for `VICTORY_BARRIER_STATS`).
pub(crate) fn extent(address: u64) -> Option<(u64, u64)> {
    buffers()
        .range(..=(address, usize::MAX))
        .rev()
        .take(64)
        .find(|(_, e)| e.end > address)
        .map(|(k, e)| (k.0, e.end - k.0))
}

/// Title memory `[at, at + len)` is about to show something else or be
/// given up: what is in place there (`crate::inplace`) is taken out of the
/// tables, so that the next ask makes a copy or opens the memory anew, and
/// goes when no list and no slot holds it any more. Returns how many.
/// The copies that are not copies but title memory in place (`crate::inplace`), weakest: the
/// registry does not keep one alive.

/// The unit the placed-copy registry is filed on, in bytes. A placed copy lies in one or more
/// cells and is filed in each, so a mapping change visits only the copies that can overlap it (the
/// window route can place hundreds of stretches; a scan of a flat list on every mapping change made
/// the loading frame take 8-12 seconds against 29 ms without it, docs section 27).
const PLACED_CELL: u64 = 4 << 20;

/// Placed copies by the cells they lie in. A mapping change must let go of every placed copy over
/// its range, and the copies' own tables cannot be searched reliably for it: they are keyed by the
/// ask that made the copy, a placed copy can start far below the range (a big title buffer).
static PLACED: Mutex<std::collections::BTreeMap<u64, Vec<std::sync::Weak<Shadow>>>> = Mutex::new(std::collections::BTreeMap::new());

/// Notes a placed copy for [`in_place_let_go`]; called where a `Shadow::placed` is made.
fn remember_placed(shadow: &Arc<Shadow>) {
    let mut placed = PLACED.lock().unwrap_or_else(|e| e.into_inner());
    let first = shadow.start / PLACED_CELL;
    let last = shadow.start.saturating_add(shadow.len.saturating_sub(1)) / PLACED_CELL;
    for cell in first..=last {
        let list = placed.entry(cell).or_default();
        if list.len() >= 64 {
            list.retain(|weak| weak.strong_count() > 0);
        }
        list.push(Arc::downgrade(shadow));
    }
}

/// Title memory `[at, at + len)` is about to show something else or be given up: what is in
/// place there (`crate::inplace`) is taken out of the tables and handed back, so that the next ask
/// makes a copy or opens the memory anew. The caller decides when they go: [`in_place_let_go`]
/// retires them, [`release_placed`] frees them at rest (the Direct runtime coordination).
pub(crate) fn in_place_let_go_now(at: u64, len: u64) -> Vec<Arc<Shadow>> {
    let end = at.saturating_add(len);
    let mut gone: Vec<Arc<Shadow>> = Vec::new();
    let mut empty: Vec<u64> = Vec::new();
    {
        let mut placed = PLACED.lock().unwrap_or_else(|e| e.into_inner());
        let first = at / PLACED_CELL;
        let last = end.saturating_sub(1) / PLACED_CELL;
        for cell in first..=last {
            let Some(list) = placed.get_mut(&cell) else { continue };
            let mut i = 0;
            while i < list.len() {
                match list[i].upgrade() {
                    Some(shadow) if shadow.start < end && shadow.start.saturating_add(shadow.len) > at => {
                        list.swap_remove(i);
                        if !gone.iter().any(|s| Arc::ptr_eq(s, &shadow)) {
                            gone.push(shadow);
                        }
                    }
                    Some(_) => i += 1,
                    None => {
                        list.swap_remove(i);
                    }
                }
            }
            if list.is_empty() {
                empty.push(cell);
            }
        }
        for cell in empty {
            placed.remove(&cell);
        }
    }
    if gone.is_empty() {
        return gone;
    }
    // Out of the tables, by the key the ask that made each copy used; a copy the tables hold
    // under another key is removed by identity, in one pass when any key misses.
    {
        let mut map = LOOSE.write().unwrap_or_else(|e| e.into_inner());
        let mut missed: Vec<Arc<Shadow>> = Vec::new();
        for shadow in &gone {
            let key = (shadow.start, shadow.len);
            match map.get(&key) {
                Some(s) if Arc::ptr_eq(s, shadow) => {
                    map.remove(&key);
                }
                _ => missed.push(shadow.clone()),
            }
        }
        if !missed.is_empty() {
            let ids: std::collections::HashSet<*const Shadow> = missed.iter().map(|s| Arc::as_ptr(s)).collect();
            map.retain(|_, s| !ids.contains(&Arc::as_ptr(s)));
        }
    }
    {
        let mut map = buffers();
        let mut missed: Vec<Arc<Shadow>> = Vec::new();
        for shadow in &gone {
            let key = (shadow.start, shadow.len as usize);
            if map.get(&key).is_some_and(|e| e.shadow.as_ref().is_some_and(|s| Arc::ptr_eq(s, shadow))) {
                if let Some(entry) = map.get_mut(&key) {
                    entry.shadow = None;
                }
            } else {
                missed.push(shadow.clone());
            }
        }
        if !missed.is_empty() {
            let ids: std::collections::HashSet<*const Shadow> = missed.iter().map(|s| Arc::as_ptr(s)).collect();
            for entry in map.values_mut() {
                if entry.shadow.as_ref().is_some_and(|s| ids.contains(&Arc::as_ptr(s))) {
                    entry.shadow = None;
                }
            }
        }
    }
    gone
}

/// [`in_place_let_go_now`] with the deferred retirement: the copies go when no list and no slot
/// holds them any more. Returns how many.
pub(crate) fn in_place_let_go(at: u64, len: u64) -> u64 {
    let gone = in_place_let_go_now(at, len);
    let n = gone.len() as u64;
    for shadow in gone {
        crate::host::retire(shadow);
    }
    n
}

/// The Direct runtime coordination's release: the flights in the air are settled, the lists they
/// ran are recycled now (not kept for the bury lag) so no list holds a placed copy of the memory
/// the title is about to free, then every copy handed over is freed if nothing but this call names
/// it - dropping a placed copy closes its buffer and heap, which unpins the title's pages, so the
/// title's `VirtualFree`/`VirtualProtect` can go through. A copy a descriptor slot or anything else
/// still names is retired as usual and the kernel call is left to fail as before (nothing unproven
/// is destroyed). Returns (released, held).
pub(crate) fn release_placed(copies: Vec<Arc<Shadow>>) -> (u64, u64) {
    if copies.is_empty() {
        return (0, 0);
    }
    crate::host::release_at_rest();
    let mut released = 0u64;
    let mut held = 0u64;
    for shadow in copies {
        let alone = Arc::strong_count(&shadow) == 1 && crate::host::references(&shadow.buffer) == 1;
        if alone {
            drop(shadow);
            released += 1;
        } else {
            crate::host::retire(shadow);
            held += 1;
        }
    }
    (released, held)
}

/// For the in-place census (`crate::inplace`): the title buffers (start,
/// bytes, false) and the windows outside buffers that have a copy (start,
/// bytes, true).
pub(crate) fn spans() -> Vec<(u64, u64, bool)> {
    let mut spans: Vec<(u64, u64, bool)> = buffers_read().iter().map(|(key, entry)| (key.0, entry.end - key.0, false)).collect();
    let loose = LOOSE.write().unwrap_or_else(|e| e.into_inner());
    spans.extend(loose.keys().map(|&(start, len)| (start, len, true)));
    spans
}

/// The copy of the innermost title buffer holding `[address, address +
/// len)`, made on first use. A `len` of 0 or 1 is an ask without a length
/// (a root view: the caller reads on to the copy's end).
pub(crate) fn find(address: u64, len: u64) -> Option<Arc<Shadow>> {
    lookup(address, len, false)
}

/// As [`find`], for an ask that is done with the copy when its list has
/// run (a draw's vertex and index buffers, indirect arguments): outside
/// buffer objects it takes a window that is there already and holds the
/// range ([`holder`]), and makes one of its own only if none does.
///
/// [`find`] names a window by the ask alone, which a descriptor slot needs
/// (the slot shows the window its view found when it was made, and the
/// pass that brings it up to date must find the same one). A draw needs no
/// such thing: it binds the copy it found and brings that copy up to date.
/// Named by the ask alone, every draw's range was a window of its own
/// wherever the windows are cut finer than 4 MiB: draws that bind
/// different ranges of the same memory then each copied their range, and
/// windows nothing asked for again for ten seconds were let go and made
/// (and copied) anew. Run 71, on a 256 KiB grid: 350 MB copied per frame
/// against 120 MB, 7,087 write-watch askings against 2,600, and 5,263
/// windows (4.5 GB) let go in two minutes against 393 in a whole run.
///
/// With whole windows (the default) there is one window to a cell and
/// this is exactly `find`. With `VICTORY_WINDOW_TAKE=1` the cell's own
/// window is taken when it is there; when it is not, a window that begins
/// in the cell and holds the range (made for an ask over more than one
/// cell) is taken over making the cell's own ([`TAKEN`]).
pub(crate) fn find_any(address: u64, len: u64) -> Option<Arc<Shadow>> {
    if !fine() && !take_longer() {
        return find(address, len);
    }
    lookup(address, len, true)
}

/// `VICTORY_WINDOW_TAKE=1`: on whole windows, a draw takes a longer window
/// of its cell that is there already over making the cell's own (off).
fn take_longer() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_WINDOW_TAKE").is_some_and(|v| v == "1"))
}

/// The copy [`find`] gives for a range inside a title buffer, if it was made.
pub(crate) fn peek(address: u64, len: u64) -> Option<Arc<Shadow>> {
    let end = address.checked_add(len.max(1))?;
    buffers_read().range(..=(address, usize::MAX)).rev().take(64).find(|(_, e)| e.end >= end).and_then(|(_, e)| e.shadow.clone())
}

/// All live host copies (title buffer shadows and loose windows) whose title
/// address range overlaps `[address, address + len)`.
pub(crate) fn peek_overlapping(address: u64, len: u64) -> Vec<Arc<Shadow>> {
    let Some(end) = address.checked_add(len.max(1)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    {
        let map = buffers_read();
        for (_, entry) in map.range((address, 0)..(end, 0)) {
            if let Some(shadow) = &entry.shadow {
                out.push(shadow.clone());
            }
        }
        for (_, entry) in map.range(..(address, 0)).rev().take(64) {
            if entry.end > address
                && let Some(shadow) = &entry.shadow
            {
                out.push(shadow.clone());
            }
        }
    }
    {
        let map = LOOSE.read().unwrap_or_else(|e| e.into_inner());
        for (_, shadow) in map.range((address, 0)..(end, 0)) {
            out.push(shadow.clone());
        }
        for (&(start, bytes), shadow) in map.range(..(address, 0)).rev().take(32) {
            if start.saturating_add(bytes) > address {
                out.push(shadow.clone());
            }
        }
    }
    out
}

fn lookup(address: u64, len: u64, any: bool) -> Option<Arc<Shadow>> {
    let quick = quick_find();
    if quick && let Some(shadow) = found(address, len) {
        return Some(shadow);
    }
    let end = address.checked_add(len.max(1))?;
    {
        let map = buffers_read();
        match map.range(..=(address, usize::MAX)).rev().take(64).find(|(_, e)| e.end >= end) {
            // The copy is made already (nearly always).
            Some((_, Entry { shadow: Some(shadow), .. })) => {
                if quick {
                    // (Nobody changes the map while this lock is held.)
                    remember(address, len, BUFFERS_CHANGED.load(Ordering::SeqCst), shadow);
                }
                return Some(shadow.clone());
            }
            Some(_) => {}
            None => {
                drop(map);
                return loose(address, end, len <= 1, any);
            }
        }
    }
    let mut map = buffers();
    let key = map
        .range(..=(address, usize::MAX))
        .rev()
        .take(64)
        .find(|(_, e)| e.end >= end)
        .map(|(k, _)| *k);
    let Some(key) = key else {
        drop(map);
        return loose(address, end, len <= 1, any);
    };
    let entry = map.get_mut(&key)?;
    let writable = entry.writable;
    if entry.shadow.is_none() {
        let len = entry.end - key.0;
        // Rounded up so that views ending in the buffer's last 256 bytes fit.
        // Shaders write some buffers (unordered access), so not upload memory.
        let size = len.next_multiple_of(1 << 16);
        // In place, if asked for and the memory can be opened
        // (`crate::inplace::place_for`): the buffer is the title's own
        // memory. Not the big ones `cards` puts in the card's memory: those
        // are read too often to stay in the PC's.
        let big = cards() && size >= card_limits().0;
        // Renderer port 1 (`crate::port`, `VICTORY_PORT_CONSTANTS=1`): the
        // title's 32-bit graphics heap in place, big or not.
        if let Some(placed) = crate::port::place_for(key.0, len, false) {
            let shadow = Arc::new(Shadow::placed(placed, key.0, len, false));
            remember_placed(&shadow);
            entry.shadow = Some(shadow);
            return entry.shadow.clone();
        }
        if !big && let Some(placed) = crate::inplace::place_for(key.0, len, false) {
            let shadow = Arc::new(Shadow::placed(placed, key.0, len, false));
            remember_placed(&shadow);
            entry.shadow = Some(shadow);
            return entry.shadow.clone();
        }
        // The carded class (`VICTORY_INPLACE_CARDED=1`, off by default): a big title buffer placed
        // in the title's own pages too - no copy, no send, no refresh, no merge. The runtime
        // coordination frees it at rest when the title frees the memory; the design's pin rule
        // (pc-native-memory.md:217-235) is what the A/B has to price.
        if big && let Some(placed) = crate::inplace::place_carded(key.0, len) {
            let shadow = Arc::new(Shadow::placed(placed, key.0, len, false));
            remember_placed(&shadow);
            entry.shadow = Some(shadow);
            return entry.shadow.clone();
        }
        // Write-combined memory with `VICTORY_WC_BAR`: one buffer in the card's
        // memory that the CPU maps, no CPU's side, nothing sent, and what
        // shaders write stays there ([`wc_bar`]).
        if wc_bar(len)
            && is_write_combined(key.0, len)
            && let Some((buffer, data)) = wc_mapped_for(size)
        {
            crate::host::name(&buffer, || {
                format!("title buffer {:#x}+{len:#x} mapped on the card", key.0)
            });
            tracing::info!(
                start = format_args!("{:#x}", key.0),
                len,
                "a write-combined buffer's host copy is in card memory the CPU maps"
            );
            // SAFETY: a live buffer.
            let gpu = unsafe { buffer.GetGPUVirtualAddress() };
            let mut shadow = Shadow::new(buffer, data, gpu, key.0, len);
            shadow.mapped = true;
            *shadow.wc.get_mut() = 2;
            entry.shadow = Some(Arc::new(shadow));
            return entry.shadow.clone();
        }
        // Read-only title buffers (no ALLOW_UNORDERED_ACCESS: D3D12 keeps shaders from writing
        // them) in card memory the CPU maps (VICTORY_MAPPED_READONLY): one side, refreshed by one
        // CPU copy, nothing sent, and no copy-back to make: the GPU never writes it.
        if !writable && mapped_readonly_on() && let Some((buffer, data)) = mapped_readonly_for(size) {
            crate::host::name(&buffer, || format!("title buffer {:#x}+{len:#x} read-only, mapped on the card", key.0));
            // SAFETY: a live buffer.
            let gpu = unsafe { buffer.GetGPUVirtualAddress() };
            let mut shadow = Shadow::new(buffer, data, gpu, key.0, len);
            shadow.mapped = true;
            shadow.mapped_own = size;
            entry.shadow = Some(Arc::new(shadow));
            return entry.shadow.clone();
        }
        let admission = card_admission(size);
        // The copies the policy refuses a device-local side are the ones that would stay in
        // system memory: place them over the title's own backing instead, when it can be opened
        // (`crate::inplace::place_fallback`; off by default, the CPU side as the fallback).
        if admission.is_err()
            && let Some(placed) = crate::inplace::place_fallback(key.0, len, false)
        {
            let shadow = Arc::new(Shadow::placed(placed, key.0, len, false));
            remember_placed(&shadow);
            entry.shadow = Some(shadow);
            return entry.shadow.clone();
        }
        // The Mapped class (VICTORY_MAPPED_BUFFERS, off by default): the card budget admitted this
        // copy, so its host side may be card memory the CPU maps instead of the device-local card
        // buffer plus sends (docs/perf-goal.md section 18.1).
        if admission.is_ok()
            && let Some(shadow) = mapped_card_copy(key.0, len, size, writable)
        {
            entry.shadow = Some(shadow);
            return entry.shadow.clone();
        }
        let sides = buffer_sides(size, card_for)?;
        let (buffer, data, carded_copy) = match sides {
            Sides::Card(buffer) => (buffer, std::ptr::null_mut(), true),
            Sides::One(buffer, data) => (buffer, data, false),
        };
        let card = carded_copy.then(|| {
            crate::host::name(&buffer, || format!("title buffer {:#x}+{len:#x} on the card", key.0));
            PRE_STATE_NONE_BYTES.fetch_add(size, Ordering::Relaxed);
            PRE_STATE_NONE_COPIES.fetch_add(1, Ordering::Relaxed);
            tracing::info!(
                start = format_args!("{:#x}", key.0),
                len,
                "a buffer's host copy is in the card's memory with no CPU side yet: its pre-state is made at its first declared shader write"
            );
            Card {
                dense_side: std::sync::OnceLock::new(),
                before: std::sync::OnceLock::new(),
                before_lock: Mutex::new(()),
                dirty: Mutex::default(),
                sent: Mutex::default(),
                touched: Default::default(),
                me: std::sync::OnceLock::new(),
                size,
                arena: Arena::No,
            }
        });
        if card.is_none() { crate::host::name(&buffer, || format!("title buffer {:#x}+{len:#x}", key.0)); }
        // SAFETY: a live buffer.
        let gpu = unsafe { buffer.GetGPUVirtualAddress() };
        if len >= 16 << 20 {
            tracing::info!(
                start = format_args!("{:#x}", key.0),
                len,
                "large buffer copied to the host"
            );
        } else {
            tracing::debug!(
                start = format_args!("{:#x}", key.0),
                len,
                "buffer copied to the host"
            );
        }
        let mut shadow = Shadow::new(buffer, data, gpu, key.0, len);
        shadow.card = card;
        if crate::residency::class_of(&shadow.buffer) != crate::residency::HeapClass::DeviceLocal {
            shadow.fallback = (size, admission.err().unwrap_or(crate::residency::Fallback::AllocationFailed));
            crate::residency::fallback_add(shadow.fallback.0, shadow.fallback.1);
        }
        let shadow = Arc::new(shadow);
        if shadow.card.is_some() {
            carded(&shadow);
            crate::host::upcheck::check_overlap(&shadow);
        }
        entry.shadow = Some(shadow);
    }
    entry.shadow.clone()
}

/// Titles also use memory outside any buffer object as GPU memory (
/// the title's interface vertices, from its own allocator). Such memory
/// gets copies of the aligned windows it touches.
/// A window nothing names any more is let go ([`let_go_idle`]).
/// shortcut: a window is 4 MiB however little of it is read (the memory
/// line says how much was ever asked for, and how much was ever copied);
/// [`window`] cuts the windows of asks that give a length on a finer grid.
const WINDOW: u64 = 4 << 20;

/// The grid the windows of asks with a length are cut on, in bytes: 256 KiB
/// unless `VICTORY_WINDOW_KB` names another power of two (64 KiB up to 4 MiB).
/// A window is the PC's memory, all of it, however little of it is read:
/// 803 windows held 3.3 GB in run 60's gameplay, and all that was ever
/// asked for in them lay within 1.6 GB. On a grid of 1 MiB or 256 KiB a
/// window ends nearer to what is read. An ask without a length keeps the
/// 4 MiB grid whatever is set: a root view reads from its address to its
/// window's end ([`reach`] past the cell), and mesh streams bound that way reach megabytes.
/// The default went 4 MiB -> 256 KiB -> 64 KiB -> 256 KiB on measured runs
/// (2026-12-01/02, the 5050 laptop, same launcher configuration). The 64 KiB
/// step was taken (section 50) when fps could not resolve the difference;
/// after the sparse migration's send path was fixed (section 56) the frame
/// line's own preparing time resolved it: 64 KiB prepared 179 and 357 ms a
/// frame in two runs for 930 / 965 MB of copies, 256 KiB 51 ms for 1,257 MB
/// (windows 3,292 / 1,439 MB), 512 KiB 53 ms for 1,313 MB, 1 MiB 105 ms for
/// 2,087 MB, 4 MiB 68 ms for 4,705 MB (world+15..65 s medians). 256 KiB is
/// the cheapest measurement and the second-least memory; the fine grid's
/// 300 MB was not worth 128-306 ms a frame. `VICTORY_WINDOW_KB` still names
/// any power of two from 64 KiB to 4 MiB.
fn window() -> u64 {
    static GRID: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *GRID.get_or_init(|| {
        let kb = std::env::var("VICTORY_WINDOW_KB").ok().and_then(|v| v.trim().parse::<u64>().ok());
        grid(kb)
    })
}

/// The window grid in bytes for a setting in KiB: a power of two from
/// 64 KiB to 4 MiB, 4 MiB for anything else.
fn grid(kb: Option<u64>) -> u64 {
    match kb {
        Some(kb) if kb.is_power_of_two() && (64..=4096).contains(&kb) => kb << 10,
        // 256 KiB: the 64 KiB default's preparation cost was measured after the sparse migration's
        // sends were fixed (design section 57): 179-357 ms a frame against 51 ms here, for about
        // 300 MB of copies; the 4 MiB grid prepares in 68 ms but holds 4.7 GB of copies.
        _ => 256 << 10,
    }
}

/// What an ask without a length can read past the end of its 4 MiB cell,
/// in bytes: 2 MiB unless `VICTORY_WINDOW_REACH_KB` says otherwise (a
/// multiple of 64, 4096 at the most; 0: nothing, as before).
/// A root view has no length: the console reads from its address as far as
/// the program goes. The title binds each mesh's vertex block that way, and
/// the block's streams lie megabytes apart (positions, then normals, texture
/// coordinates, part numbers). A window that ended with the cell cut off
/// every block that began near the cell's end: what lay past it read zeros,
/// so a vehicle's body came out with triangles drawn to its origin and no
/// normals or texture coordinates. (One captured frame: 3,613 such views, 4
/// with a stream that began past its window; a van's block of 1.1 MB began
/// 128 KiB below the line.)
/// shortcut: a block longer than this that begins nearer than its length to
/// the line is still cut off; the longest stream offset seen is 2.4 MB. The
/// whole next cell would hold them all and makes every such window 8 MiB.
fn reach() -> u64 {
    static REACH: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *REACH.get_or_init(|| {
        let kb = std::env::var("VICTORY_WINDOW_REACH_KB").ok().and_then(|v| v.trim().parse::<u64>().ok());
        reach_of(kb)
    })
}

/// The reach in bytes for a setting in KiB: a multiple of 64 KiB up to
/// 4 MiB, 2 MiB for anything else.
fn reach_of(kb: Option<u64>) -> u64 {
    match kb {
        Some(kb) if kb % 64 == 0 && kb <= 4096 => kb << 10,
        _ => 2 << 20,
    }
}

/// The window (start, bytes) of an ask without a length at `address`: its
/// 4 MiB cell and `reach` bytes of the next ([`reach`]).
fn unsized_window(address: u64, reach: u64) -> (u64, u64) {
    (address & !(WINDOW - 1), WINDOW + reach)
}

/// The window an ask names. An ask without a length names its cell's long
/// window ([`unsized_window`]); so does an ask with a length whose window on
/// `grid` is that very cell, so that a cell's memory is held once whoever
/// asks (two windows of one cell are two copies of its memory). Other asks
/// with a length (cut finer than a cell, or over more than one) name the
/// window they did.
fn named_window(address: u64, end: u64, unsized_ask: bool, grid: u64, reach: u64) -> (u64, u64) {
    let long = unsized_window(address, reach);
    if unsized_ask {
        return long;
    }
    let sized = window_of(address, end, grid);
    if sized == (long.0, WINDOW) { long } else { sized }
}

/// The part (start, bytes) of `[address, address + len)` that lies in
/// `[start, start + bytes)`, if any does.
fn overlap(address: u64, len: u64, start: u64, bytes: u64) -> Option<(u64, u64)> {
    let from = address.max(start);
    let to = (address + len).min(start + bytes);
    (from < to).then(|| (from, to - from))
}

/// The window (start, bytes) of title memory for an ask of `[address,
/// end)` on a grid of `grid` bytes.
fn window_of(address: u64, end: u64, grid: u64) -> (u64, u64) {
    let start = address & !(grid - 1);
    (start, end.next_multiple_of(grid) - start)
}

/// Whether the window of an ask without a length begins at the ask instead
/// of at the 4 MiB line below it. Such an ask (a root view) reads from its
/// address to the end of its 4 MiB cell and [`reach`] on; what lies below the lowest
/// address ever asked for in the cell is memory the host zeroed and nothing
/// reads (513 of run 65's 782 windows were asked for that way, 2,052 MB;
/// of all windows' 3,236 MB, 1,988 MB were ever copied). With this on, the
/// window is the cell's tail from the ask's step on ([`TAIL_STEP`]); an ask
/// lower in the cell later makes a longer tail, which every ask from then
/// on takes, and the shorter one goes when nothing holds it any more.
/// shortcut: off unless `VICTORY_WINDOW_TAILS=1`. A longer tail is another
/// host buffer than the shorter one: what was bound to the shorter stays
/// right only because every list brings up to date the copy it bound
/// (`draw.rs` keeps a root view's copy with its slot). It pays only
/// together with `VICTORY_WINDOW_KB` below 4096: on the 4 MiB grid an ask
/// with a length in the same cell makes the whole cell's window, and the
/// tail is that.
fn tails() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_WINDOW_TAILS").is_some_and(|v| v == "1"))
}

/// Tails begin on multiples of this. A longer tail is a new host buffer,
/// filled from title memory from its first byte to its last: begun on the
/// 64 KiB page of each ask, a cell whose asks came from the top down made
/// up to 63 of them, one after the other (part of run 71's copies). On
/// this step it is 15 at most, and a tail holds up to 192 KiB it did not
/// need.
const TAIL_STEP: u64 = 256 << 10;

/// The window (start, bytes) a tail ask at `address` makes: from the ask's
/// step ([`TAIL_STEP`]) to the end of its 4 MiB cell and `reach` bytes on
/// ([`reach`]).
fn tail_of(address: u64, end: u64, reach: u64) -> (u64, u64) {
    let (cell, len) = window_of(address, end, WINDOW);
    let start = address & !(TAIL_STEP - 1);
    (start, cell + len + reach - start)
}

/// Of `windows` (start, bytes), the one an ask of `[address, end)` that
/// may take any window takes ([`find_any`]): the longest that holds the
/// whole range.
fn holder(windows: impl Iterator<Item = (u64, u64)>, address: u64, end: u64) -> Option<(u64, u64)> {
    windows
        .filter(|&(start, bytes)| start <= address && start + bytes >= end)
        .max_by_key(|&(start, bytes)| (bytes, std::cmp::Reverse(start)))
}

/// Whether windows may be smaller than their 4 MiB cell (a finer grid, or
/// tails): only then is there more than one window to choose from.
fn fine() -> bool {
    !long_windows() && (tails() || window() < WINDOW)
}

/// Whether a window covers only what was asked for in its 4 MiB cell, and
/// grows when more is (`VICTORY_WINDOW_GROW=1`; off by default; with
/// `VICTORY_WINDOW_UNION=1` windows merge into connected asked regions
/// instead, on any grid).
///
/// A window is the PC's memory, all of it, whatever is read (run
/// nv-1127-k, RTX 5080: 727 windows, 3,100 MB, all resident; between the
/// lowest and highest address asked for in each, 1,700 MB). Cut on a finer
/// grid (`VICTORY_WINDOW_KB`, `VICTORY_WINDOW_TAILS`) the same memory lay
/// in several windows held at once, each by the descriptor slots made on
/// it (nv-1127-l: 3,060 MB of windows over 1,746 MB of title memory).
///
/// Here a cell has one window, from the lowest [`GROW_STEP`] asked for to
/// the highest (for an ask without a length, to the cell's end and
/// [`reach`] past it, which it reads). An ask past it makes a longer window that takes the place of
/// the shorter one: [`find`] gives the longer one from then on, the pass
/// over the heap remakes the slots that show the shorter one
/// ([`taken_over`]), and until nothing holds the shorter one any more what
/// is brought up to date or written through the longer one is through it
/// too ([`Shadow::forward`]).
///
/// A slot of a draw's table made on the shorter window is made again by
/// the next draw that reads it (`State::table_entry`), a slot the pass
/// keeps by the next pass. Until then the two windows are two copies of the
/// same bytes: what shaders write through one reaches the other a frame
/// late (copy back, then refresh).
pub(crate) fn grow() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_WINDOW_GROW").is_some_and(|v| v == "1"))
}

/// The steps a growing window's ends lie on: each step it grows by is a new
/// host buffer filled again, so not the 64 KiB page.
const GROW_STEP: u64 = TAIL_STEP;

/// The windows a longer window took the place of, by their host buffer
/// ([`grow`]), kept here until nothing else holds them ([`let_go_taken_over`]).
/// A descriptor slot holds a window's buffer and not the copy: let go while
/// a slot still showed it, the copy would be brought up to date no more,
/// and the pass over the heap would not know the slot is to be made again.
/// (Read by every slot of a draw's table while any is held: a reader's lock.)
static TAKEN_OVER: RwLock<BTreeMap<usize, Arc<Shadow>>> = RwLock::new(BTreeMap::new());
/// How many there are (asked by every slot the pass over the heap looks at).
static TAKEN_OVER_N: AtomicU64 = AtomicU64::new(0);

/// Windows grown since the start, the slots the pass over the heap moved to
/// the longer window, and the slots of draws' tables the draws moved.
pub(crate) static GROWN: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// The windows outside any buffer alive, as (count, their bytes, the bytes between the lowest and
/// highest address ever asked for in each, the windows an ask without a length was served by and
/// their bytes, the windows not asked for in 2 s and 4 frames and their bytes): the copies are for
/// the asked figure, the last four say what the coverage and the reuse cost. Read by the memory line.
pub(crate) fn window_stats() -> [u64; 7] {
    let map = LOOSE.read().unwrap_or_else(|e| e.into_inner());
    let mut count = 0u64;
    let mut bytes = 0u64;
    let mut asked = 0u64;
    let mut unsized_count = 0u64;
    let mut unsized_bytes = 0u64;
    let mut stale_count = 0u64;
    let mut stale_bytes = 0u64;
    // A window can stand under several keys (holder moves, tails): count each copy once.
    let mut seen = std::collections::HashSet::new();
    for shadow in map.values() {
        if !seen.insert(std::sync::Arc::as_ptr(shadow) as usize) {
            continue;
        }
        count += 1;
        bytes += shadow.len;
        let low = shadow.asked[0].load(Ordering::Relaxed);
        let high = shadow.asked[1].load(Ordering::Relaxed);
        if high > low {
            asked += high - low;
        }
        if shadow.unsized_asks.load(Ordering::Relaxed) > 0 {
            unsized_count += 1;
            unsized_bytes += shadow.len;
        }
        // Not asked for in 2 s and 4 frames: the reuse policy can keep a window a small ask
        // touched once alive past what its own ask needed (the memory line watches it).
        if crate::host::long_ago(shadow.used.load(Ordering::Relaxed), 2_000, 4) {
            stale_count += 1;
            stale_bytes += shadow.len;
        }
    }
    [count, bytes, asked, unsized_count, unsized_bytes, stale_count, stale_bytes]
}

/// Whether windows change identity when they grow ([`grow`]): the machinery of a longer window
/// taking the place of a shorter one, and of the slots and writes that must follow it.
pub(crate) fn long_windows() -> bool {
    grow()
}

/// Whether `buffer` is a window's that a longer window took the place of.
pub(crate) fn taken_over(buffer: &ID3D12Resource) -> bool {
    use windows::core::Interface;
    long_windows()
        && TAKEN_OVER_N.load(Ordering::Relaxed) > 0
        && TAKEN_OVER.read().unwrap_or_else(|e| e.into_inner()).contains_key(&(buffer.as_raw() as usize))
}

/// Of what kind host copy `buffer` is (diagnostics, for the heap pass's slots
/// that show another copy than the one brought up to date): 0 a window taken
/// over, 1 a window of [`LOOSE`], 2 a copy of a view's own bytes ([`EXACT`]),
/// 3 a title buffer's copy, 4 none of these (let go).
#[cfg(feature = "diagnostics")]
pub(crate) fn copy_kind(buffer: &ID3D12Resource) -> usize {
    use windows::core::Interface;
    let raw = buffer.as_raw();
    let is = |s: &Shadow| s.buffer.as_raw() == raw;
    // (A lock at a time: each is let go before the next is taken.)
    if TAKEN_OVER.read().unwrap_or_else(|e| e.into_inner()).values().any(|s| is(s)) {
        return 0;
    }
    if LOOSE.read().unwrap_or_else(|e| e.into_inner()).values().any(|s| is(s)) {
        return 1;
    }
    if EXACT.map.read().unwrap_or_else(|e| e.into_inner()).values().any(|(s, _)| is(s)) {
        return 2;
    }
    if buffers_read().values().any(|e| e.shadow.as_deref().is_some_and(is)) {
        return 3;
    }
    4
}

/// Whether any window was taken over and is still held.
pub(crate) fn any_taken_over() -> bool {
    TAKEN_OVER_N.load(Ordering::Relaxed) > 0
}

/// Lets go of the windows taken over that only [`TAKEN_OVER`] holds: no list,
/// no pass's kept range, no newer window's [`Shadow::forward`] holds the
/// copy, and no descriptor slot its buffer. Called with [`let_go_idle`].
fn let_go_taken_over() {
    if !any_taken_over() {
        return;
    }
    let gone: Vec<Arc<Shadow>> = {
        let mut map = TAKEN_OVER.write().unwrap_or_else(|e| e.into_inner());
        let free: Vec<usize> = map
            .iter()
            .filter(|(_, s)| Arc::strong_count(s) == 1 && crate::host::references(&s.buffer) == 1)
            .map(|(&key, _)| key)
            .collect();
        let gone: Vec<Arc<Shadow>> = free.into_iter().filter_map(|key| map.remove(&key)).collect();
        TAKEN_OVER_N.store(map.len() as u64, Ordering::Relaxed);
        gone
    };
    for shadow in gone {
        LET_GO[0].fetch_add(1, Ordering::Relaxed);
        LET_GO[1].fetch_add(shadow.len, Ordering::Relaxed);
        crate::host::retire(shadow);
    }
}

/// For the memory line: windows taken over and still held, and their bytes.
#[cfg(feature = "diagnostics")]
pub(crate) fn taken_over_held() -> (u64, u64) {
    let map = TAKEN_OVER.read().unwrap_or_else(|e| e.into_inner());
    (map.len() as u64, map.values().map(|s| s.len).sum())
}

/// For the memory line: the bytes of title memory the windows alive lie
/// over (each byte once), beside the windows' own bytes in
/// [`memory`]: the difference is memory that is in more than one window,
/// which is copied once for each.
#[cfg(feature = "diagnostics")]
pub(crate) fn window_cover() -> u64 {
    let loose = LOOSE.write().unwrap_or_else(|e| e.into_inner());
    cover(loose.keys().copied())
}

/// The bytes `windows` (start, bytes; in order of start) lie over, each
/// byte once.
#[cfg_attr(not(any(test, feature = "diagnostics")), allow(dead_code))]
fn cover(windows: impl Iterator<Item = (u64, u64)>) -> u64 {
    let (mut covered, mut reached) = (0, 0);
    for (start, bytes) in windows {
        let end = start + bytes;
        if end > reached {
            covered += end - start.max(reached);
            reached = end;
        }
    }
    covered
}

/// Of `windows` (start, bytes; in order), the longest tail a tail ask at
/// `address` can take: the first that begins in the ask's cell at or below
/// the ask's page and ends where the cell ends.
fn longest_tail(windows: impl Iterator<Item = (u64, u64)>, address: u64, end: u64, reach: u64) -> Option<(u64, u64)> {
    let (cell, len) = window_of(address, end, WINDOW);
    let step = address & !(TAIL_STEP - 1);
    windows
        .filter(|&(start, bytes)| start >= cell && start <= step && start + bytes == cell + len + reach)
        .min()
}

/// Whether `[address, address + len)` lies in one title buffer.
pub(crate) fn in_buffer(address: u64, len: u64) -> Option<(u64, u64)> {
    let end = address.checked_add(len)?;
    let map = buffers_read();
    let found = map.range(..=(address, usize::MAX)).rev().take(64).find(|(_, e)| e.end >= end);
    found.map(|(k, e)| (k.0, e.end - k.0))
}

/// Whether a title buffer of at most `most` bytes lies in `[address, address
/// + len)`, all of it or in part.
pub(crate) fn small_buffer_in(address: u64, len: u64, most: u64) -> bool {
    let map = buffers_read();
    map.range((address.saturating_sub(most), 0)..(address + len, 0))
        .any(|(key, entry)| entry.end > address && entry.end - key.0 <= most)
}

/// A copy of the memory `[start, start + len)` (an arena of
/// [`crate::memory`]'s, its directory, title memory around a small buffer)
/// for the programs that find memory by address, on the card: the structures
/// rays are traced through, read with every step of every ray.
///
/// What shaders write there by address is not brought back, so the copy is
/// the only place that has it. The CPU's side holds the bytes as they were
/// last taken, and only dwords that changed since go up.
pub(crate) fn by_address(start: u64, len: u64) -> Option<Arc<Shadow>> {
    let host = host()?;
    if !cards() || !host.card_ready() {
        return None;
    }
    if arena_one() {
        // S4.1 (design section 155): one host-visible buffer per arena, its CPU mapping the
        // arena's CPU side. `start` is the two-sided path's low reserved range and means nothing
        // here; the copy's start is the buffer's GPU virtual address (see [`by_address_one`]).
        return by_address_one(host, len);
    }
    // At most `arena_card_most` on the card's own memory, and while the card has room for it
    // ([`crate::resource::card_copy_fits`]); past that the side shaders see is in the PC's memory.
    let room = host.video_memory().is_none_or(|[budget, used, ..]| crate::resource::card_copy_fits(budget, used, len));
    let (dense_side, data) = CardCpu::allocate(len)?;
    let on_card = if room && take_under(&ARENA_CARD_BYTES, len, arena_card_most()) {
        let made = host.uav_buffer(len);
        if made.is_none() {
            ARENA_CARD_BYTES.fetch_sub(len, Ordering::Relaxed);
        }
        made
    } else {
        None
    };
    let (buffer, arena) = match on_card {
        Some(buffer) => (buffer, Arena::OnCard),
        None => {
            let buffer = host.shared_buffer(len)?.0;
            ARENA_SPILLED_BYTES.fetch_add(len, Ordering::Relaxed);
            (buffer, Arena::Spilled)
        }
    };
    if let Some(cpu) = dense_side.shared() { crate::host::name(cpu, || format!("title memory {start:#x}+{len:#x} by address, the CPU's side")); }
    crate::host::name(&buffer, || format!("title memory {start:#x}+{len:#x} by address"));
    // (Counted down in [`ARENA_CARD_BYTES`] when it goes.)
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() };
    let mut shadow = Shadow::new(buffer, data, gpu, start, len);
    shadow.window = true;
    shadow.changes_only.store(true, Ordering::Relaxed);
    shadow.card = Some(Card {
        dense_side: std::sync::OnceLock::from(dense_side),
        before: std::sync::OnceLock::new(),
        before_lock: Mutex::new(()),
        dirty: Mutex::default(),
        sent: Mutex::default(),
        touched: Default::default(),
        me: std::sync::OnceLock::new(),
        size: len,
        arena,
    });
    let shadow = Arc::new(shadow);
    carded(&shadow);
    Some(shadow)
}

/// The arenas' one buffer (`VICTORY_ARENA_ONE`, stage S4.1): one host-visible buffer per arena
/// whose CPU mapping is the arena's CPU side, and nothing else. `GPU_UPLOAD` (the card's own
/// memory the CPU maps) when the BAR and room allow - under the same [`ARENA_CARD_BYTES`]
/// accounting the two-sided path's card side takes - else a shared system buffer. Either way the
/// CPU writes and reads the bytes the shaders see, so there is no dense [`CardCpu`] side, no
/// [`Card`], no send, no `changes_only` and no [`Shadow::resend`]: what shaders store there by
/// address stays there (it was never brought back), and what title memory writes is merged into
/// the mapping by [`crate::memory`].
///
/// The copy's `start` is the buffer's GPU virtual address, not a title address: the directory
/// offsets and the heap's views are relative to it, and the CPU side's place in the copy is
/// `data + offset`. Its CPU side is read by memory's dword merge ([`crate::memory`] `bring` and
/// `take`): on a BAR host that is a CPU read of mapped VRAM (open question 9.7 of the phase-4
/// audit); the "title memory by address" report line (pages looked at, KB changed, ms in
/// bring-ups) is what the arena A/B reads.
fn by_address_one(host: &crate::host::Host, len: u64) -> Option<Arc<Shadow>> {
    let mapped_supported = host.mapped_card_memory();
    let room = host.video_memory().is_none_or(|[budget, used, ..]| crate::resource::card_copy_fits(budget, used, len));
    // The arena's room on the card is taken only when the mapped class is what will be asked
    // for; a buffer the host then refuses gives it back and takes the shared memory, as the
    // two-sided path does. (The pure [`arena_one_where`] makes the same choice, for its test.)
    let under_cap =
        arena_one_where(mapped_supported, room, true) == ArenaOne::Mapped && take_under(&ARENA_CARD_BYTES, len, arena_card_most());
    let want_mapped = arena_one_where(mapped_supported, room, under_cap) == ArenaOne::Mapped;
    let mapped = if want_mapped { host.mapped_card_buffer(len, true) } else { None };
    let (buffer, data, arena) = match mapped {
        Some((buffer, data)) => (buffer, data, Arena::OnCard),
        None => {
            if want_mapped {
                ARENA_CARD_BYTES.fetch_sub(len, Ordering::Relaxed);
            }
            let (buffer, data) = host.shared_buffer(len)?;
            ARENA_SPILLED_BYTES.fetch_add(len, Ordering::Relaxed);
            (buffer, data, Arena::Spilled)
        }
    };
    crate::host::name(&buffer, || format!("title memory by address: the arena's one buffer +{len:#x}"));
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() };
    let mut shadow = Shadow::new(buffer, data, gpu, gpu, len);
    shadow.window = true;
    shadow.arena_one = arena;
    Some(Arc::new(shadow))
}

/// Copies of title memory outside buffers, by (start, length).
static LOOSE: std::sync::RwLock<BTreeMap<(u64, u64), Arc<Shadow>>> = std::sync::RwLock::new(BTreeMap::new());

fn loose(address: u64, end: u64, unsized_ask: bool, any: bool) -> Option<Arc<Shadow>> {
    let (cell, _) = window_of(address, end, WINDOW);
    let named = named_window(address, end, unsized_ask, window(), reach());
    // Under the lock, with the handing out: see `let_go_idle`.
    let note = |shadow: &Shadow| {
        // (Read first: the lines are shared by all recording threads.)
        let now = crate::host::moment();
        let was = shadow.used.load(Ordering::Relaxed);
        if was != now {
            shadow.used.store(now, Ordering::Relaxed);
        }
        if shadow.asked[0].load(Ordering::Relaxed) > address {
            shadow.asked[0].fetch_min(address, Ordering::Relaxed);
        }
        if shadow.asked[1].load(Ordering::Relaxed) < end {
            shadow.asked[1].fetch_max(end, Ordering::Relaxed);
        }
        if unsized_ask {
            shadow.unsized_asks.fetch_add(1, Ordering::Relaxed);
        }
    };
    if reuse_windows() && !grow() {
        return window_for_ask(address, end, unsized_ask, &note);
    }
    if grow() {
        return grown(address, end, unsized_ask, &note);
    }
    // The window is there already (nearly always): readers share the lock.
    if !(unsized_ask && tails()) && !(any && fine() && !unsized_ask) {
        let map = LOOSE.read().unwrap_or_else(|e| e.into_inner());
        if let Some(shadow) = map.get(&named) {
            note(shadow);
            return Some(shadow.clone());
        }
    }
    let mut map = LOOSE.write().unwrap_or_else(|e| e.into_inner());
    let (start, len) = if unsized_ask && tails() {
        let there = map.range((cell, 0)..=(address, u64::MAX)).map(|(key, _)| *key);
        longest_tail(there, address, end, reach()).unwrap_or_else(|| tail_of(address, end, reach()))
    } else if any && (fine() || take_longer()) && !unsized_ask {
        // The windows that begin in the ask's cell at or below the ask (one
        // that begins in a cell below and reaches this far is passed over:
        // the ask then makes its own).
        let there = map.range((cell, 0)..=(address, u64::MAX)).map(|(key, _)| *key);
        let held = holder(there, address, end);
        if !fine()
            && let Some(held) = held
            && held != named
            && !map.contains_key(&named)
        {
            TAKEN[0].fetch_add(1, Ordering::Relaxed);
            TAKEN[1].fetch_add(named.1, Ordering::Relaxed);
        }
        held.unwrap_or(named)
    } else {
        named
    };
    if let Some(shadow) = map.get(&(start, len)) {
        note(shadow);
        return Some(shadow.clone());
    }
    let shadow = made_window(start, len)?;
    note(&shadow);
    map.insert((start, len), shadow.clone());
    Some(shadow)
}

/// Whether an ask is served by any window alive that holds its range (`VICTORY_WINDOW_REUSE=0`
/// turns it off; on by default since the 256 KiB grid measurement, design section 47): the
/// exact-name lookup only finds the window the ask's own grid cell makes, so the same title memory
/// asked from overlapping ranges lay in several copies (4,387 windows / 2,846 MB at world+55 s for
/// 1,011 MB ever asked). A window holds title memory; any window that holds the whole ask serves
/// it, once refreshed for the range.
pub(crate) fn reuse_windows() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    !*OFF.get_or_init(|| std::env::var_os("VICTORY_WINDOW_REUSE").is_some_and(|v| v == "0"))
}

/// Of `map`, the smallest window that starts at or below `address` and holds `[address, end)`; only
/// the 64 starts nearest the ask are looked at (a covering window further below is not searched for:
/// the ask makes its own).
fn covering_near(map: &BTreeMap<(u64, u64), Arc<Shadow>>, address: u64, end: u64) -> Option<Arc<Shadow>> {
    map.range(..=(address, u64::MAX))
        .rev()
        .take(64)
        .filter(|&(&(start, len), _)| start + len >= end)
        .map(|(_, shadow)| shadow.clone())
        .min_by_key(|s| s.len)
}

/// The window an ask gets with [`reuse_windows`]: the smallest live window that holds it, else the
/// window its grid names.
fn window_for_ask(address: u64, end: u64, unsized_ask: bool, note: &dyn Fn(&Shadow)) -> Option<Arc<Shadow>> {
    // An ask without a length reads from its address to its cell's end and `reach` past it: with the
    // tails asked for, its window begins at the ask's tail step, not at the cell's line (the finer
    // grid of section 50 is what makes the tail pay).
    let named = if unsized_ask && tails() { tail_of(address, end, reach()) } else { named_window(address, end, unsized_ask, window(), reach()) };
    {
        let map = LOOSE.read().unwrap_or_else(|e| e.into_inner());
        if let Some(shadow) = map.get(&named) {
            note(shadow);
            return Some(shadow.clone());
        }
        if let Some(shadow) = covering_near(&map, address, end) {
            note(&shadow);
            return Some(shadow);
        }
    }
    let mut map = LOOSE.write().unwrap_or_else(|e| e.into_inner());
    if let Some(shadow) = map.get(&named) {
        note(shadow);
        return Some(shadow.clone());
    }
    if let Some(shadow) = covering_near(&map, address, end) {
        note(&shadow);
        return Some(shadow);
    }
    let area = named;
    if let Some(shadow) = map.get(&area) {
        note(shadow);
        return Some(shadow.clone());
    }
    let shadow = made_window(area.0, area.1)?;
    note(&shadow);
    map.insert(area, shadow.clone());
    Some(shadow)
}

/// A window of title memory itself, by its title addresses, for [`crate::memory`]'s small title
/// buffers: what the builder stores in them comes back, so the copy must send title bytes up and
/// merge the card's writes back into title memory. A one-buffer arena's copy has no card side, no
/// send and no fetch by design (`by_address_one`), so a title page window must not be built by
/// `by_address` while the arenas are one-buffer: that mixed use (round-152 F1 of
/// `docs/research/s4-residual-audit.md`) keyed refresh/declare on a title address against a GPU-VA
/// span, dropping them. [`crate::memory`] calls this for its small-buffer branch under
/// `arena_one()`; the `VICTORY_ARENA_ONE=0` control keeps calling `by_address` as before.
pub(crate) fn window_page(start: u64, len: u64) -> Option<Arc<Shadow>> {
    made_window(start, len)
}

/// A new copy of the window `[start, start + len)` of title memory outside
/// buffers (not yet in [`LOOSE`]).
fn made_window(start: u64, len: u64) -> Option<Arc<Shadow>> {
    // In place, if asked for and the window's memory can be opened: the
    // window is the title's own memory, with nothing to copy.
    if let Some(placed) = crate::port::place_for(start, len, true).or_else(|| crate::inplace::place_for(start, len, true)) {
        let shadow = Arc::new(Shadow::placed(placed, start, len, true));
        remember_placed(&shadow);
        return Some(shadow);
    }
    // One buffer in the card's memory, filled by the CPU through the bus.
    if let Some((buffer, data)) = window_mapped_for(len) {
        crate::host::name(&buffer, || format!("title memory {start:#x}+{len:#x} mapped on the card"));
        // SAFETY: a live buffer.
        let gpu = unsafe { buffer.GetGPUVirtualAddress() };
        let mut shadow = Shadow::new(buffer, data, gpu, start, len);
        shadow.window = true;
        shadow.mapped = true;
        return Some(Arc::new(shadow));
    }
    // With room for windows on the card (`window_card_most`): shaders get a buffer there; the
    // CPU's side is the pre-state, made at the window's first declared shader write.
    let admission = window_admission(len);
    // The windows the policy refuses a device-local side would stay in system memory: place them
    // over the title's own backing when it can be opened (`crate::inplace::place_fallback`).
    if admission.is_err()
        && let Some(placed) = crate::inplace::place_fallback(start, len, true)
    {
        let shadow = Arc::new(Shadow::placed(placed, start, len, true));
        remember_placed(&shadow);
        return Some(shadow);
    }
    let sides = buffer_sides(len, window_card_for)?;
    let (buffer, data, carded_copy) = match sides {
        Sides::Card(buffer) => (buffer, std::ptr::null_mut(), true),
        Sides::One(buffer, data) => (buffer, data, false),
    };
    let card = carded_copy.then(|| {
        crate::host::name(&buffer, || format!("title memory {start:#x}+{len:#x} on the card"));
        PRE_STATE_NONE_BYTES.fetch_add(len, Ordering::Relaxed);
        PRE_STATE_NONE_COPIES.fetch_add(1, Ordering::Relaxed);
        tracing::info!(
            start = format_args!("{start:#x}"),
            len,
            "a window's host copy is in the card's memory with no CPU side yet: its pre-state is made at its first declared shader write"
        );
        Card {
            dense_side: std::sync::OnceLock::new(),
            before: std::sync::OnceLock::new(),
            before_lock: Mutex::new(()),
            dirty: Mutex::default(),
            sent: Mutex::default(),
            touched: Default::default(),
            me: std::sync::OnceLock::new(),
            size: len,
            arena: Arena::No,
        }
    });
    if card.is_none() { crate::host::name(&buffer, || format!("title memory {start:#x}+{len:#x}")); }
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() };
    tracing::debug!(
        start = format_args!("{start:#x}"),
        len,
        "loose memory copied to the host"
    );
    let mut shadow = Shadow::new(buffer, data, gpu, start, len);
    shadow.window = true;
    shadow.card = card;
    if crate::residency::class_of(&shadow.buffer) != crate::residency::HeapClass::DeviceLocal {
        shadow.fallback = (len, admission.err().unwrap_or(crate::residency::Fallback::AllocationFailed));
        crate::residency::fallback_add(shadow.fallback.0, shadow.fallback.1);
    }
    let shadow = Arc::new(shadow);
    if shadow.card.is_some() {
        carded(&shadow);
    }
    Some(shadow)
}

/// The window (start, end) that holds `[address, reach)` and the cell's
/// window `now` (start, bytes), on [`GROW_STEP`]s.
fn grown_extent(address: u64, reach: u64, now: Option<(u64, u64)>) -> (u64, u64) {
    let (from, to) = (address & !(GROW_STEP - 1), reach.next_multiple_of(GROW_STEP));
    match now {
        Some((start, len)) => (from.min(start), to.max(start + len)),
        None => (from, to),
    }
}

/// Of the windows in `map`, by (start, bytes), the one that begins in
/// `cell` at or below `address` and holds `[address, reach)`.
fn holding_in<T: Clone>(map: &BTreeMap<(u64, u64), T>, cell: u64, address: u64, reach: u64) -> Option<T> {
    map.range((cell, 0)..=(address, u64::MAX))
        .rev()
        .find(|&(&(start, len), _)| start <= address && start + len >= reach)
        .map(|(_, window)| window.clone())
}

/// The chain of the window that takes the place of `old`: those of `old`'s
/// chain `before` that are still held, then `old`.
fn chained<T>(before: &[std::sync::Weak<T>], old: &Arc<T>) -> Vec<std::sync::Weak<T>> {
    let mut chain = before.to_vec();
    chain.retain(|w| w.strong_count() > 0);
    chain.push(Arc::downgrade(old));
    chain
}

/// Where an ask ending at `end` in `cell` reads to. An ask without a length
/// reads from its address to its cell's end and `reach` bytes past it, as
/// its window does without [`grow`] ([`unsized_window`]).
fn grow_reach(cell: u64, end: u64, unsized_ask: bool, reach: u64) -> u64 {
    if unsized_ask { end.max(cell + WINDOW + reach) } else { end }
}

/// [`loose`] with [`grow`]: the window of the ask's cell, grown first if it
/// does not hold the ask.
fn grown(address: u64, end: u64, unsized_ask: bool, note: &dyn Fn(&Shadow)) -> Option<Arc<Shadow>> {
    let (cell, _) = window_of(address, end, WINDOW);
    let reach = grow_reach(cell, end, unsized_ask, reach());
    // The window that begins in the cell, if it holds the ask. Not one of
    // the cell below that reaches this far: `find` would give that one until
    // the cell has a window of its own and this one from then on, and a slot
    // made on the first would show a window nothing brings up to date (it
    // was not taken over). One window per cell, changed only by a takeover;
    // memory at a cell's line may be in two windows.
    if let Some(shadow) = holding_in(&LOOSE.read().unwrap_or_else(|e| e.into_inner()), cell, address, reach) {
        note(&shadow);
        return Some(shadow);
    }
    let mut map = LOOSE.write().unwrap_or_else(|e| e.into_inner());
    if let Some(shadow) = holding_in(&map, cell, address, reach) {
        note(&shadow);
        return Some(shadow);
    }
    // The cell's window now (one at most begins in a cell), which the new
    // one takes in.
    let now = map.range((cell, 0)..(cell + WINDOW, 0)).next().map(|(&key, shadow)| (key, shadow.clone()));
    let (from, to) = grown_extent(address, reach, now.as_ref().map(|(key, _)| *key));
    let shadow = made_window(from, to - from)?;
    if let Some((key, old)) = now {
        use windows::core::Interface;
        map.remove(&key);
        // A copy, not taken: a thread that got `old` from `find` before
        // this may still bring it up to date, and must forward to them.
        let before = chained(&old.before_me.lock().unwrap_or_else(|e| e.into_inner()), &old);
        *shadow.before_me.lock().unwrap_or_else(|e| e.into_inner()) = before;
        if !old.taken_over.swap(true, Ordering::Relaxed) {
            let mut taken = TAKEN_OVER.write().unwrap_or_else(|e| e.into_inner());
            taken.insert(old.buffer.as_raw() as usize, old.clone());
            TAKEN_OVER_N.store(taken.len() as u64, Ordering::Relaxed);
        }
        shadow.asked[0].fetch_min(old.asked[0].load(Ordering::Relaxed), Ordering::Relaxed);
        shadow.asked[1].fetch_max(old.asked[1].load(Ordering::Relaxed), Ordering::Relaxed);
        shadow.unsized_asks.fetch_add(old.unsized_asks.load(Ordering::Relaxed), Ordering::Relaxed);
        GROWN[0].fetch_add(1, Ordering::Relaxed);
    }
    note(&shadow);
    map.insert((from, to - from), shadow.clone());
    Some(shadow)
}

/// Minimum bucket size for recycled [`exact`] buffers: D3D12 committed
/// resources already align to 64 KiB in virtual and physical memory, so
/// rounding small views up lets all views up to 64 KiB share one bucket at no
/// extra RAM cost.
const EXACT_MIN_ALLOC: u64 = 64 << 10;
/// Largest view length [`exact`] accepts.
const EXACT_MOST: u64 = 64 << 20;
/// Cached exact views before throttled pruning begins.
const EXACT_MANY: usize = 256;
/// Frames an unreferenced exact view stays cached before moving to quarantine.
const EXACT_IDLE_FRAMES: u64 = 2;
/// Additional frames an evicted exact buffer stays in quarantine before reuse
/// (on top of waiting for all GPU submissions started or queued at eviction).
const EXACT_QUARANTINE_FRAMES: u64 = 2;

/// Power-of-two host allocation size for a pooled [`exact`] view of `len` bytes.
fn exact_bucket(len: u64) -> u64 {
    len.max(EXACT_MIN_ALLOC).next_power_of_two().min(EXACT_MOST)
}

/// Host allocation size [`exact`] uses for `len` bytes under the current
/// pooling policy (`exact_bucket(len)` when pooled, `len.next_multiple_of(256)`
/// when `VICTORY_EXACT_POOL_MB=0`).
#[cfg(test)]
pub(crate) fn exact_alloc_size(len: u64) -> u64 {
    if exact_pool_limit() > 0 {
        exact_bucket(len)
    } else {
        len.next_multiple_of(256)
    }
}

/// Byte budget for quarantined + ready recycled buffers in [`exact`]
/// (`VICTORY_EXACT_POOL_MB`; `0` disables pooling and bucket rounding; unset
/// defaults to 64 MiB on a small host, 256 MiB under limited host RAM, else
/// 320 MiB — a small host's L0 must not fill what Windows lets the card
/// share, issue #1520).
fn exact_pool_limit_from(small_ram: bool, limited_ram: bool, override_mb: Option<u64>) -> u64 {
    match override_mb {
        Some(mb) => mb.saturating_mul(1 << 20),
        None if small_ram => 64 << 20,
        None if limited_ram => 256 << 20,
        None => 320 << 20,
    }
}

fn exact_pool_limit() -> u64 {
    static LIMIT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| {
        let asked = std::env::var("VICTORY_EXACT_POOL_MB")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok());
        exact_pool_limit_from(crate::residency::small_host_ram(), crate::residency::limited_host_ram(), asked)
    })
}

/// An evicted buffer waiting for both frame lag and GPU submission retirement
/// before re-entering the ready pool.
struct Quarantined<B> {
    evicted_frame: u64,
    retired_sub: u64,
    bucket: u64,
    item: B,
}

/// Quarantined and ready-to-reuse buffers for [`exact`], bounded by a byte
/// budget across both stages.
struct ExactPool<B> {
    quarantine: std::collections::VecDeque<Quarantined<B>>,
    ready: BTreeMap<u64, Vec<B>>,
    bytes: u64,
}

impl<B> ExactPool<B> {
    const fn new() -> Self {
        Self {
            quarantine: std::collections::VecDeque::new(),
            ready: BTreeMap::new(),
            bytes: 0,
        }
    }

    /// Moves quarantined buffers whose frame quarantine AND GPU submissions
    /// have both completed into the ready pool.
    fn graduate(&mut self, now_frame: u64, finished_sub: u64) {
        while let Some(front) = self.quarantine.front() {
            if now_frame < front.evicted_frame.saturating_add(EXACT_QUARANTINE_FRAMES)
                || finished_sub < front.retired_sub
            {
                break;
            }
            if let Some(done) = self.quarantine.pop_front() {
                self.ready.entry(done.bucket).or_default().push(done.item);
            }
        }
    }

    /// Places a newly evicted buffer into quarantine if `limit` allows; returns
    /// `Err(item)` if the pool is at capacity (caller must retire it).
    fn push_quarantine(
        &mut self,
        evicted_frame: u64,
        retired_sub: u64,
        bucket: u64,
        item: B,
        limit: u64,
    ) -> Result<(), B> {
        if self.bytes.saturating_add(bucket) > limit {
            return Err(item);
        }
        self.bytes += bucket;
        self.quarantine.push_back(Quarantined {
            evicted_frame,
            retired_sub,
            bucket,
            item,
        });
        Ok(())
    }

    /// Returns a buffer that was never exposed to any GPU command (e.g. lost an
    /// insert race) directly to the ready pool if `limit` allows.
    fn push_ready(&mut self, bucket: u64, item: B, limit: u64) -> Result<(), B> {
        if self.bytes.saturating_add(bucket) > limit {
            return Err(item);
        }
        self.bytes += bucket;
        self.ready.entry(bucket).or_default().push(item);
        Ok(())
    }

    /// Pops a ready buffer of exact `bucket` bytes after graduating eligible
    /// quarantined entries.
    fn pop_ready(&mut self, bucket: u64, now_frame: u64, finished_sub: u64) -> Option<B> {
        self.graduate(now_frame, finished_sub);
        let item = self.ready.get_mut(&bucket).and_then(Vec::pop)?;
        self.bytes = self.bytes.saturating_sub(bucket);
        Some(item)
    }

    /// Drains all already-retired ready buffers (used under host memory
    /// pressure), leaving still-quarantined entries safely untouched.
    fn drain_ready(&mut self) -> Vec<B> {
        let mut drained = Vec::new();
        for (bucket, items) in std::mem::take(&mut self.ready) {
            self.bytes = self.bytes.saturating_sub(bucket.saturating_mul(items.len() as u64));
            drained.extend(items);
        }
        drained
    }

    fn quarantined_count(&self) -> usize {
        self.quarantine.len()
    }
}

/// Persistently mapped host buffer held inside [`ExactPool`].
struct RecycledBuffer {
    buffer: ID3D12Resource,
    /// Persistent CPU write-back mapping of `buffer`, valid while `buffer` lives.
    data: usize,
    /// Upper bound of bytes previously touched in this buffer (`<= bucket`),
    /// zeroed before the buffer is handed out for a new view.
    dirty_len: u64,
}

/// Resets `pruning` to `false` even if a sweep unwinds.
struct PruneGuard<'a>(&'a std::sync::atomic::AtomicBool);

impl Drop for PruneGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Tuning knobs for an [`ExactStore`] lookup.
#[derive(Clone, Copy)]
struct ExactPolicy {
    many: usize,
    pool_limit: u64,
    count_global: bool,
}

/// Lock-stratified cache and quarantined buffer pool for [`exact`]:
/// - Read hits take only `map.read()` (no serialization across list threads).
/// - `map` and `pool` are never held simultaneously (deadlock-free).
/// - D3D12 buffer creation (`shared_buffer`) and overflow retirement run
///   outside every lock.
/// - GPU retirement watermarks are sampled after evicting entries from `map`,
///   so submissions started before eviction cannot race past quarantine.
struct ExactStore {
    map: RwLock<BTreeMap<(u64, u64), (Arc<Shadow>, AtomicU64)>>,
    pool: Mutex<ExactPool<RecycledBuffer>>,
    count: std::sync::atomic::AtomicUsize,
    tick: AtomicU64,
    next_prune: AtomicU64,
    pruning: std::sync::atomic::AtomicBool,
    /// `[asked, newly_allocated, recycled_from_pool]` since the last frame line.
    stats: [AtomicU64; 3],
}

impl ExactStore {
    const fn new() -> Self {
        Self {
            map: RwLock::new(BTreeMap::new()),
            pool: Mutex::new(ExactPool::new()),
            count: std::sync::atomic::AtomicUsize::new(0),
            tick: AtomicU64::new(0),
            next_prune: AtomicU64::new(0),
            pruning: std::sync::atomic::AtomicBool::new(false),
            stats: [const { AtomicU64::new(0) }; 3],
        }
    }

    /// Evicts idle, unreferenced entries from `map` (at most one thread at a
    /// time, throttled by `next_prune`), sampling the GPU retirement watermark
    /// after removal so submissions begun before eviction are covered, then
    /// moving entries into quarantine up to `policy.pool_limit` and retiring
    /// any overflow outside all locks.
    fn maybe_prune(
        &self,
        now_tick: u64,
        now_frame: u64,
        policy: ExactPolicy,
        sample_retired: impl FnOnce() -> u64,
    ) {
        if self.count.load(Ordering::Relaxed) < policy.many
            || now_tick < self.next_prune.load(Ordering::Relaxed)
            || self
                .pruning
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
                .is_err()
        {
            return;
        }
        let _guard = PruneGuard(&self.pruning);
        let dead: Vec<Arc<Shadow>> = {
            let mut map = self.map.write().unwrap_or_else(|e| e.into_inner());
            if map.len() < policy.many {
                self.count.store(map.len(), Ordering::Relaxed);
                return;
            }
            let keys: Vec<(u64, u64)> = map
                .iter()
                .filter_map(|(&key, (shadow, last_frame))| {
                    let idle = now_frame
                        >= last_frame.load(Ordering::Relaxed).saturating_add(EXACT_IDLE_FRAMES);
                    (idle
                        && Arc::strong_count(shadow) == 1
                        && crate::host::references(&shadow.buffer) == 1)
                        .then_some(key)
                })
                .collect();
            let mut removed = Vec::with_capacity(keys.len());
            for key in keys {
                if let Some((shadow, _)) = map.remove(&key) {
                    removed.push(shadow);
                }
            }
            let remaining = map.len();
            self.count.store(remaining, Ordering::Relaxed);
            let step = (remaining as u64 / 2).max(policy.many as u64);
            self.next_prune.store(now_tick.saturating_add(step), Ordering::Relaxed);
            removed
        };
        if dead.is_empty() {
            return;
        }
        // Sample after `map.remove` + write-lock release so no lookup can hand
        // out any entry in `dead` again and any submission begun in between is
        // included in `retired_sub`.
        let retired_sub = sample_retired();
        let mut to_retire: Vec<Arc<Shadow>> = Vec::new();
        if policy.pool_limit > 0 {
            let mut pool = self.pool.lock().unwrap_or_else(|e| e.into_inner());
            for shadow in dead {
                let bucket = exact_bucket(shadow.len);
                let dirty_len = shadow.len.next_multiple_of(256).min(bucket);
                if pool.bytes.saturating_add(bucket) <= policy.pool_limit {
                    let recycled = RecycledBuffer {
                        buffer: shadow.buffer.clone(),
                        data: shadow.data() as usize,
                        dirty_len,
                    };
                    drop(shadow);
                    let _ = pool.push_quarantine(
                        now_frame,
                        retired_sub,
                        bucket,
                        recycled,
                        policy.pool_limit,
                    );
                } else {
                    to_retire.push(shadow);
                }
            }
        } else {
            to_retire = dead;
        }
        for shadow in to_retire {
            crate::host::retire(shadow);
        }
    }

    fn get_or_create(
        &self,
        address: u64,
        len: u64,
        now_frame: u64,
        policy: ExactPolicy,
        sample_retired: impl FnOnce() -> u64,
        finished_sub: impl FnOnce() -> u64,
    ) -> Option<Arc<Shadow>> {
        if len == 0 || len > EXACT_MOST || !address.is_multiple_of(4) {
            return None;
        }
        self.stats[0].fetch_add(1, Ordering::Relaxed);

        // Fast path: concurrent read hits take only the shared lock.
        {
            let map = self.map.read().unwrap_or_else(|e| e.into_inner());
            if let Some((shadow, last_frame)) = map.get(&(address, len)) {
                last_frame.store(now_frame, Ordering::Relaxed);
                shadow.used.store(crate::host::moment(), Ordering::Relaxed);
                return Some(shadow.clone());
            }
        }

        let alloc_size = if policy.pool_limit > 0 {
            exact_bucket(len)
        } else {
            len.next_multiple_of(256)
        };
        let now_tick = self.tick.fetch_add(1, Ordering::Relaxed) + 1;
        self.maybe_prune(now_tick, now_frame, policy, sample_retired);

        let pooled = if policy.pool_limit > 0 {
            let mut pool = self.pool.lock().unwrap_or_else(|e| e.into_inner());
            pool.pop_ready(alloc_size, now_frame, finished_sub())
        } else {
            None
        };

        let (shadow, from_pool) = if let Some(recycled) = pooled {
            let data = recycled.data as *mut u8;
            if recycled.dirty_len > 0 {
                let clear = (recycled.dirty_len as usize).min(alloc_size as usize);
                // SAFETY: `data` is persistently mapped for `alloc_size` bytes
                // and this buffer graduated past frame quarantine and GPU
                // submission completion with no remaining references.
                unsafe { std::ptr::write_bytes(data, 0, clear) };
            }
            crate::host::name(&recycled.buffer, || format!("title view {address:#x}+{len:#x}"));
            // SAFETY: a live buffer recycled after GPU retirement.
            let gpu = unsafe { recycled.buffer.GetGPUVirtualAddress() };
            (Arc::new(Shadow::new(recycled.buffer, data, gpu, address, len)), true)
        } else {
            // Allocate completely outside all locks so list threads never
            // serialize on D3D12 resource creation.
            let (buffer, data) = host()?.shared_buffer(alloc_size)?;
            crate::host::name(&buffer, || format!("title view {address:#x}+{len:#x}"));
            // SAFETY: a live buffer.
            let gpu = unsafe { buffer.GetGPUVirtualAddress() };
            (Arc::new(Shadow::new(buffer, data, gpu, address, len)), false)
        };

        let mut lost_race: Option<Arc<Shadow>> = None;
        let out = {
            let mut map = self.map.write().unwrap_or_else(|e| e.into_inner());
            if let Some((existing, last_frame)) = map.get(&(address, len)) {
                last_frame.store(now_frame, Ordering::Relaxed);
                existing.used.store(crate::host::moment(), Ordering::Relaxed);
                lost_race = Some(shadow);
                existing.clone()
            } else {
                map.insert((address, len), (shadow.clone(), AtomicU64::new(now_frame)));
                self.count.store(map.len(), Ordering::Relaxed);
                if from_pool {
                    self.stats[2].fetch_add(1, Ordering::Relaxed);
                } else {
                    self.stats[1].fetch_add(1, Ordering::Relaxed);
                    if policy.count_global {
                        OWN_MADE.fetch_add(1, Ordering::Relaxed);
                    }
                }
                shadow
            }
        };

        if let Some(unused) = lost_race {
            // Never seen by any GPU command: return directly to the ready pool
            // (already zeroed), or drop outside locks if the pool is full.
            if policy.pool_limit > 0 {
                let mut pool = self.pool.lock().unwrap_or_else(|e| e.into_inner());
                if pool.bytes.saturating_add(alloc_size) <= policy.pool_limit {
                    let recycled = RecycledBuffer {
                        buffer: unused.buffer.clone(),
                        data: unused.data() as usize,
                        dirty_len: 0,
                    };
                    drop(unused);
                    let _ = pool.push_ready(alloc_size, recycled, policy.pool_limit);
                } else {
                    drop(pool);
                    drop(unused);
                }
            } else {
                drop(unused);
            }
        }

        Some(out)
    }

    /// Graduates retired entries and, under host memory pressure, drops ready
    /// pooled buffers outside the lock to return RAM to the OS.
    fn trim(&self, now_frame: u64, finished_sub: u64, pressured: bool) {
        let drained = {
            let mut pool = self.pool.lock().unwrap_or_else(|e| e.into_inner());
            pool.graduate(now_frame, finished_sub);
            if pressured {
                pool.drain_ready()
            } else {
                Vec::new()
            }
        };
        drop(drained);
    }

    fn snapshot(&self) -> (usize, usize, u64) {
        let kept = self.count.load(Ordering::Relaxed);
        let pool = self.pool.lock().unwrap_or_else(|e| e.into_inner());
        (kept, pool.quarantined_count(), pool.bytes)
    }
}

/// Copies of single buffer views' own bytes ([`exact`]), with concurrent read
/// lookup and a GPU-quarantined recycling pool.
static EXACT: ExactStore = ExactStore::new();

/// Called by [`let_go_idle`] during the once-per-second submission sweep.
fn trim_exact_pool(pressured: bool) {
    let (_, finished_sub) = crate::host::submissions();
    EXACT.trim(crate::frame::current(), finished_sub, pressured);
}

/// A copy of the title memory `[address, address + len)` that starts at
/// `address` itself: for a buffer view whose bytes do not start on an
/// element of the copy its buffer has (`descriptor/host.rs` `view_home`).
/// A host view counts its first element from its buffer's start; a console
/// view starts at any address, and the title places views at ring
/// positions inside its big GPU heap. Such a view was refused and its slot
/// read zeros ("buffer view not on an element of its host copy", in every
/// run; upstream VIctory 86a5ed6 found its meshlet culling constants and
/// colour-bake parameter blocks among them and gives each a copy of its
/// own bytes, as here).
///
/// The copy is brought up to date and written back like any other (a list
/// refreshes the copy its view's slot shows, `buffer_copy`). Kept by
/// (start, bytes) for as long as a list or a slot holds it; idle entries are
/// pruned periodically into a GPU-quarantined power-of-two pool so ring-buffer
/// turnover reuses host buffers without per-frame D3D12 allocations.
pub(crate) fn exact(address: u64, len: u64) -> Option<Arc<Shadow>> {
    EXACT.get_or_create(
        address,
        len,
        crate::frame::current(),
        ExactPolicy {
            many: EXACT_MANY,
            pool_limit: exact_pool_limit(),
            count_global: true,
        },
        || {
            let (started, _) = crate::host::submissions();
            started.saturating_add(crate::queue::queued())
        },
        || crate::host::submissions().1,
    )
}

/// Copies of single views' bytes made since the start.
pub(crate) static OWN_MADE: AtomicU64 = AtomicU64::new(0);

/// With the frame line: the buffer views that got a copy of their own
/// bytes ([`exact`]), per frame over `frames`, and the copies kept/pooled now.
/// Nothing while there are none.
pub(crate) fn exact_line(frames: f64) {
    let [asked, made, reused] = [0, 1, 2].map(|i| EXACT.stats[i].swap(0, Ordering::Relaxed));
    if asked == 0 {
        return;
    }
    let (kept, quarantined, pooled_bytes) = EXACT.snapshot();
    tracing::info!(
        "buffer views off their copy's elements (they were refused and read zeros; VICTORY_VIEW_BYTES=0 refuses them again): \
         {:.1} asked for per frame, {:.1} new + {:.1} recycled copies per frame, {kept} kept ({quarantined} quarantined, {} MiB pooled)",
        asked as f64 / frames,
        made as f64 / frames,
        reused as f64 / frames,
        pooled_bytes >> 20,
    );
}

#[cfg(test)]
mod write_combined_tests {
    use super::{is_write_combined, title_memory_write_combined, wc_bar_allowed, write_combined_freed};

    #[test]
    fn bar_obeys_write_back_policy_unless_legacy_mode_is_selected() {
        let min = 1 << 20;
        assert!(!wc_bar_allowed(None, Some(min), min));
        assert!(!wc_bar_allowed(Some("0"), Some(min), min));
        assert!(!wc_bar_allowed(Some("1"), None, min));
        assert!(!wc_bar_allowed(Some("1"), Some(min), min - 1));
        assert!(wc_bar_allowed(Some("1"), Some(min), min));
        assert!(wc_bar_allowed(Some("1"), Some(0), 4));
        assert!(wc_bar_allowed(Some("2"), None, 4));
        assert!(wc_bar_allowed(Some("2"), Some(min), 4));
    }

    /// A copy counts as write-combined only inside one such region, and not
    /// after the region is let go (part of it or the whole allocation).
    #[test]
    fn write_combined_regions() {
        // Addresses of their own: other tests share the registry.
        let base = 0x7f00_0000_0000usize;
        title_memory_write_combined(base, 0x100_0000);
        assert!(is_write_combined(base as u64, 0x1000));
        assert!(is_write_combined(base as u64 + 0xff_f000, 0x1000));
        assert!(
            !is_write_combined(base as u64 + 0xff_f000, 0x2000),
            "past its end"
        );
        assert!(
            !is_write_combined(base as u64 - 0x1000, 0x2000),
            "before its start"
        );
        write_combined_freed(base + 0x10_0000, 0x1000);
        assert!(
            !is_write_combined(base as u64, 0x1000),
            "part of it decommitted"
        );
        let other = base + 0x1000_0000;
        title_memory_write_combined(other, 0x10_0000);
        write_combined_freed(other, 0);
        assert!(
            !is_write_combined(other as u64, 0x1000),
            "the allocation released"
        );
    }
}

#[cfg(test)]
mod gpu_readonly_tests {
    use super::{
        gpu_readonly_freed, overlaps_gpu_readonly, title_memory_gpu_readonly, title_memory_gpu_writable,
        writable_subranges,
    };

    /// Simulates a single placed buffer spanning a GPU-read-only CPU constant
    /// ring followed by GPU-read-write pools: subtracting GPU-read-only pages
    /// keeps only the writable suffix.
    #[test]
    fn clips_gpu_readonly_prefix_and_keeps_writable_suffix() {
        let base = 0x7e10_0000_0000usize;
        let ro_len = 0x0100_0000usize; // 16 MiB GPU-read-only constant ring
        let rw_len = 0x09e0_0000usize; // ~158 MiB GPU-writable pools
        let total = (ro_len + rw_len) as u64;

        title_memory_gpu_readonly(base, ro_len);
        title_memory_gpu_writable(base + ro_len, rw_len);

        assert_eq!(
            writable_subranges(base as u64, total),
            Some(vec![((base + ro_len) as u64, base as u64 + total)])
        );
        assert!(overlaps_gpu_readonly(base as u64, 0x1000));
        assert!(overlaps_gpu_readonly((base + ro_len - 0x1000) as u64, 0x2000));
        assert!(!overlaps_gpu_readonly((base + ro_len) as u64, 0x1000));
        assert_eq!(writable_subranges((base + ro_len) as u64, rw_len as u64), None);

        gpu_readonly_freed(base, ro_len + rw_len);
        assert_eq!(writable_subranges(base as u64, total), None);
    }

    /// Middle holes split into two writable ranges, wholly read-only ranges
    /// return an empty list, and disjoint ranges take the fast `None` path.
    #[test]
    fn splits_middle_hole_suffix_and_whole_ro() {
        let base = 0x7e20_0000_0000usize;
        title_memory_gpu_readonly(base + 0x2_0000, 0x3_0000);

        // Wholly inside RO.
        assert_eq!(writable_subranges((base + 0x2_0000) as u64, 0x3_0000), Some(vec![]));
        assert_eq!(writable_subranges((base + 0x3_0000) as u64, 0x1_0000), Some(vec![]));

        // Middle RO hole splits into two writable halves.
        assert_eq!(
            writable_subranges(base as u64, 0x8_0000),
            Some(vec![
                (base as u64, (base + 0x2_0000) as u64),
                ((base + 0x5_0000) as u64, (base + 0x8_0000) as u64),
            ])
        );

        // Suffix RO leaves prefix only.
        assert_eq!(
            writable_subranges(base as u64, 0x4_0000),
            Some(vec![(base as u64, (base + 0x2_0000) as u64)])
        );

        // Disjoint ranges before and after take the fast None path.
        assert_eq!(writable_subranges(base as u64, 0x2_0000), None);
        assert_eq!(writable_subranges((base + 0x5_0000) as u64, 0x3_0000), None);

        gpu_readonly_freed(base + 0x2_0000, 0);
        assert!(!overlaps_gpu_readonly((base + 0x2_0000) as u64, 0x3_0000));
    }

    /// Adjacent/overlapping read-only intervals merge, and marking a sub-range
    /// writable splits or clears them cleanly.
    #[test]
    fn merges_and_splits_gpu_readonly_intervals() {
        let base = 0x7e30_0000_0000usize;
        title_memory_gpu_readonly(base, 0x2_0000);
        title_memory_gpu_readonly(base + 0x2_0000, 0x2_0000); // adjacent
        title_memory_gpu_readonly(base + 0x3_0000, 0x3_0000); // overlapping -> [0..0x6_0000)

        assert_eq!(writable_subranges(base as u64, 0x6_0000), Some(vec![]));

        // Carve out [0x2_0000..0x4_0000) as writable.
        title_memory_gpu_writable(base + 0x2_0000, 0x2_0000);
        assert_eq!(
            writable_subranges(base as u64, 0x6_0000),
            Some(vec![((base + 0x2_0000) as u64, (base + 0x4_0000) as u64)])
        );
        assert!(overlaps_gpu_readonly(base as u64, 0x1_0000));
        assert!(!overlaps_gpu_readonly((base + 0x2_0000) as u64, 0x2_0000));
        assert!(overlaps_gpu_readonly((base + 0x5_0000) as u64, 0x1_0000));

        // Clean up both halves.
        gpu_readonly_freed(base, 0x6_0000);
        assert!(!overlaps_gpu_readonly(base as u64, 0x6_0000));
    }

    /// A zero-length `MEM_RELEASE` at a reservation's base (`title_memory_freed(base, 0)`)
    /// resolves the live allocation extent via `VirtualQuery` and clears GPU-read-only
    /// sub-ranges inside the reservation (both interior sub-ranges and split tails),
    /// without disturbing a separate reservation.
    #[test]
    fn zero_length_release_clears_readonly_range_inside_reservation() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, PAGE_READWRITE, VirtualAlloc, VirtualFree,
        };
        let total = 0x4_0000usize;
        // SAFETY: reserving and committing private test pages, freed before return.
        let base_ptr = unsafe { VirtualAlloc(std::ptr::null(), total, MEM_RESERVE, PAGE_NOACCESS) };
        assert!(!base_ptr.is_null());
        let base = base_ptr as usize;
        // Commit an interior region so the reservation spans multiple VAD sub-regions.
        let inner = base + 0x1_0000;
        let committed = unsafe { VirtualAlloc(inner as *const _, 0x1_0000, MEM_COMMIT, PAGE_READWRITE) };
        assert!(!committed.is_null());

        let other_ptr = unsafe { VirtualAlloc(std::ptr::null(), 0x2_0000, MEM_RESERVE, PAGE_NOACCESS) };
        assert!(!other_ptr.is_null());
        let other = other_ptr as usize;

        // Interior RO sub-range + split tail inside `base`, plus an unrelated reservation `other`.
        title_memory_gpu_readonly(inner, 0x3_0000);
        title_memory_gpu_writable(base + 0x2_0000, 0x1_0000); // leaves [inner..+64K) and [base+0x3_0000..+64K)
        title_memory_gpu_readonly(other, 0x1_0000);

        assert_eq!(writable_subranges(inner as u64, 0x1_0000), Some(vec![]));
        assert_eq!(writable_subranges((base + 0x3_0000) as u64, 0x1_0000), Some(vec![]));
        assert_eq!(writable_subranges(other as u64, 0x1_0000), Some(vec![]));

        // Release `base` with len == 0 (before VirtualFree, as `title_virtual_free` does).
        crate::watch::title_memory_freed(base, 0);
        // SAFETY: releasing our test reservation.
        assert_ne!(unsafe { VirtualFree(base_ptr, 0, MEM_RELEASE) }, 0);

        assert_eq!(
            writable_subranges(inner as u64, 0x1_0000),
            None,
            "interior RO range must be cleared on zero-length release"
        );
        assert_eq!(
            writable_subranges((base + 0x3_0000) as u64, 0x1_0000),
            None,
            "split RO tail inside reservation must be cleared on zero-length release"
        );
        assert_eq!(
            writable_subranges(other as u64, 0x1_0000),
            Some(vec![]),
            "unrelated reservation must remain tracked"
        );

        crate::watch::title_memory_freed(other, 0);
        // SAFETY: releasing our second test reservation.
        assert_ne!(unsafe { VirtualFree(other_ptr, 0, MEM_RELEASE) }, 0);
        assert_eq!(writable_subranges(other as u64, 0x1_0000), None);
    }
}

#[cfg(test)]
mod window_tests {
    use super::{
        GROW_STEP, WINDOW, chained, cover, default_card_limits_mb, grid, grow_reach, grown_extent, holder, holding_in,
        longest_tail, named_window, overlap, reach_of, resolve_card_limits, tail_of, trim, unsized_window,
        window_of,
    };
    use std::collections::BTreeMap;
    use std::sync::{Arc, Weak};

    /// A growing window holds what was asked on 256 KiB steps, takes in the
    /// cell's window it replaces, and reaches the cell's end for an ask
    /// without a length (whose reach the caller makes the cell's end).
    #[test]
    fn grown_windows_hold_the_asks_and_what_was_there() {
        let cell = 0xd_1200_0000u64;
        assert_eq!(GROW_STEP, 256 << 10);
        // First ask, with a length: its steps only.
        assert_eq!(grown_extent(cell + 0x5_1000, cell + 0x5_2000, None), (cell + 0x4_0000, cell + 0x8_0000));
        // A later ask below it: the new window runs from it to the old one's end.
        let now = Some((cell + 0x4_0000, 0x4_0000));
        assert_eq!(grown_extent(cell + 0x1_0000, cell + 0x1_0100, now), (cell, cell + 0x8_0000));
        // An ask without a length: to the cell's end.
        assert_eq!(grown_extent(cell + 0x30_0000, cell + WINDOW, now), (cell + 0x4_0000, cell + WINDOW));
        // An ask that runs into the next cell keeps going past it.
        assert_eq!(grown_extent(cell + 0x3f_0000, cell + WINDOW + 0x100, None), (cell + 0x3c_0000, cell + WINDOW + GROW_STEP));
    }

    /// Only the window that begins in the ask's cell is given, even when one
    /// of the cell below reaches far enough to hold the ask.
    #[test]
    fn a_window_of_the_cell_below_does_not_hold_the_ask() {
        let cell = 0xd_1200_0000u64;
        // From the cell below, to 512 KiB into this one.
        let map = BTreeMap::from([((cell - 0x4_0000, 0xc_0000), 1u32)]);
        assert_eq!(holding_in(&map, cell, cell + 0x1_0000, cell + 0x2_0000), None);
    }

    #[test]
    fn the_cells_window_holds_an_ask_only_up_to_its_end() {
        let cell = 0xd_1200_0000u64;
        let map = BTreeMap::from([((cell + 0x4_0000, 0x4_0000), 2u32)]);
        assert_eq!(holding_in(&map, cell, cell + 0x5_0000, cell + 0x6_0000), Some(2));
        // To its last byte, and from its first.
        assert_eq!(holding_in(&map, cell, cell + 0x4_0000, cell + 0x8_0000), Some(2));
        // Past its end.
        assert_eq!(holding_in(&map, cell, cell + 0x7_0000, cell + 0x8_0001), None);
        // Below its start.
        assert_eq!(holding_in(&map, cell, cell + 0x3_0000, cell + 0x5_0000), None);
    }

    /// An ask without a length reaches the cell's end: the cell's window that
    /// already goes past it holds the ask.
    #[test]
    fn a_window_past_the_cells_end_holds_an_ask_without_a_length() {
        let cell = 0xd_1200_0000u64;
        let map = BTreeMap::from([((cell + 0x3c_0000, 0x8_0000), 3u32)]);
        assert_eq!(holding_in(&map, cell, cell + 0x3d_0000, cell + WINDOW), Some(3));
    }

    /// W1, then W2 for an ask above it, then W3 for one below: each new
    /// window holds the one it takes the place of.
    #[test]
    fn each_grown_window_holds_the_one_before() {
        let cell = 0xd_1200_0000u64;
        let bytes = |(from, to): (u64, u64)| (from, to - from);
        let holds = |(from, to): (u64, u64), (start, len): (u64, u64)| from <= start && to >= start + len;
        let first = grown_extent(cell + 0x11_0000, cell + 0x12_0000, None);
        assert_eq!(first, (cell + 0x10_0000, cell + 0x14_0000));
        let second = grown_extent(cell + 0x21_0000, cell + 0x22_0000, Some(bytes(first)));
        assert_eq!(second, (cell + 0x10_0000, cell + 0x24_0000));
        assert!(holds(second, bytes(first)));
        let third = grown_extent(cell + 0x5_0000, cell + 0x6_0000, Some(bytes(second)));
        assert_eq!(third, (cell + 0x4_0000, cell + 0x24_0000));
        assert!(holds(third, bytes(second)));
        assert!(holds(third, bytes(first)));
    }

    /// An ask without a length reads past its cell by the reach: the grown
    /// window holds what its window holds without `grow`, so a vertex block
    /// that begins near the cell's end is not cut off.
    #[test]
    fn a_grown_window_for_an_ask_without_a_length_holds_the_reach() {
        let cell = 0xd_1200_0000u64;
        let reach = 2 << 20;
        let ask = cell + 0x3e_0000;
        let to = grow_reach(cell, ask + 1, true, reach);
        assert_eq!(to, cell + WINDOW + reach);
        let (from, end) = grown_extent(ask, to, None);
        let (start, bytes) = unsized_window(ask, reach);
        assert!(from >= start && end == start + bytes, "{from:#x}..{end:#x}");
        // Reach 0: to the cell's end, as before the reach.
        assert_eq!(grow_reach(cell, ask + 1, true, 0), cell + WINDOW);
        // An ask with a length reads what it asked for.
        assert_eq!(grow_reach(cell, ask + 0x100, false, reach), ask + 0x100);
    }

    #[test]
    fn overlap_is_the_part_both_ranges_have() {
        // Against [0x1000, 0x3000).
        let part = |address, len| overlap(address, len, 0x1000, 0x2000);
        assert_eq!(part(0x1800, 0x800), Some((0x1800, 0x800)), "inside");
        assert_eq!(part(0x800, 0x1000), Some((0x1000, 0x800)), "across its start");
        assert_eq!(part(0x2800, 0x1000), Some((0x2800, 0x800)), "across its end");
        assert_eq!(part(0x5000, 0x1000), None, "apart");
        assert_eq!(part(0, 0x800), None, "apart, below");
        assert_eq!(part(0, 0x1000), None, "touching its start");
        assert_eq!(part(0x3000, 0x1000), None, "touching its end");
    }

    #[test]
    fn a_chain_drops_the_windows_gone_and_ends_with_the_old_one() {
        let (held, gone, old) = (Arc::new(1u32), Arc::new(2u32), Arc::new(3u32));
        let before = vec![Arc::downgrade(&gone), Arc::downgrade(&held)];
        drop(gone);
        let chain = chained(&before, &old);
        let values: Vec<u32> = chain.iter().filter_map(Weak::upgrade).map(|v| *v).collect();
        assert_eq!(values, [1, 3]);
        assert_eq!(chain.len(), 2);
        // The list it started from is as it was.
        assert_eq!(before.len(), 2);
        assert!(before[0].upgrade().is_none());
        assert!(Weak::ptr_eq(&before[1], &Arc::downgrade(&held)));
        // The chain holds nothing.
        assert_eq!(Arc::strong_count(&old), 1);
    }

    #[test]
    fn a_chain_of_three_keeps_their_order() {
        let (first, second, third) = (Arc::new(1u32), Arc::new(2u32), Arc::new(3u32));
        let of_second = chained(&[], &first);
        let of_third = chained(&of_second, &second);
        let of_fourth = chained(&of_third, &third);
        let values: Vec<u32> = of_fourth.iter().filter_map(Weak::upgrade).map(|v| *v).collect();
        assert_eq!(values, [1, 2, 3]);
        assert_eq!((of_second.len(), of_third.len()), (1, 2));
    }

    #[test]
    fn small_card_copy_burst_can_displace_a_large_buffer() {
        use super::{AtomicU64, card_copy_size_allowed, reserve_card_copy_bytes};
        const MIB: u64 = 1 << 20;
        const LARGE: u64 = 64 * MIB;
        // Use the RTX 4060's reported DXGI budget from #946, with synthetic requests.
        let (default_min, limit) = resolve_card_limits(Some(7189 * MIB), None, None);
        let run = |minimum| {
            let bytes = AtomicU64::new(0);
            let admit = |size| {
                card_copy_size_allowed(size, minimum) && reserve_card_copy_bytes(&bytes, size, limit)
            };
            let small_copies = (0..1536).filter(|_| admit(MIB)).count();
            let large_admitted = admit(LARGE);
            (small_copies, large_admitted, bytes.into_inner())
        };

        // The launcher's 64 KiB minimum spends the allowance before the large copy arrives.
        assert_eq!(run(64 << 10), (1294, false, 1294 * MIB));
        // A 16 MiB minimum (the default before 65dc0af3) keeps the allowance for the large copy.
        assert_eq!(run(16 * MIB), (0, true, LARGE));
        // Since 65dc0af3 a card of 12 GiB or less keeps copies from half a MiB, so small copies
        // take the allowance first: measured faster there (CPU search 377 MB to 14.7 MB a frame).
        assert_eq!(default_min, 512 << 10);
        assert_eq!(run(default_min), (1294, false, 1294 * MIB));
    }

    #[test]
    fn card_limits_scale_with_local_vram_budget() {
        const GIB: u64 = 1 << 30;
        const MIB: u64 = 1 << 20;

        // Unknown (WARP / query failure): the old baseline. <= 12 GiB: 18% of
        // the budget, 512 to 2048 MiB, from half a MiB up (0: the floor, #641).
        assert_eq!(default_card_limits_mb(None), (16, 512));
        assert_eq!(default_card_limits_mb(Some(2 * GIB)), (0, 512));
        assert_eq!(default_card_limits_mb(Some(8 * GIB)), (0, 1474));
        assert_eq!(default_card_limits_mb(Some(11229 * MIB)), (0, 2021));
        assert_eq!(default_card_limits_mb(Some(12 * GIB)), (0, 2048));

        // 16 GB tier (> 12 GiB, < 20 GiB), including WDDM budgets around 13.5–15 GiB.
        assert_eq!(default_card_limits_mb(Some(13 * GIB)), (1, 2048));
        assert_eq!(default_card_limits_mb(Some(14 * GIB)), (1, 2048));
        assert_eq!(default_card_limits_mb(Some(15 * GIB)), (1, 2048));
        assert_eq!(default_card_limits_mb(Some(16 * GIB)), (1, 2048));

        // 24–32+ GB tier (>= 20 GiB): 1 MiB min, 25% of budget capped at 8192 MiB.
        assert_eq!(default_card_limits_mb(Some(20 * GIB)), (1, 5120));
        assert_eq!(default_card_limits_mb(Some(24 * GIB)), (1, 6144));
        assert_eq!(default_card_limits_mb(Some(32 * GIB)), (1, 8192));
        assert_eq!(default_card_limits_mb(Some(48 * GIB)), (1, 8192));

        // Explicit env overrides always win, clamp min to >= half a MiB (#641), and saturate on overflow.
        assert_eq!(resolve_card_limits(Some(32 * GIB), Some(8), Some(4096)), (8 * MIB, 4096 * MIB));
        assert_eq!(resolve_card_limits(Some(12 * GIB), Some(0), Some(1024)), (512 << 10, 1024 * MIB));
        assert_eq!(resolve_card_limits(None, Some(u64::MAX), Some(u64::MAX)), (u64::MAX, u64::MAX));
        assert_eq!(resolve_card_limits(None, None, None), (16 * MIB, 512 * MIB));
    }

    #[test]
    fn window_room_follows_the_budget() {
        const GIB: u64 = 1 << 30;
        assert_eq!(super::default_window_card_mb(None), 0);
        assert_eq!(super::default_window_card_mb(Some(6 * GIB)), 0);
        assert_eq!(super::default_window_card_mb(Some(8 * GIB)), 737);
        assert_eq!(super::default_window_card_mb(Some(11229 << 20)), 1010);
        assert_eq!(super::default_window_card_mb(Some(12 * GIB)), 1024);
        // 16 GB cards (an RX 9060 XT's budget: 15,450 MB), and 24 GB and more.
        assert_eq!(super::default_window_card_mb(Some(13 * GIB)), 2560);
        assert_eq!(super::default_window_card_mb(Some(15450 << 20)), 2560);
        assert_eq!(super::default_window_card_mb(Some(20 * GIB)), 5120);
        assert_eq!(super::default_window_card_mb(Some(24 * GIB)), 5120);
    }

    #[test]
    fn window_line_keeps_the_room_held_for_targets() {
        use super::{default_window_card_percent, window_line};
        const GIB: u64 = 1 << 30;
        const MIB: u64 = 1 << 20;
        assert_eq!(default_window_card_percent(7400 * MIB), 80);
        assert_eq!(default_window_card_percent(11229 * MIB), 80);
        assert_eq!(default_window_card_percent(12 * GIB), 80);
        assert_eq!(default_window_card_percent(15450 * MIB), 89);
        assert_eq!(default_window_card_percent(24 * GIB), 91);
        const ANY: u64 = u64::MAX;
        // Up to 12 GiB: four fifths, whatever is kept, as before.
        let b = 11229 * MIB;
        assert_eq!(window_line(b, 80, 0, ANY), b / 100 * 80);
        assert_eq!(window_line(b, 80, 3 * GIB, ANY), b / 100 * 80);
        // A 16 GB card: 89 % once nothing is kept, four fifths while the
        // targets' 3,072 MiB are.
        let b = 15450 * MIB;
        assert_eq!(window_line(b, 89, 0, ANY), b / 100 * 89);
        assert_eq!(window_line(b, 89, 3072 * MIB, ANY), b / 100 * 80);
        assert_eq!(window_line(b, 89, 512 * MIB, ANY), b / 100 * 89 - 512 * MIB);
        // Not over the texture queue's line (play with frame generation
        // ready: 86; on: 80), nor under four fifths for a lower one.
        assert_eq!(window_line(b, 89, 0, b / 100 * 86), b / 100 * 86);
        assert_eq!(window_line(b, 89, 0, b / 100 * 80), b / 100 * 80);
        assert_eq!(window_line(b, 89, 0, b / 100 * 60), b / 100 * 80);
        // A lower share asked for is kept to.
        assert_eq!(window_line(b, 60, 0, ANY), b / 100 * 60);
        assert_eq!(window_line(b, 60, GIB, ANY), b / 100 * 60);
    }

    /// An ask that may take any window takes the longest that holds all of
    /// it, and none that holds only a part.
    #[test]
    fn an_ask_takes_the_longest_window_that_holds_it() {
        let cell = 0xd_1200_0000u64;
        let (ask, end) = (cell + 0x9_0000, cell + 0xb_0000);
        assert_eq!(holder([].into_iter(), ask, end), None);
        let there = [
            (cell, 0x4_0000),            // ends below the ask
            (cell + 0x8_0000, 0x2_0000), // holds its first half only
            (cell + 0x8_0000, 0x4_0000), // holds it
            (cell + 0x4_0000, 0x10_0000), // holds it, longer
            (cell + 0xa_0000, 0x40_0000), // begins above it
        ];
        assert_eq!(holder(there.into_iter(), ask, end), Some((cell + 0x4_0000, 0x10_0000)));
        // Of two as long, the one that begins lower.
        let two = [(cell + 0x8_0000, 0x8_0000), (cell + 0x4_0000, 0x8_0000)];
        assert_eq!(holder(two.into_iter(), ask, end), Some((cell + 0x4_0000, 0x8_0000)));
    }

    /// What windows lie over counts each byte once.
    #[test]
    fn overlapping_windows_cover_their_memory_once() {
        assert_eq!(cover([].into_iter()), 0);
        let apart = [(0x10_0000u64, 0x4_0000u64), (0x20_0000, 0x4_0000)];
        assert_eq!(cover(apart.into_iter()), 0x8_0000);
        // One inside another, one overlapping its end, one touching.
        let over = [
            (0x10_0000u64, 0x10_0000u64),
            (0x14_0000, 0x4_0000),
            (0x1c_0000, 0x8_0000),
            (0x24_0000, 0x4_0000),
        ];
        assert_eq!(cover(over.into_iter()), 0x18_0000);
    }

    /// What cut windows would not hold: below the lowest ask's step in every
    /// window, above the highest ask's 1 MiB line only where every ask gave
    /// a length; a window nothing asked for counts nothing.
    #[test]
    fn trim_counts_what_nothing_asked_for() {
        let cell = 0xd_1200_0000u64;
        // A root view 2.25 MiB into its cell: that much below, nothing above.
        let root = (cell, WINDOW, [cell + 0x24_0000, cell + 0x24_0001], true);
        assert_eq!(trim([root].into_iter()), [0x24_0000, 0x24_0000, 0]);
        // Asks with a length from 1.1 MiB to 1.5 MiB: 1 MiB below, 2 MiB
        // above the 2 MiB line.
        let sized = (cell, WINDOW, [cell + 0x11_0000, cell + 0x18_0000], false);
        assert_eq!(trim([sized].into_iter()), [0x10_0000, 0, 0x20_0000]);
        // All of it asked for, and never asked for.
        let whole = (cell, WINDOW, [cell, cell + WINDOW], false);
        let none = (cell, WINDOW, [u64::MAX, 0], false);
        assert_eq!(trim([whole, none].into_iter()), [0; 3]);
        assert_eq!(trim([root, sized].into_iter()), [0x34_0000, 0x24_0000, 0x20_0000]);
    }

    /// A tail runs from the ask's page to the end of its 4 MiB cell, and an
    /// ask takes the longest tail there is that holds it.
    #[test]
    fn tails_run_to_the_cells_end_and_the_longest_is_taken() {
        let cell = 0xd_1200_0000u64;
        let ask = cell + 0x12_3456;
        assert_eq!(tail_of(ask, ask + 1, 0), (cell + 0x10_0000, WINDOW - 0x10_0000));
        // The cell's first page: the whole cell, the window there always was.
        assert_eq!(tail_of(cell + 0xffff, cell + 0x1_0000, 0), (cell, WINDOW));
        let end = cell + WINDOW;
        let tail = |from: u64| (cell + from, WINDOW - from);
        // Nothing there, or only tails that begin above the ask.
        assert_eq!(longest_tail([].into_iter(), ask, ask + 1, 0), None);
        assert_eq!(longest_tail([tail(0x20_0000)].into_iter(), ask, ask + 1, 0), None);
        // The longest of those that hold the ask; windows that do not reach
        // the cell's end (cut on a finer grid for asks with a length) and
        // windows of other cells are not tails.
        let there = [
            (cell - WINDOW, WINDOW),
            (cell, 0x4_0000),
            tail(0x8_0000),
            tail(0x10_0000),
            (cell + 0x10_0000, 0x4_0000),
            tail(0x20_0000),
        ];
        assert_eq!(longest_tail(there.into_iter(), ask, ask + 1, 0), Some(tail(0x8_0000)));
        let (start, bytes) = tail(0x8_0000);
        assert!(start <= ask && start + bytes == end);
        // The whole cell's window is the longest tail of all.
        let with_whole = [(cell, WINDOW), tail(0x8_0000)];
        assert_eq!(longest_tail(with_whole.into_iter(), ask, ask + 1, 0), Some((cell, WINDOW)));
    }

    /// An ask without a length reads past the end of its 4 MiB cell: a mesh's
    /// vertex block that begins 128 KiB below the line and is 1.1 MB long
    /// (a van's, in a captured frame) lies whole in its window.
    #[test]
    fn an_unsized_ask_reads_past_its_cells_end() {
        let cell = 0xc_9a80_0000u64;
        let (ask, block) = (cell + 0x3e_0040, 1_155_028u64);
        // As it was: the window ends with the cell, 131,008 bytes on.
        let (start, bytes) = unsized_window(ask, 0);
        assert_eq!((start, bytes), (cell, WINDOW));
        assert_eq!(start + bytes - ask, 131_008);
        assert!(start + bytes < ask + block);
        // With the default reach the block is whole, and so is one of the
        // reach's length that begins on the cell's last byte.
        let reach = reach_of(None);
        assert_eq!(reach, 2 << 20);
        let (start, bytes) = unsized_window(ask, reach);
        assert_eq!((start, bytes), (cell, WINDOW + reach));
        assert!(start + bytes >= ask + block);
        let last = cell + WINDOW - 1;
        let (start, bytes) = unsized_window(last, reach);
        assert!(start == cell && start + bytes >= last + reach);
        // Every ask of a cell names the same window.
        assert_eq!(unsized_window(cell, reach), unsized_window(last, reach));
        // An ask with a length inside the cell names the same window, on
        // the 4 MiB grid: the cell's memory is held once. One cut finer, or
        // over two cells, names the window it did.
        let long = unsized_window(ask, reach);
        assert_eq!(named_window(ask, ask + 1, true, WINDOW, reach), long);
        assert_eq!(named_window(cell + 0x1000, cell + 0x9000, false, WINDOW, reach), long);
        assert_eq!(named_window(cell + 0x1000, cell + 0x9000, false, 64 << 10, reach), (cell, 0x1_0000));
        assert_eq!(named_window(last, last + 0x1000, false, WINDOW, reach), (cell, 2 * WINDOW));
        assert_eq!(named_window(cell + 0x1000, cell + 0x9000, false, WINDOW, 0), (cell, WINDOW));
        // A tail reaches as far.
        assert_eq!(tail_of(ask, ask + 1, reach), (cell + 0x3c_0000, 0x4_0000 + reach));
        let tail = tail_of(ask, ask + 1, reach);
        assert_eq!(longest_tail([(cell, WINDOW), tail].into_iter(), ask, ask + 1, reach), Some(tail));
        // The setting: multiples of 64 KiB up to 4 MiB, 0 for none.
        assert_eq!(reach_of(Some(0)), 0);
        assert_eq!(reach_of(Some(1024)), 1 << 20);
        assert_eq!(reach_of(Some(4096)), 4 << 20);
        for bad in [1, 100, 8192] {
            assert_eq!(reach_of(Some(bad)), 2 << 20, "{bad}");
        }
    }

    /// The setting takes powers of two from 64 KiB to 4 MiB; anything else
    /// leaves the grid as it was.
    #[test]
    fn the_grid_is_a_power_of_two_or_the_default() {
        // The default is the measured 256 KiB grid (design section 57); a setting is taken as itself.
        assert_eq!(grid(None), 256 << 10);
        assert_eq!(grid(Some(4096)), WINDOW);
        assert_eq!(grid(Some(1024)), 1 << 20);
        assert_eq!(grid(Some(256)), 256 << 10);
        assert_eq!(grid(Some(64)), 64 << 10);
        for bad in [0, 32, 100, 1000, 8192] {
            assert_eq!(grid(Some(bad)), 256 << 10, "{bad}");
        }
    }

    /// A window holds its ask and is cut on the grid; on the default grid
    /// it is the window there always was.
    #[test]
    fn windows_hold_their_ask_on_the_grid() {
        let (address, end) = (0xd_1234_5678u64, 0xd_1234_5678u64 + 0x9000);
        assert_eq!(window_of(address, end, WINDOW), (0xd_1200_0000, 4 << 20));
        assert_eq!(window_of(address, end, 1 << 20), (0xd_1230_0000, 1 << 20));
        assert_eq!(window_of(address, end, 256 << 10), (0xd_1234_0000, 256 << 10));
        // An ask across a grid line takes both cells.
        let end = address + 0x4_0000;
        assert_eq!(window_of(address, end, 256 << 10), (0xd_1234_0000, 512 << 10));
        for g in [64u64 << 10, 256 << 10, 1 << 20, WINDOW] {
            let (start, len) = window_of(address, end, g);
            assert!(start <= address && start + len >= end);
            assert!(start % g == 0 && len % g == 0);
        }
    }
}

#[cfg(test)]
mod exact_tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use windows::core::Interface;

    use super::{
        EXACT_IDLE_FRAMES, EXACT_MIN_ALLOC, EXACT_MOST, EXACT_QUARANTINE_FRAMES, ExactPolicy,
        ExactPool, ExactStore, exact_bucket, exact_pool_limit_from,
    };

    #[test]
    fn exact_buckets_round_to_power_of_two_at_least_64k() {
        assert_eq!(exact_bucket(1), EXACT_MIN_ALLOC);
        assert_eq!(exact_bucket(456), EXACT_MIN_ALLOC);
        assert_eq!(exact_bucket(EXACT_MIN_ALLOC), EXACT_MIN_ALLOC);
        assert_eq!(exact_bucket(EXACT_MIN_ALLOC + 1), 128 << 10);
        assert_eq!(exact_bucket(300 << 10), 512 << 10);
        assert_eq!(exact_bucket(EXACT_MOST), EXACT_MOST);
    }

    #[test]
    fn exact_pool_limit_adapts_to_ram_and_override() {
        const MIB: u64 = 1 << 20;
        assert_eq!(exact_pool_limit_from(false, false, None), 320 * MIB);
        assert_eq!(exact_pool_limit_from(false, true, None), 256 * MIB);
        assert_eq!(exact_pool_limit_from(true, true, None), 64 * MIB);
        assert_eq!(exact_pool_limit_from(true, false, None), 64 * MIB);
        assert_eq!(exact_pool_limit_from(false, false, Some(0)), 0);
        assert_eq!(exact_pool_limit_from(true, true, Some(128)), 128 * MIB);
        assert_eq!(exact_pool_limit_from(false, false, Some(u64::MAX)), u64::MAX);
    }

    #[test]
    fn quarantine_waits_for_both_frames_and_gpu_submissions() {
        let mut pool: ExactPool<u32> = ExactPool::new();
        let b = EXACT_MIN_ALLOC;
        assert!(pool.push_quarantine(10, 50, b, 1, 2 * b).is_ok());
        assert!(pool.push_quarantine(10, 55, b, 2, 2 * b).is_ok());
        // Over capacity: rejected and returned to caller for retirement.
        assert_eq!(pool.push_quarantine(10, 60, b, 3, 2 * b), Err(3));
        assert_eq!(pool.bytes, 2 * b);
        assert_eq!(pool.quarantined_count(), 2);

        // Submission finished, but fewer than QUARANTINE_FRAMES elapsed: still held.
        assert_eq!(pool.pop_ready(b, 10 + EXACT_QUARANTINE_FRAMES - 1, 100), None);
        // Enough frames elapsed, but GPU submission 50 still in flight: still held.
        assert_eq!(pool.pop_ready(b, 10 + EXACT_QUARANTINE_FRAMES, 49), None);
        // Submission 50 finished, submission 55 still in flight: only #1 graduates.
        assert_eq!(pool.pop_ready(b, 10 + EXACT_QUARANTINE_FRAMES, 50), Some(1));
        assert_eq!(pool.quarantined_count(), 1);
        assert_eq!(pool.bytes, b);
        // Submission 55 finished: #2 graduates.
        assert_eq!(pool.pop_ready(b, 10 + EXACT_QUARANTINE_FRAMES, 55), Some(2));
        assert_eq!(pool.quarantined_count(), 0);
        assert_eq!(pool.bytes, 0);
    }

    #[test]
    fn drain_ready_frees_retired_buffers_without_touching_quarantine() {
        let mut pool: ExactPool<u32> = ExactPool::new();
        let b = EXACT_MIN_ALLOC;
        assert!(pool.push_ready(b, 10, 3 * b).is_ok());
        assert!(pool.push_quarantine(5, 20, b, 20, 3 * b).is_ok());
        assert_eq!(pool.bytes, 2 * b);

        let drained = pool.drain_ready();
        assert_eq!(drained, vec![10]);
        assert_eq!(pool.quarantined_count(), 1);
        assert_eq!(pool.bytes, b);
    }

    #[test]
    fn exact_recycles_quarantined_gpu_buffer_and_zeroes_stale_bytes() {
        if crate::host::host().is_none() {
            return; // no host GPU
        }
        let store = ExactStore::new();
        let policy = ExactPolicy {
            many: 2,
            pool_limit: 4 * EXACT_MIN_ALLOC,
            count_global: false,
        };

        // Invalid asks are rejected without touching the host.
        assert!(store.get_or_create(0x1000, 0, 1, policy, || 0, || 0).is_none());
        assert!(store.get_or_create(0x1002, 16, 1, policy, || 0, || 0).is_none());
        assert!(store.get_or_create(0x1000, EXACT_MOST + 4, 1, policy, || 0, || 0).is_none());

        // Populate two entries on frame 1 so the map reaches `many = 2`.
        let first = store.get_or_create(0x1_0000, 1024, 1, policy, || 10, || 10).unwrap();
        let hit = store.get_or_create(0x1_0000, 1024, 1, policy, || 10, || 10).unwrap();
        assert!(Arc::ptr_eq(&first, &hit));
        assert_eq!(first.width(), EXACT_MIN_ALLOC);
        drop(hit);

        // Dirty every byte of the first buffer's view so reuse must zero it.
        // SAFETY: `first.data` is mapped for `EXACT_MIN_ALLOC >= 1024` bytes.
        unsafe { std::ptr::write_bytes(first.data(), 0xAB, 1024) };
        let first_raw = first.buffer.as_raw() as usize;
        drop(first);

        let second = store.get_or_create(0x2_0000, 512, 1, policy, || 10, || 10).unwrap();
        // Keep `second` held by the caller so pruning skips it and evicts only `first`.
        // Verify `sample_retired` runs only AFTER eviction removes `first` from the map.
        let evict_frame = 1 + EXACT_IDLE_FRAMES;
        let sampled_after_evict = AtomicBool::new(false);
        let third = store
            .get_or_create(
                0x3_0000,
                512,
                evict_frame,
                policy,
                || {
                    sampled_after_evict.store(store.snapshot().0 == 1, Ordering::Relaxed);
                    20
                },
                || 10,
            )
            .unwrap();
        assert!(sampled_after_evict.load(Ordering::Relaxed), "watermark must be sampled after map eviction");
        assert_eq!(store.snapshot().1, 1, "idle unreferenced entry enters quarantine");
        assert_eq!(store.stats[1].load(Ordering::Relaxed), 3);
        assert_eq!(store.stats[2].load(Ordering::Relaxed), 0);

        // Before GPU submission 20 finishes, quarantine does not hand out `first`.
        let ready_frame = evict_frame + EXACT_QUARANTINE_FRAMES;
        let fourth = store.get_or_create(0x4_0000, 256, ready_frame, policy, || 20, || 19).unwrap();
        assert_ne!(fourth.buffer.as_raw() as usize, first_raw);
        assert_eq!(store.stats[2].load(Ordering::Relaxed), 0);

        // Once both frame lag and GPU submission 20 finish, `first` is recycled
        // into the next 64 KiB ask and all previously dirty bytes are zeroed.
        let recycled = store.get_or_create(0x5_0000, 256, ready_frame, policy, || 20, || 20).unwrap();
        assert_eq!(recycled.buffer.as_raw() as usize, first_raw, "expected recycled D3D12 resource");
        assert_eq!(store.stats[2].load(Ordering::Relaxed), 1);
        // SAFETY: `recycled.data` is mapped for `EXACT_MIN_ALLOC >= 1024` bytes.
        let bytes = unsafe { std::slice::from_raw_parts(recycled.data(), 1024) };
        assert!(bytes.iter().all(|&b| b == 0), "recycled buffer must not leak stale bytes");

        // Under memory pressure, ready buffers are drained cleanly.
        drop(second);
        drop(third);
        drop(fourth);
        drop(recycled);
        store.trim(ready_frame + 10, 100, true);
        assert_eq!(store.snapshot().2, 0);
    }

    #[test]
    fn exact_pool_disabled_keeps_256_byte_allocation_size() {
        if crate::host::host().is_none() {
            return; // no host GPU
        }
        let store = ExactStore::new();
        let disabled = ExactPolicy {
            many: 64,
            pool_limit: 0,
            count_global: false,
        };
        let s = store.get_or_create(0x20_0000, 128, 1, disabled, || 0, || 0).unwrap();
        assert_eq!(s.width(), 256, "pool_limit=0 must not round small views up to 64 KiB");
    }

    #[test]
    fn exact_concurrent_misses_return_the_same_shadow_and_pool_losers() {
        if crate::host::host().is_none() {
            return; // no host GPU
        }
        let store = Arc::new(ExactStore::new());
        let policy = ExactPolicy {
            many: 64,
            pool_limit: 16 * EXACT_MIN_ALLOC,
            count_global: false,
        };

        let barrier = Arc::new(std::sync::Barrier::new(8));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let store = store.clone();
            let barrier = barrier.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                let mut out = Vec::new();
                for k in 0..8u64 {
                    let s = store
                        .get_or_create(0x10_0000 + k * 0x1000, 456, 1, policy, || 0, || 0)
                        .unwrap();
                    out.push(s);
                }
                out
            }));
        }
        let results: Vec<Vec<Arc<super::Shadow>>> =
            handles.into_iter().map(|h| h.join().unwrap()).collect();
        for k in 0..8 {
            let winner = &results[0][k];
            for thread in &results[1..] {
                assert!(Arc::ptr_eq(winner, &thread[k]), "every thread sees one canonical Shadow");
            }
        }
        assert_eq!(store.snapshot().0, 8);
        assert_eq!(store.stats[1].load(Ordering::Relaxed) + store.stats[2].load(Ordering::Relaxed), 8);
    }
}

/// For device-removed reports: the copy of title memory whose host range
/// starts closest below host GPU address `va`, and where `va` is in it.
pub(crate) fn near(va: u64) -> String {
    let mut all: Vec<(u64, u64, u64)> = buffers()
        .values()
        .filter_map(|e| e.shadow.as_deref().map(|s| (s.gpu, s.start, s.len)))
        .collect();
    all.extend(
        LOOSE
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .map(|s| (s.gpu, s.start, s.len)),
    );
    let below = all.iter().filter(|c| c.0 <= va).max();
    let above = all.iter().filter(|c| c.0 > va).min();
    let mut text = match below {
        Some(&(gpu, start, len)) => format!(
            "; the nearest title memory copy below it: {start:#x}+{len:#x} at host {gpu:#x}, offset {:#x}",
            va - gpu
        ),
        None => "; no title memory copy below it".into(),
    };
    if let Some(&(gpu, start, len)) = above {
        text.push_str(&format!(
            "; the nearest above: {start:#x}+{len:#x} at host {gpu:#x} ({} copies in all)",
            all.len()
        ));
    }
    text
}

#[cfg(test)]
mod wide_chunk_tests {
    use super::{claim, shares, wide_each_from};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

    /// The long pieces go one at a time, the others by the chunk, each
    /// number once.
    #[test]
    fn numbers_are_claimed_once_each_the_single_ones_first() {
        let next = AtomicUsize::new(0);
        let mut got = Vec::new();
        while let Some(range) = claim(&next, 23, 3, 8) {
            got.push(range);
        }
        assert_eq!(got, [(0, 1), (1, 2), (2, 3), (3, 11), (11, 19), (19, 23)]);
        assert_eq!(shares(23, 3, 8), 6);
        // More single ones named than there are numbers.
        assert_eq!(shares(2, 5, 8), 2);
        assert_eq!(shares(0, 0, 8), 0);
        assert_eq!(shares(7, 0, 8), 1);
        assert!(claim(&AtomicUsize::new(0), 0, 0, 8).is_none());
        assert_eq!(claim(&AtomicUsize::new(0), 2, 5, 8), Some((0, 1)));
    }

    /// Every number is worked once, whatever the chunk and however few.
    #[test]
    fn every_number_is_worked_once_whatever_the_chunk() {
        for (n, single, chunk) in [(0, 0, 8), (1, 0, 8), (7, 0, 8), (100, 0, 8), (1000, 3, 16), (300, 300, 4), (257, 1, 1), (9, 2, 256)] {
            let worked: Arc<Vec<AtomicU32>> = Arc::new((0..n).map(|_| AtomicU32::new(0)).collect());
            let counted = worked.clone();
            wide_each_from(n, single, chunk, move |i| {
                counted[i].fetch_add(1, Ordering::Relaxed);
            });
            assert!(worked.iter().all(|w| w.load(Ordering::Relaxed) == 1), "n {n}, single {single}, chunk {chunk}");
        }
    }
}

#[cfg(test)]
mod arena_one_device_tests {
    use super::by_address_one;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::core::Interface;

    /// The S4.1 one-buffer arena: one host-visible buffer whose CPU mapping is the arena's CPU
    /// side. The CPU writes the mapping (as memory.rs's merge does), a copy of the buffer on the
    /// card reads those bytes back, and they are what the CPU wrote. Skipped where there is no
    /// device, or no CPU-mapped card memory (GPUUploadHeapSupported); the shared fallback's choice
    /// is pinned by arena_one_switch_tests::the_one_buffer_is_mapped_only_when_the_bar_the_room_and_the_cap_allow.
    #[test]
    fn the_one_buffer_arena_takes_the_cpu_bytes_to_the_card() {
        let Some(host) = crate::host::host() else { return };
        if !host.mapped_card_memory() {
            eprintln!("no CPU-mapped card memory here: the one-buffer arena's mapped class is skipped");
            return;
        }
        const LEN: usize = 64 << 10;
        let shadow = by_address_one(host, LEN as u64).expect("one arena buffer");
        assert!(shadow.one_buffer_arena(), "the one-buffer path's copy");
        assert!(shadow.arena_one == super::Arena::OnCard, "the mapped class this test is for (the BAR and room allow it)");
        assert!(!shadow.carded(), "no Card, no send path");
        assert_eq!(shadow.span().1 as usize, LEN);
        assert_eq!(shadow.span().0, shadow.buffer_gpu(), "the arena's start is the buffer's GPU virtual address");
        assert!(!shadow.data().is_null(), "its CPU side is the mapping");
        // The bytes memory.rs writes as `ours`: the mapping the shaders read.
        let bytes: Vec<u8> = (0..LEN).map(|i| (i * 31 + i / 251) as u8).collect();
        // SAFETY: the mapping holds LEN bytes, the buffer was just made for this test.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), shadow.data(), LEN) };
        let (back, data) = host.shared_buffer(LEN as u64).expect("a buffer the CPU reads back");
        // SAFETY: a queue, an allocator, a list and a fence of the test's own on the host's
        // device; the copy runs before the fence is waited for and nothing reads before then.
        let read = unsafe {
            let device = &host.device;
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .unwrap();
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            list.CopyBufferRegion(&back, 0, &shadow.buffer, 0, LEN as u64);
            list.Close().unwrap();
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            queue.Signal(&fence, 1).unwrap();
            // No event: returns when the fence is there.
            fence.SetEventOnCompletion(1, HANDLE::default()).unwrap();
            std::slice::from_raw_parts(data, LEN).to_vec()
        };
        assert_eq!(read, bytes, "the card reads what the CPU wrote into the arena's one buffer");
    }
}

#[cfg(test)]
mod arena_card_tests {
    use super::take_under;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// Arenas are counted in a counter of their own: they take none of the windows' room, and
    /// what is over their most leaves their count as it was.
    #[test]
    fn arenas_do_not_use_the_windows_room() {
        let windows = AtomicU64::new(0);
        let arenas = AtomicU64::new(0);
        assert!(take_under(&arenas, 3 << 30, 4 << 30));
        assert_eq!(windows.load(Ordering::Relaxed), 0);
        assert!(take_under(&windows, 1 << 30, 1 << 30), "the windows' 1024 MB is whole");
        assert!(!take_under(&arenas, 2 << 30, 4 << 30));
        assert_eq!(arenas.load(Ordering::Relaxed), 3 << 30);
        assert!(take_under(&arenas, 1 << 30, 4 << 30), "exactly the most fits");
        assert!(!take_under(&windows, 1, 1 << 30));
    }
}

#[cfg(test)]
mod file_backing_tests;

#[cfg(test)]
mod declared_tests {
    use super::{note_pieces, union_stats};

    /// Overlapping declared ranges (the world declares dozens of views of the same heap) count once
    /// in the union and once each in the sum: the two figures the pre-state budget needs.
    #[test]
    fn the_union_counts_overlapping_views_once() {
        assert_eq!(union_stats([(0usize, 100usize), (50, 120), (200, 210)].into_iter()), (3, 180, 130));
        assert_eq!(union_stats(std::iter::empty()), (0, 0, 0));
        // Adjacent and touching ranges are one range's bytes.
        assert_eq!(union_stats([(0, 10), (10, 20), (19, 30)].into_iter()), (3, 31, 30));
        // Out of order, and a range wholly inside another.
        assert_eq!(union_stats([(100, 200), (0, 10), (50, 60), (120, 130)].into_iter()), (4, 130, 120));
        // Empty ranges (a declaration was clipped to nothing) are not ranges.
        assert_eq!(union_stats([(300, 300), (400, 350), (5, 6)].into_iter()), (1, 1, 1));
    }

    /// The census counts a piece once per copy however often it is declared, grows the bitset to
    /// the copy's pieces, and ignores indices past them.
    #[test]
    fn the_census_counts_a_piece_once() {
        let mut bits = Vec::new();
        assert_eq!(note_pieces(&mut bits, 4, [(0usize, 64u64), (1, 64), (0, 64)].into_iter()), (2, 128));
        assert_eq!(bits, [0b11, 0, 0, 0]);
        assert_eq!(note_pieces(&mut bits, 4, [(2, 64), (3, 64), (1, 64)].into_iter()), (2, 128));
        assert_eq!(bits, [0b1111, 0, 0, 0]);
        assert_eq!(note_pieces(&mut bits, 4, [(256, 64), (300, 64)].into_iter()), (0, 0));
        // A bitset for a longer copy keeps the bits it already has.
        assert_eq!(note_pieces(&mut bits, 2, [(64, 64)].into_iter()), (1, 64));
        assert_eq!(bits, [0b1111, 0b1, 0, 0]);
    }
}

#[cfg(test)]
mod pre_state_tests {
    use super::{PIECE, PreState};
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};

    /// A page of our own, as title memory would be (the merge reads and writes it by address;
    /// nothing of the write watch is needed for the three-way rule).
    struct Pages(*mut u8);

    impl Pages {
        fn new(len: usize) -> Pages {
            // SAFETY: plain allocation of our own.
            let at = unsafe { VirtualAlloc(std::ptr::null(), len, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
            assert!(!at.is_null());
            Pages(at.cast())
        }
    }

    impl Drop for Pages {
        fn drop(&mut self) {
            // SAFETY: our allocation.
            unsafe { VirtualFree(self.0.cast(), 0, MEM_RELEASE) };
        }
    }

    /// A dense holder's bytes are the copy's, its base is its first byte, and its writes land.
    #[test]
    fn the_dense_holder_is_the_copies_bytes() {
        let mut cells = vec![0u8; 3 * PIECE];
        let holder = PreState::dense(cells.as_mut_ptr(), cells.len() as u64);
        assert_eq!(holder.len(), cells.len());
        assert_eq!(holder.base(), cells.as_mut_ptr());
        let data: Vec<u8> = (0..1000).map(|i| (i * 7 + 3) as u8).collect();
        assert!(holder.write(123, &data));
        assert_eq!(&cells[123..1123], &data[..]);
        assert_eq!(holder.bytes(123, 1000), Some(&data[..]));
        holder.bytes_mut(123, 10).expect("the dense holder has the bytes")[0] ^= 0xFF;
        assert_eq!(cells[123], data[0] ^ 0xFF);
        // SAFETY: inside the dense holder.
        assert_eq!(unsafe { *holder.ptr(5).expect("the dense holder has the pointer") }, 0);
    }

    /// The merge through the seam is still the three-way rule: a fetched byte the reference says
    /// the card changed goes in, one it did not leaves the title's current byte, and the reference
    /// ends as the card holds. (The sparse holder of S2 runs the same check.)
    #[test]
    fn the_merge_reads_its_reference_through_the_holder() {
        assert!(crate::safecopy::on());
        let title = Pages::new(PIECE);
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 8) as usize
        };
        for round in 0..300usize {
            let len = 1 + random() % 4096;
            let sent: Vec<u8> = (0..len).map(|_| random() as u8).collect();
            let mut card = sent.clone();
            let mut title_now = sent.clone();
            for _ in 0..random() % 12 {
                card[random() % len] = random() as u8;
            }
            for _ in 0..random() % 12 {
                title_now[random() % len] = random() as u8;
            }
            // SAFETY: the title page, `len` bytes of it.
            unsafe { std::ptr::copy_nonoverlapping(title_now.as_ptr(), title.0, len) };
            let mut cells = vec![0u8; len];
            let holder = PreState::dense(cells.as_mut_ptr(), cells.len() as u64);
            assert!(holder.write(0, &sent));
            // SAFETY: the title page; vectors of `len` bytes; the holder's memory.
            let held = holder.ptr(0).expect("the dense holder has the pointer");
            let merged = unsafe { crate::safecopy::merge(title.0, card.as_ptr(), held, len, false) };
            assert!(merged.there, "round {round}");
            for i in 0..len {
                let expect_title = if card[i] != sent[i] { card[i] } else { title_now[i] };
                assert_eq!(unsafe { *title.0.add(i) }, expect_title, "round {round}: byte {i}");
                assert_eq!(cells[i], card[i], "round {round}: the holder takes what the card holds");
            }
        }
    }

    /// The dense and the sparse holder take the same bytes through the same operations - a title
    /// write and the three-way merge of a fetched piece - so the holder a copy gets is its
    /// reference either way (the sparse-vs-dense differential; the lazy fallback of S4.2 is the
    /// dense one).
    #[test]
    fn the_dense_and_sparse_holders_take_the_same_bytes() {
        let _serial = super::SPARSE_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        assert!(crate::safecopy::on());
        const LEN: usize = 3 * PIECE;
        let mut cells = vec![0u8; LEN];
        let dense = PreState::dense(cells.as_mut_ptr(), LEN as u64);
        let sparse = PreState::dense(std::ptr::null_mut(), LEN as u64);
        assert!(sparse.install_sparse(0), "the sparse holder");
        assert!(sparse.ensure(0, LEN), "the pieces this differential uses are made");
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 8) as usize
        };
        let same_bytes = |round: usize| {
            for piece in 0..LEN / PIECE {
                assert_eq!(
                    dense.bytes(piece * PIECE, PIECE),
                    sparse.bytes(piece * PIECE, PIECE),
                    "the holders' bytes in piece {piece}, round {round}"
                );
            }
        };
        for round in 0..200usize {
            // A title write into both holders (a send, or a buffer copy at its place).
            let at = random() % LEN;
            let n = (1 + random() % 2000).min(LEN - at);
            let bytes: Vec<u8> = (0..n).map(|_| random() as u8).collect();
            assert!(dense.write(at, &bytes), "dense write, round {round}");
            assert!(sparse.write(at, &bytes), "sparse write, round {round}");
            same_bytes(round);
            // The merge of a fetched piece, through each holder: title memory and the reference
            // must come out the same.
            let piece = random() % (LEN / PIECE);
            let lo = piece * PIECE;
            let mut card: Vec<u8> = dense.bytes(lo, PIECE).expect("dense bytes").to_vec();
            for _ in 0..random() % 8 {
                let i = random() % PIECE;
                card[i] = random() as u8;
            }
            let mut title_now: Vec<u8> = (0..PIECE).map(|_| random() as u8).collect();
            for _ in 0..random() % 8 {
                let i = random() % PIECE;
                title_now[i] = random() as u8;
            }
            let mut expected: Option<(Vec<u8>, Vec<u8>)> = None;
            for (which, holder) in [("dense", &dense), ("sparse", &sparse)] {
                let mut title = vec![0u8; PIECE];
                // SAFETY: the title page is PIECE bytes and the merge writes neither `card` nor
                // the holder's mapping beyond the piece (`lo` is inside it).
                unsafe { std::ptr::copy_nonoverlapping(title_now.as_ptr(), title.as_mut_ptr(), PIECE) };
                let held = holder.ptr(lo).expect("the holder has the piece");
                let merged = unsafe { crate::safecopy::merge(title.as_mut_ptr(), card.as_ptr(), held, PIECE, false) };
                assert!(merged.there, "the {which} merge, round {round}");
                let after_title = title.to_vec();
                let after_held = holder.bytes(lo, PIECE).expect("the holder's piece").to_vec();
                match &expected {
                    None => expected = Some((after_title, after_held)),
                    Some((t, h)) => {
                        assert_eq!(t, &after_title, "the holders' title memory, round {round}");
                        assert_eq!(h, &after_held, "the holders' reference, round {round}");
                    }
                }
            }
        }
    }
}



#[cfg(test)]
mod promotion_tests {
    use super::Shadow;

    /// The invariant before the first declaration: a carded copy is holder-less - no CPU side, no
    /// pre-state - and its refresh notes what must go up and copies nothing.
    #[test]
    fn a_copy_with_no_cpu_side_reports_it_and_its_refresh_only_notes_the_send() {
        let _serial = super::SPARSE_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let title = vec![0x5Au8; 8192];
        let start = title.as_ptr() as u64;
        let shadow = Shadow::unbacked_lazy(start, title.len() as u64);
        assert!(shadow.has_no_pre_state());
        assert!(shadow.data().is_null());
        assert!(shadow.card_data().is_null());
        shadow.copy(start as usize, start as usize + title.len());
        let card = shadow.card.as_ref().unwrap();
        assert_eq!(*card.dirty.lock().unwrap_or_else(|e| e.into_inner()), vec![(0, title.len())]);
        assert!(shadow.data().is_null(), "the refresh copied nothing: there is no CPU side yet");
    }

    /// The lazy dense stock fallback (H4, design section 155): when the sparse pieces cannot be
    /// made, promotion allocates a dense CPU side **at that moment** - never eagerly with the
    /// copy - fills it from title memory, counts it as "fell back whole", and the pre-state's
    /// dense variant is the merge's reference. (The seam's dense pages need no device.)
    #[test]
    fn a_refused_sparse_pre_state_falls_back_whole_to_the_lazy_dense_side() {
        let _serial = super::SPARSE_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        use super::{fallback_seams_for_test, pre_state_fallback_stats};
        let mut title = vec![0u8; 8192];
        for (i, byte) in title.iter_mut().enumerate() {
            *byte = (i % 251) as u8;
        }
        let start = title.as_ptr() as u64;
        let shadow = Shadow::unbacked_lazy(start, title.len() as u64);
        assert!(shadow.has_no_pre_state());
        assert!(shadow.data().is_null(), "no CPU side before the declaration");
        let size = shadow.card.as_ref().unwrap().size;
        let before = pre_state_fallback_stats();
        fallback_seams_for_test(true, true);
        let promoted = shadow.promote(&[(start as usize + 100, start as usize + 400)]);
        fallback_seams_for_test(false, false);
        assert!(promoted, "the lazy dense fallback is taken when the pieces are refused");
        assert!(!shadow.has_no_pre_state(), "the copy has its reference now");
        assert!(shadow.data().is_null(), "still no CPU side: the pre-state is the reference");
        assert!(shadow.title_sends(), "its sends read title memory, not the dense reference");
        assert!(shadow.card_data().is_null(), "no CPU side for a title-address copy");
        let held = shadow.pre_state_bytes(0, title.len()).expect("the dense fallback's bytes");
        assert_eq!(held, &title[..], "filled whole from title memory");
        assert!(shadow.card.as_ref().unwrap().dense_side.get().is_some(), "the dense fallback's storage is installed");
        assert_eq!(pre_state_fallback_stats(), [before[0] + 1, before[1] + size], "counted as fell back whole");
    }

    /// The sparse promotion (the shipping holder): the declared range's piece is made and filled
    /// from title memory, the copy has no `data` and its sends read title memory (`title_sends`),
    /// the refresh stores nothing but notes the range, a later declaration adds its piece only, and
    /// the pieces are the merge's reference.
    #[test]
    fn a_sparse_promotion_keeps_only_the_declared_pieces_as_the_reference() {
        let _serial = super::SPARSE_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        super::sparse_pre_state_for_test();
        let piece = super::PIECE;
        let mut title = vec![0u8; 3 * piece];
        for (i, byte) in title.iter_mut().enumerate() {
            *byte = (i % 251) as u8;
        }
        let start = title.as_ptr() as u64;
        let shadow = Shadow::unbacked_lazy(start, title.len() as u64);
        assert!(shadow.has_no_pre_state(), "no holder until the first declaration");
        let before = super::pre_state_stats();
        let (a, b) = (start as usize + piece + 100, start as usize + piece + 400);
        assert!(shadow.declare_pre_state(&[(a, b)]));
        assert!(shadow.pre_state.is_sparse());
        assert!(shadow.title_sends(), "the send source is title memory, not a CPU side");
        assert!(shadow.card_data().is_null(), "no CPU side for a title-address copy");
        assert!(shadow.data().is_null(), "the copy has no CPU side");
        // The declared piece holds title memory's bytes, and no other piece was made.
        assert_eq!(
            shadow.pre_state.bytes_mut(piece + 100, 16).expect("the declared piece exists"),
            &title[piece + 100..piece + 116]
        );
        assert!(shadow.pre_state.bytes_mut(0, 16).is_none(), "no piece before its declaration");
        let after = super::pre_state_stats();
        // (The process-wide piece figures also see other tests' holders: count this copy's own.)
        assert_eq!(shadow.sparse_pieces().expect("a sparse holder").len(), 1, "one piece");
        assert_eq!(after[2], before[2] + 1, "one copy holding a sparse pre-state");
        // The refresh copies nothing: the class's sends read title memory, not a CPU side.
        shadow.copy(a, b);
        assert!(shadow.data().is_null());
        assert_eq!(
            shadow.card.as_ref().unwrap().dirty.lock().unwrap_or_else(|e| e.into_inner()).as_slice(),
            &[(piece + 100, piece + 400)]
        );
        // A later declaration adds its piece; the first keeps its bytes.
        let (c, d) = (start as usize + 2 * piece + 10, start as usize + 2 * piece + 20);
        assert!(shadow.declare_pre_state(&[(c, d)]));
        assert_eq!(shadow.sparse_pieces().expect("the same sparse holder").len(), 2, "two pieces");
        assert_eq!(
            shadow.pre_state.bytes_mut(piece + 100, 16).expect("the first piece stays"),
            &title[piece + 100..piece + 116]
        );
        assert_eq!(
            shadow.pre_state.bytes_mut(2 * piece + 10, 10).expect("the second piece exists"),
            &title[2 * piece + 10..2 * piece + 20]
        );
    }

    /// A declaration that arrives while an earlier flight still holds the range must not overwrite
    /// the piece that is that flight's merge reference (design section 148): only a piece the holder
    /// did not have is made and filled from title memory.
    #[test]
    fn a_declaration_keeps_the_piece_a_flight_in_the_air_is_compared_against() {
        let _serial = super::SPARSE_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        super::sparse_pre_state_for_test();
        let piece = super::PIECE;
        let mut title = vec![0u8; 2 * piece];
        for (i, byte) in title.iter_mut().enumerate() {
            *byte = (i % 251) as u8;
        }
        let start = title.as_ptr() as u64;
        let shadow = Shadow::unbacked_lazy(start, title.len() as u64);
        let (a, b) = (start as usize + 100, start as usize + 400);
        assert!(shadow.declare_pre_state(&[(a, b)]));
        // A declaration with no flight in the air refills the piece from title memory as before:
        // the send that follows puts those very bytes on the card, so they are the pre-state.
        for byte in &mut title[100..400] {
            *byte ^= 0x55;
        }
        assert!(shadow.declare_pre_state(&[(a, b)]));
        let refreshed: Vec<u8> = shadow.pre_state.bytes(100, 16).expect("the declared piece").to_vec();
        assert_eq!(refreshed, &title[100..116], "an ordinary declaration still takes title memory's bytes");
        let kept_later: Vec<u8> = shadow.pre_state.bytes(410, 10).expect("the same piece").to_vec();
        // The title writes the range while an earlier flight that declared it is still in the air:
        // the piece is that flight's reference and must keep the bytes it was sent.
        for byte in &mut title[100..500] {
            *byte ^= 0xFF;
        }
        shadow.writing(a, b);
        assert!(shadow.pending_covers(a, b - a), "the flight's range is in the air");
        // (Overlapping the flight's range, as a next submission's declaration of the same copy can.)
        let later = (a + 250, b + 100);
        super::sparse_decl_check_for_test(true);
        let seen = super::sparse_decl_stats();
        assert!(shadow.declare_pre_state(&[later]), "the later declaration is made");
        let now = super::sparse_decl_stats();
        super::sparse_decl_check_for_test(false);
        assert_eq!(
            shadow.pre_state.bytes(100, 16).expect("the piece stays").to_vec(),
            refreshed,
            "the flight in the air keeps its reference: the declaration did not fill it from title memory"
        );
        assert_eq!(
            shadow.pre_state.bytes(410, 10).expect("the later range's piece stays"),
            &kept_later[..],
            "the same piece is kept for a later declaration too"
        );
        assert!(now[0] > seen[0], "the declaration was looked at");
        assert!(now[1] > seen[1], "the piece it covered was already there");
        assert!(now[2] > seen[2], "the piece lies in an earlier flight's range");
        assert!(now[3] > seen[3], "its bytes were not title memory's: the old refill would have replaced them");
        assert!(now[4] > seen[4], "the bytes that would have been replaced are counted");
        assert!(now[5] > seen[5], "the declaration overlapped the earlier flight");
        // A piece the holder did not have is still made and filled from title memory.
        let (c, d) = (start as usize + piece + 10, start as usize + piece + 20);
        assert!(shadow.declare_pre_state(&[(c, d)]));
        assert_eq!(
            shadow.pre_state.bytes(piece + 10, 10).expect("the new piece"),
            &title[piece + 10..piece + 20],
            "a new piece takes title memory's bytes"
        );
    }
}


#[cfg(test)]
mod sparse_race_tests {
    use super::{
        PIECE, RACE_PIECE_GONE, Shadow, W_DECL, W_REFRESH, gen_writer, sparse_echo_stats, sparse_race_check_for_test, sparse_race_line,
        sparse_race_report, sparse_race_reset_for_test, sparse_race_stats,
    };
    /// The sparse figures are process-wide: the sparse test modules take the shared serial so the
    /// deltas and witness figures they assert are theirs.
    fn serial() -> std::sync::MutexGuard<'static, ()> {
        super::SPARSE_SERIAL.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A sparse piece's generation changes through two write paths (the declaration's fill and the
    /// refresh's fill), the writer tags name the paths, and a reader that reads the generation before
    /// and after a write detects the change (design section 150's next stage).
    #[test]
    fn a_pieces_generation_changes_when_two_paths_write_it_and_a_reader_detects_it() {
        let _serial = serial();
        super::sparse_pre_state_for_test();
        sparse_race_check_for_test(true);
        let piece = PIECE;
        let title: Vec<u8> = (0..3 * piece).map(|i| (i % 251) as u8).collect();
        let start = title.as_ptr() as u64;
        let shadow = Shadow::unbacked_lazy(start, title.len() as u64);
        // The declaration's fill stamps the piece with its own tag.
        assert!(shadow.declare_pre_state(&[(start as usize + 100, start as usize + 200)]));
        let declared = shadow.pre_state.stamp_of(100).expect("the declaration stamped the piece");
        assert_eq!(gen_writer(declared), W_DECL);
        // The reader's snapshot, then the refresh path (a title-sends copy: `copy` fills the piece
        // from title memory), and the generation is what the reader sees change.
        let before = shadow.pre_state.stamp_of(100).expect("the piece is stamped");
        shadow.copy(start as usize + 100, start as usize + 200);
        let after = shadow.pre_state.stamp_of(100).expect("the refresh stamped the piece");
        assert_eq!(gen_writer(after), W_REFRESH, "the refresh's fill is tagged as such");
        assert_ne!(before, after, "the reader sees the generation change");
        assert_ne!(declared, after);
        // The piece holds the refresh's bytes (title memory's, which did not change).
        assert_eq!(shadow.pre_state.bytes(100, 16).expect("the piece"), &title[100..116]);
        sparse_race_check_for_test(false);
    }

    /// The line is printed with every figure at zero when the switch is on (through the test
    /// setter): a clean run's report then proves the witness was armed. The report adds the samples
    /// when there are any.
    #[test]
    fn the_race_line_prints_zeros_with_the_switch_on() {
        let _serial = serial();
        sparse_race_check_for_test(true);
        sparse_race_reset_for_test();
        let line = sparse_race_line();
        assert!(
            line.starts_with("; sparse race witness (VICTORY_SPARSE_RACE_CHECK): 0 declaration-write stamp changes"),
            "{line}"
        );
        assert_eq!(line.matches(" 0 ").count(), 7, "all seven figures are zero: {line}");
        assert_eq!(sparse_race_report(), line, "with no sample the report is the line");
        // A witness keeps a sample, and the report prints it: copy, offsets, generations and path.
        let title = vec![0x33u8; 2 * PIECE];
        let start = title.as_ptr() as u64;
        let shadow = Shadow::unbacked_lazy(start, title.len() as u64);
        super::race_seen(RACE_PIECE_GONE, &shadow, 0x40, 16, Some(7), None, "test-site");
        let report = sparse_race_report();
        assert!(report.contains("samples"), "{report}");
        assert!(report.contains("test-site"), "{report}");
        assert_ne!(report, line);
        sparse_race_reset_for_test();
        sparse_race_check_for_test(false);
    }

    /// A declaration fill under a merge's write is counted (the per-copy count a merge body holds,
    /// [`Shadow::ref_writing`]); the locked call path (`promote`'s fill, which holds `merging` itself)
    /// is not the fill-under-another-thread's-lock the E6 probe counts, and with no merge writing
    /// there is nothing for the witness's fill-under-merge figure either.
    #[test]
    fn a_fill_under_a_merge_write_is_counted_and_the_locked_path_is_not() {
        let _serial = serial();
        super::sparse_pre_state_for_test();
        sparse_race_check_for_test(true);
        sparse_race_reset_for_test();
        let piece = PIECE;
        let title = vec![0x5Au8; 2 * piece];
        let start = title.as_ptr() as u64;
        let range = (start as usize + 100, start as usize + 200);
        let shadow = Shadow::unbacked_lazy(start, title.len() as u64);
        // The locked call path: `promote` takes `merging.write` itself and fills under it, with no
        // merge writing the copy: nothing is counted under a merge.
        assert!(shadow.promote(&[range]), "the holder is made");
        assert_eq!(sparse_race_stats()[4], 0, "no merge was writing: the locked fill is not counted under one");
        // A merge (a card merge takes no `merging` lock) is writing this copy's piece: the next
        // declaration fill runs under it.
        shadow.ref_writing_for_test(1);
        let before = sparse_race_stats();
        assert!(shadow.declare_pre_state(&[range]), "the fill is made");
        let after = sparse_race_stats();
        assert_eq!(after[4], before[4] + 1, "the fill under the merge is counted");
        shadow.ref_writing_for_test(0);
        // The locked path's own probe: `promote` holds `merging.write`, so its try_write must not be
        // taken for another thread's (SPARSE_ECHO's figure 0, the merge-during-declaration pair).
        let lazy = Shadow::unbacked_lazy(start, title.len() as u64);
        let echo_before = sparse_echo_stats()[0];
        assert!(lazy.promote(&[(start as usize + 300, start as usize + 400)]));
        assert_eq!(sparse_echo_stats()[0], echo_before, "the locked path does not probe its own lock");
        assert_eq!(sparse_race_stats()[4], after[4], "still no merge writing: nothing is counted");
        sparse_race_check_for_test(false);
    }
}

#[cfg(test)]
mod sparse_pre_state_tests {
    use super::{PIECE, PreState, pre_state_stats};
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};


    /// A page of ours for the title's bytes, as the merge reads them.
    struct Page(*mut u8);

    impl Page {
        fn new() -> Page {
            // SAFETY: fresh, zero-filled process pages, owned by this page until it drops.
            let at = unsafe { VirtualAlloc(std::ptr::null(), PIECE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) }.cast::<u8>();
            assert!(!at.is_null());
            Page(at)
        }
    }

    impl Drop for Page {
        fn drop(&mut self) {
            // SAFETY: our allocation, released once.
            unsafe { VirtualFree(self.0.cast(), 0, MEM_RELEASE) };
        }
    }

    /// A sparse holder is made, its pieces exist only where asked, its bytes are the copy's, and
    /// the figures count them.
    #[test]
    fn the_sparse_holder_stores_only_the_pieces_it_is_given() {
        let _serial = super::SPARSE_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let holder = PreState::dense(std::ptr::null_mut(), (2 * PIECE) as u64);
        assert!(holder.is_none());
        let before = pre_state_stats();
        assert!(holder.install_sparse(0x1000_0000));
        assert!(holder.is_sparse());
        assert!(!holder.is_none());
        // Nothing is there before the declaration that makes a piece.
        assert!(holder.bytes_mut(0, 16).is_none());
        assert!(holder.ptr(PIECE + 8).is_none());
        // The declaration: a range inside the second piece.
        assert!(holder.ensure(PIECE + 100, 200));
        let after = pre_state_stats();
        assert_eq!(after[0], before[0] + 1, "one piece");
        assert_eq!(after[1], before[1] + PIECE as u64, "one piece's bytes");
        assert_eq!(after[2], before[2] + 1, "one copy holding a sparse pre-state");
        // Its bytes are the copy's: written into the piece and read back.
        let data: Vec<u8> = (0..200u32).map(|i| (i * 13 + 5) as u8).collect();
        assert!(holder.write(PIECE + 100, &data));
        assert_eq!(holder.bytes_mut(PIECE + 100, 200).expect("the piece has the bytes"), &data[..]);
        assert_eq!(holder.bytes(PIECE + 100, 200), Some(&data[..]));
        // SAFETY: inside the piece's mapping.
        assert_eq!(unsafe { *holder.ptr(PIECE + 100).expect("the piece has the pointer") }, data[0]);
    }

    /// The merge's reference through a sparse piece is the three-way rule, as through a dense one.
    #[test]
    fn the_merge_reads_a_sparse_piece_as_its_reference() {
        let _serial = super::SPARSE_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        assert!(crate::safecopy::on());
        let title = Page::new();
        let sent: Vec<u8> = (0..PIECE).map(|i| (i * 37 % 251) as u8).collect();
        let mut card = sent.clone();
        let mut title_now = sent.clone();
        card[10] ^= 0xFF;
        title_now[20] ^= 0xFF;
        // SAFETY: the title page, PIECE bytes.
        unsafe { std::ptr::copy_nonoverlapping(title_now.as_ptr(), title.0, PIECE) };
        let holder = PreState::dense(std::ptr::null_mut(), PIECE as u64);
        assert!(holder.install_sparse(0));
        assert!(holder.ensure(0, PIECE));
        assert!(holder.write(0, &sent));
        let held = holder.ptr(0).expect("the piece has the pointer");
        // SAFETY: the title page, PIECE bytes each; the piece's mapping.
        let merged = unsafe { crate::safecopy::merge(title.0, card.as_ptr(), held, PIECE, false) };
        assert!(merged.there);
        // SAFETY: the title page.
        assert_eq!(unsafe { *title.0.add(10) }, card[10], "the card's byte goes in");
        // SAFETY: the title page.
        assert_eq!(unsafe { *title.0.add(20) }, title_now[20], "the title's byte stays");
        // SAFETY: the piece's mapping.
        assert_eq!(unsafe { *held.add(10) }, card[10], "the reference takes the card's byte");
    }
}

#[cfg(test)]
mod window_reuse_tests {
    use super::{Shadow, covering_near};
    use std::sync::Arc;

    /// The smallest window that holds the ask serves it: the covering scan picks it, not a larger
    /// window that also covers, and a range no window holds is not served.
    #[test]
    fn reuse_finds_the_smallest_covering_window() {
        let big = Shadow::unbacked_lazy(0, 1 << 20);
        let small = Shadow::unbacked_lazy(0x1000, 0x1000);
        let mut map = std::collections::BTreeMap::new();
        map.insert((0u64, 1u64 << 20), big.clone());
        map.insert((0x1000u64, 0x1000u64), small.clone());
        let found = covering_near(&map, 0x1800, 0x2000).expect("the small window covers it");
        assert!(Arc::ptr_eq(&found, &small), "the smallest covering window, not the big one");
        assert!(covering_near(&map, 0x1800, 0x2_0000).is_some(), "the big window covers the wider ask");
        assert!(covering_near(&map, 0x30_0000, 0x30_1000).is_none(), "no window holds it");
    }
}

#[cfg(test)]
mod window_page_device_tests {
    use super::{arena_one, by_address, window_page};

    /// Round-152 F1 (`docs/research/s4-residual-audit.md`): a title page window asks for its own copy
    /// and keeps the title page as its span, whichever arena mode holds the arenas. Before the fix
    /// the small-buffer window branch called `by_address`, whose one-buffer route gives the copy the
    /// arena buffer's GPU virtual address as its span, and the refreshes/write declarations the
    /// window's caller keys on the title address were clamped away. Skipped where there is no device
    /// or no window memory.
    #[test]
    fn a_title_window_keeps_the_title_page_while_the_arena_gives_the_buffer_address() {
        let Some(_host) = crate::host::host() else { return };
        let (page, len) = (0x8_0000u64, 64 << 10);
        let Some(window) = window_page(page, len) else {
            eprintln!("no window memory here: the window copy's span is skipped");
            return;
        };
        assert_eq!(window.span(), (page, len), "the window keeps the title page's addresses");
        assert!(!window.one_buffer_arena(), "the window is not the one-buffer arena's copy");
        if arena_one() {
            // What the branch must NOT get: the arena's copy, whose span is its buffer's GPU VA.
            let arena = by_address(page, len).expect("the one-buffer arena copy");
            assert!(arena.one_buffer_arena(), "the arena copy is the one-buffer one");
            assert_ne!(arena.span().0, page, "the arena copy's span is the buffer's GPU address, not a title page");
        }
    }
}
