//! The clamp ring (design section 143 option (b), section 150): what the
//! indirect argument clamp clamped, captured on the GPU in memory the CPU
//! maps, so the removal report can name the record the failing
//! EXECUTEINDIRECT actually read.
//!
//! VICTORY_INDIRECT_CLAMP_RING=1 (off by default; asked for): an indirect
//! execution that is not clamped in a batch (crate::draw::State::execute_indirect)
//! reserves n ring entries, hands the first seq and the ring to the watched
//! variant of the clamp pass (crate::indirect's WATCH), and notes which
//! execution read them. The watched pass writes twelve words for each record
//! it clamps into the ring at (seq + record) & (SLOTS - 1):
//!
//! - words 0-4: the record's source words, as the title's copy held them
//!   before the clamp;
//! - words 5-9: the words the clamp wrote, which the execution then read;
//! - word 10: the effective count (a count buffer may bound it on the card);
//! - word 11: the check, written last: the record's seq xor an FNV-1a of the
//!   ten words, so a torn entry is told from a whole one (check, intact).
//!
//! The journal here is what the ring alone cannot say: for each reserved
//! record, the frame, the list (its address: a host list has no number unless
//! the debug layer names it), the list's title calls, the execution ordinal,
//! the pipeline and its name (which carries the shader's content hash), the
//! kind, the stride and step, the record's index in the clamp, the title
//! address the records came from and the flags (a window clamped ahead).
//! note_exec marks the entry of the execution that read it; the report
//! (at_removal) prints the newest executed records the ring holds whole, the
//! executions noted after them that are not in the ring - the ones the card
//! stopped before running - and, per host list, the newest whole record it
//! holds. Each entry also carries its list's command list as a COM pointer,
//! which is what the device-removed data names the stopped list by: host.rs
//! calls faulting_list with it before at_removal, and the report then marks
//! that list and counts what the journal holds for it.
//!
//! The ring is 6 MiB of host memory the CPU maps, made as an L0 write-back
//! shared buffer (Host::shared_buffer_own: a UAV the CPU reads) and never
//! moved or unmapped; the journal is at most 64 Ki records, about 3.5 MiB.
//! Both are made at the first captured clamp and only with the switch on:
//! with it off every entry point of this module is a load of the switch.
//!
//! shortcut: the reservation is made on the CPU before the pass is recorded,
//! so the slot is the record's seq, not the order the card runs the passes (a
//! list recorded on another thread may run before an older one): the report
//! trusts a slot only when the seq it names is the one expected, and the
//! ring's SLOTS entries are far more than the executions in flight at once.
//! Batched executions are captured too (crate::indirect::batch): a batch's
//! clamp pass is recorded before its jobs exist, so each job's seq is written
//! into its fourth table word when the job is added (seq + 1; 0: this job is
//! not captured), and the watched batch pass writes the one record it clamps
//! per job with the same twelve words at that seq (the effective count is 1:
//! a job is one record, and a job two executions share has one entry).

// The report's entry points (line, at_removal, settled, ring_view) are called
// from host.rs, wired there once this lands: until then nothing in the crate
// calls them.
#![allow(dead_code)]

use std::collections::{HashSet, VecDeque};
use std::fmt::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::core::Interface;

use crate::host::HostList;

/// The ring's entries: 2^17, of twelve words each.
pub(crate) const SLOTS: u32 = 1 << 17;
/// The words of one entry: source 5, clamped 5, effective count, check.
pub(crate) const WORDS: usize = 12;
/// The ring's bytes: 6 MiB in host memory the CPU maps.
pub(crate) const BYTES: u64 = SLOTS as u64 * WORDS as u64 * 4;
/// The records the journal keeps; the oldest are let go.
const JOURNAL: usize = 1 << 16;
/// The entries the report and the frame line look at, newest first.
const REPORT_MOST: usize = 64;
/// The pipelines the registry names.
const PIPELINES: usize = 4096;

/// The reservation is a window clamped ahead of its draws
/// (crate::indirect::bound_ahead).
pub(crate) const AHEAD: u32 = 1;
/// The reservation is one job of a batch clamp (crate::indirect::batch): one
/// record, one ring entry, its seq in the job's fourth table word.
pub(crate) const BATCHED: u32 = 2;

/// Whether the clamp ring is on (VICTORY_INDIRECT_CLAMP_RING=1; off by
/// default). Read once.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_INDIRECT_CLAMP_RING").is_some_and(|v| v == "1"))
}

/// Where one clamp's records are to be captured: its first ring seq and the
/// ring's GPU address (the watched clamp's u2 root argument).
#[derive(Clone, Copy)]
pub(crate) struct Watch {
    /// The first record's seq; record i's is seq + i.
    pub(crate) seq: u32,
    /// The ring's GPU virtual address.
    pub(crate) ring: u64,
}

/// The list and pipeline a reservation or an execution is for.
#[derive(Clone, Copy)]
pub(crate) struct Ctx<'a> {
    pub(crate) list: &'a HostList,
    pub(crate) pipeline: usize,
    pub(crate) name: &'a str,
}

/// One reserved record, as the CPU knows it. exec == 0: reserved but not
/// noted as an execution's (a record of a window the title never read, or a
/// clamp whose execution never recorded).
#[derive(Clone, Copy, Default)]
struct Entry {
    seq: u32,
    frame: u32,
    /// The host list's address (no number is obtainable without the debug
    /// layer's name: crate::host::list_number).
    list: u64,
    /// The list's command list, as its COM pointer: what the device-removed
    /// data names a stopped list by (faulting_list, HostList's list field).
    cmd: u64,
    /// The list's title calls when the record was reserved, then noted.
    calls: u64,
    /// The execution's ordinal (1 and up), or 0.
    exec: u64,
    /// The title virtual address the records came from.
    addr: u64,
    pipeline: u32,
    stride: u32,
    kind: u16,
    /// The record's index in the clamp (which slot of its window).
    idx: u16,
    flags: u8,
}

impl Entry {
    fn executed(&self) -> bool {
        self.exec != 0
    }

    fn ahead(&self) -> bool {
        self.flags & AHEAD as u8 != 0
    }

    fn batched(&self) -> bool {
        self.flags & BATCHED as u8 != 0
    }
}

/// The CPU's journal: the newest JOURNAL reservations, oldest let go.
#[derive(Default)]
struct Journal {
    entries: VecDeque<Entry>,
    /// Entries let go from the front before their execution was noted.
    dropped: u64,
}

impl Journal {
    /// Keeps room for the whole journal now, so a hot list thread does not
    /// grow it a doubling at a time.
    fn keep_room(&mut self) {
        if self.entries.capacity() < JOURNAL {
            self.entries.reserve_exact(JOURNAL - self.entries.len());
        }
    }

    fn push(&mut self, entry: Entry) {
        if self.entries.len() == JOURNAL {
            self.entries.pop_front();
            self.dropped += 1;
        }
        self.entries.push_back(entry);
    }

    /// Marks the entry of seq as the one execution ordinal read. The
    /// reserving thread notes it a few commands later, so the entry is near
    /// the back; older ones (a window's records drawn later) are searched for
    /// to the front.
    fn note(&mut self, seq: u32, ordinal: u64) -> bool {
        if let Some(entry) = self.entries.iter_mut().rev().find(|entry| entry.seq == seq) {
            entry.exec = ordinal;
            return true;
        }
        false
    }
}

/// The ring in host memory the CPU maps: the GPU writes it, the CPU reads it.
struct Ring {
    /// Held for the ring's life: the memory stays and never unmaps.
    _buffer: ID3D12Resource,
    /// Its GPU virtual address, the watched clamp's u2 root argument.
    gpu: u64,
    /// SLOTS * WORDS mapped words, twelve an entry.
    data: *mut u32,
}

// SAFETY: a D3D12 resource is free-threaded, and the mapping is the process's
// (the CPU only reads it; the GPU writes it).
unsafe impl Send for Ring {}
// SAFETY: as above.
unsafe impl Sync for Ring {}

static RING: std::sync::OnceLock<Option<Ring>> = std::sync::OnceLock::new();
static RING_ASKED: std::sync::Once = std::sync::Once::new();
static JOURNAL_AT: Mutex<Journal> = Mutex::new(Journal { entries: VecDeque::new(), dropped: 0 });
/// The seq the next reservation gets; it wraps with the ring.
static HEAD: AtomicU32 = AtomicU32::new(0);
/// Records reserved and executions noted, since the start.
static RESERVED: AtomicU64 = AtomicU64::new(0);
static EXECUTED: AtomicU64 = AtomicU64::new(0);
/// The same, as of the last frame line.
static RESERVED_LAST: AtomicU64 = AtomicU64::new(0);
static EXECUTED_LAST: AtomicU64 = AtomicU64::new(0);
/// Execution ordinals handed out.
static ORDINALS: AtomicU64 = AtomicU64::new(0);
/// The one-record/window watched clamp's shader did not compile: the stock
/// clamp ran, and no one-record record is captured (crate::indirect falls
/// back to it).
static MISSING: AtomicBool = AtomicBool::new(false);
/// The batched watched clamp's shader did not compile: the batch pass is the
/// stock one, and batched jobs are not captured (crate::indirect::batch falls
/// back to it).
static BATCH_MISSING: AtomicBool = AtomicBool::new(false);

/// The one-record/window watched clamp was not made (it did not compile): the
/// report says so. Called by crate::indirect's fallback.
pub(crate) fn watch_missing() {
    MISSING.store(true, Ordering::Relaxed);
}

/// The batched watched clamp was not made (it did not compile): the report
/// says so. Called by crate::indirect's fallback.
pub(crate) fn batch_watch_missing() {
    BATCH_MISSING.store(true, Ordering::Relaxed);
}

/// The host list the removal is about, as the device-removed report knows it:
/// its command list's COM pointer (the stopped list DRED names), or the host
/// list's address as the entries print it - either is matched. Set before
/// at_removal; its section then marks that list and counts what the journal
/// holds for it. 0: not known.
static FAULT: AtomicU64 = AtomicU64::new(0);

/// Notes the list a removal is about: raw is its command list's COM pointer
/// (DRED's stopped list) or its host list's address. Called by host.rs's
/// removal report before at_removal, when the faulting list is known.
pub(crate) fn faulting_list(raw: usize) {
    FAULT.store(raw as u64, Ordering::Relaxed);
}

/// The ring's GPU address for the watched clamp's root argument: None with
/// the switch off or the ring not made.
pub(crate) fn gpu() -> Option<u64> {
    if !on() {
        return None;
    }
    RING.get().and_then(Option::as_ref).map(|ring| ring.gpu)
}

/// The ring's GPU address, made now if it is not yet: the batched clamp's pass
/// is recorded before its jobs (and their seqs) exist, so it asks for the ring
/// before any job reserved a slot. None with the switch off or no memory.
pub(crate) fn ensured() -> Option<u64> {
    if !on() {
        return None;
    }
    ring().map(|ring| ring.gpu)
}

/// Where seq's records are to be captured, for crate::indirect's clamp: None
/// with the switch off or the ring not made (the stock clamp runs).
pub(crate) fn watch(seq: u32) -> Option<Watch> {
    Some(Watch { seq, ring: gpu()? })
}

/// The ring's entry a seq belongs to: the slots wrap around.
pub(crate) fn slot(seq: u32) -> u32 {
    seq & (SLOTS - 1)
}

/// The check the watched clamp writes last: the record's seq xor an FNV-1a
/// of its ten source and clamped words, byte by byte (little-endian). The
/// shader's fnv_word computes the same.
pub(crate) fn check(seq: u32, src: [u32; 5], dst: [u32; 5]) -> u32 {
    let mut h: u32 = 2_166_136_261;
    for word in src.iter().chain(dst.iter()) {
        for byte in word.to_le_bytes() {
            h ^= u32::from(byte);
            h = h.wrapping_mul(16_777_619);
        }
    }
    h ^ seq
}

/// Whether the ring's words for seq are whole: the check written last names
/// seq and hashes the ten words read.
pub(crate) fn intact(seq: u32, words: &[u32; WORDS]) -> bool {
    let src = [words[0], words[1], words[2], words[3], words[4]];
    let dst = [words[5], words[6], words[7], words[8], words[9]];
    words[11] == check(seq, src, dst)
}

/// The twelve words a watched clamp writes for seq (the shader's layout), for
/// tests.
#[cfg(test)]
pub(crate) fn encode(seq: u32, src: [u32; 5], dst: [u32; 5], eff: u32) -> [u32; WORDS] {
    [src[0], src[1], src[2], src[3], src[4], dst[0], dst[1], dst[2], dst[3], dst[4], eff, check(seq, src, dst)]
}

/// The ring, made at the first captured clamp: 6 MiB in host memory the CPU
/// maps (write-back L0, a UAV the GPU writes and the CPU reads).
fn ring() -> Option<&'static Ring> {
    crate::host::made_aside(&RING, &RING_ASKED, "victory-clamp-ring", make_ring)
}

fn make_ring() -> Option<Ring> {
    let began = std::time::Instant::now();
    let host = crate::host::host()?;
    let Some((buffer, data)) = host.shared_buffer_own(BYTES) else {
        tracing::warn!(
            bytes = BYTES,
            "the clamp ring (VICTORY_INDIRECT_CLAMP_RING=1): no host memory the CPU maps; no executed record is captured"
        );
        return None;
    };
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() };
    tracing::info!(
        bytes = BYTES,
        slots = SLOTS,
        ms = began.elapsed().as_millis() as u64,
        "the clamp ring is mapped: the watched clamp writes what each indirect execution reads (design section 143 option b)"
    );
    Some(Ring { _buffer: buffer, gpu, data: data.cast() })
}

/// The journal, locked.
fn journal() -> std::sync::MutexGuard<'static, Journal> {
    JOURNAL_AT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Reserves n ring entries for a clamp of n records (record i's seq is
/// seq + i), and returns the first: None with the switch off, the ring not
/// made, or the watched clamp known not to compile. flags is AHEAD for a
/// window clamped ahead; addr is the title virtual address the records came
/// from.
pub(crate) fn reserve(ctx: Ctx<'_>, kind: u32, stride: u32, n: u32, addr: u64, flags: u32) -> Option<u32> {
    // A batch's jobs are captured even when the one-record watched clamp did
    // not compile: the two watched passes are independent.
    if !on() || n == 0 || (MISSING.load(Ordering::Relaxed) && flags & BATCHED == 0) {
        return None;
    }
    ring()?;
    let seq = HEAD.fetch_add(n, Ordering::Relaxed);
    let pipeline = pipeline_id(ctx.pipeline, ctx.name);
    let frame = u32::try_from(crate::frame::current()).unwrap_or(u32::MAX);
    let list = std::ptr::from_ref(ctx.list) as usize as u64;
    // The command list, for the device-removed data's stopped list.
    let cmd = ctx.list.list.as_raw() as usize as u64;
    let calls = ctx.list.title_calls();
    {
        let mut journal = journal();
        journal.keep_room();
        for i in 0..n {
            journal.push(Entry {
                seq: seq.wrapping_add(i),
                frame,
                list,
                cmd,
                calls,
                exec: 0,
                addr,
                pipeline,
                stride,
                kind: u16::try_from(kind).unwrap_or(u16::MAX),
                idx: u16::try_from(i).unwrap_or(u16::MAX),
                flags: u8::try_from(flags & (AHEAD | BATCHED)).unwrap_or_default(),
            });
        }
    }
    RESERVED.fetch_add(u64::from(n), Ordering::Relaxed);
    Some(seq)
}

/// Notes that an execution read the ring entry seq (the execution whose clamp
/// reserved it).
pub(crate) fn note_exec(seq: u32, ctx: Ctx<'_>) {
    if !on() {
        return;
    }
    let ordinal = ORDINALS.fetch_add(1, Ordering::Relaxed) + 1;
    let pipeline = pipeline_id(ctx.pipeline, ctx.name);
    let calls = ctx.list.title_calls();
    let mut journal = journal();
    let Some(entry) = journal.entries.iter_mut().rev().find(|entry| entry.seq == seq) else {
        return;
    };
    entry.exec = ordinal;
    entry.pipeline = pipeline;
    entry.calls = calls;
    entry.cmd = ctx.list.list.as_raw() as usize as u64;
    drop(journal);
    EXECUTED.fetch_add(1, Ordering::Relaxed);
}

/// The twelve words of seq's entry as the ring holds them now.
fn read(ring: &Ring, seq: u32) -> [u32; WORDS] {
    let at = slot(seq) as usize * WORDS;
    let mut words = [0; WORDS];
    for (i, word) in words.iter_mut().enumerate() {
        // SAFETY: at is inside the ring's mapping (SLOTS * WORDS words); the
        // GPU writes it, the CPU only reads.
        *word = unsafe { std::ptr::read_volatile(ring.data.add(at + i)) };
    }
    words
}

/// The pipelines the journal names.
#[derive(Default)]
struct Registry {
    ids: std::collections::HashMap<usize, u32>,
    names: Vec<String>,
}

fn registry() -> &'static Mutex<Registry> {
    static REGISTRY: std::sync::OnceLock<Mutex<Registry>> = std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(Registry::default()))
}

/// The id of pipeline pso (a host object), named name: the same every time.
/// Past PIPELINES pipelines u32::MAX ("another pipeline").
fn pipeline_id(pso: usize, name: &str) -> u32 {
    let mut registry = registry().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&id) = registry.ids.get(&pso) {
        return id;
    }
    if registry.names.len() >= PIPELINES {
        return u32::MAX;
    }
    let id = registry.names.len() as u32;
    registry.names.push(if name.is_empty() { "a pipeline".to_owned() } else { name.to_owned() });
    registry.ids.insert(pso, id);
    id
}

/// The name of pipeline id id.
fn pipeline_name(id: u32) -> String {
    if id == u32::MAX {
        return "another pipeline".to_owned();
    }
    registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .names
        .get(id as usize)
        .cloned()
        .unwrap_or_else(|| "a pipeline".to_owned())
}

/// One executed record as the ring and the journal hold it, for the report.
pub(crate) struct Seen {
    pub(crate) seq: u32,
    pub(crate) frame: u32,
    pub(crate) list: u64,
    pub(crate) calls: u64,
    pub(crate) exec: u64,
    pub(crate) pipeline: String,
    pub(crate) kind: u32,
    pub(crate) stride: u32,
    pub(crate) addr: u64,
    pub(crate) record: u32,
    pub(crate) ahead: bool,
    /// A batch job's one record (crate::indirect::batch).
    pub(crate) batched: bool,
    /// The source and clamped words, the effective count, and whether the
    /// entry's check holds (the GPU wrote it whole).
    pub(crate) src: [u32; 5],
    pub(crate) dst: [u32; 5],
    pub(crate) eff: u32,
    pub(crate) whole: bool,
}

impl Seen {
    fn of(entry: &Entry, words: &[u32; WORDS]) -> Seen {
        Seen {
            seq: entry.seq,
            frame: entry.frame,
            list: entry.list,
            calls: entry.calls,
            exec: entry.exec,
            pipeline: pipeline_name(entry.pipeline),
            kind: u32::from(entry.kind),
            stride: entry.stride,
            addr: entry.addr,
            record: u32::from(entry.idx),
            ahead: entry.ahead(),
            batched: entry.batched(),
            src: [words[0], words[1], words[2], words[3], words[4]],
            dst: [words[5], words[6], words[7], words[8], words[9]],
            eff: words[10],
            whole: intact(entry.seq, words),
        }
    }
}

/// The newest executed entries the journal holds, oldest first, with the ring
/// words each is at now: REPORT_MOST at most. None with the switch off or the
/// ring not made.
pub(crate) fn ring_view() -> Option<Vec<Seen>> {
    if !on() {
        return None;
    }
    let ring = RING.get().and_then(Option::as_ref)?;
    let journal = journal();
    let mut seen: Vec<Seen> = Vec::new();
    for entry in journal.entries.iter().rev().filter(|entry| entry.executed()) {
        seen.push(Seen::of(entry, &read(ring, entry.seq)));
        if seen.len() == REPORT_MOST {
            break;
        }
    }
    seen.reverse();
    Some(seen)
}

/// Whether every executed record the journal still holds has its ring entry
/// whole: the watched clamp passes ran and their writes are there. False if
/// the ring cannot be made; true with the switch off or nothing executed.
pub(crate) fn settled() -> bool {
    if !on() {
        return true;
    }
    match RING.get() {
        None => true,
        Some(None) => false,
        Some(Some(ring)) => {
            let journal = journal();
            journal
                .entries
                .iter()
                .rev()
                .filter(|entry| entry.executed())
                .take(REPORT_MOST)
                .all(|entry| intact(entry.seq, &read(ring, entry.seq)))
        }
    }
}

/// The frame line of the capture, for the report's frame lines: the records
/// reserved and executions noted since the last line, and how many of the
/// newest executed records are whole in the ring. Empty with the switch off,
/// before anything was captured, or before a line's worth of work.
pub(crate) fn line() -> String {
    if !on() {
        return String::new();
    }
    let reserved = RESERVED.load(Ordering::Relaxed);
    let executed = EXECUTED.load(Ordering::Relaxed);
    let new_reserved = reserved.saturating_sub(RESERVED_LAST.swap(reserved, Ordering::Relaxed));
    let new_executed = executed.saturating_sub(EXECUTED_LAST.swap(executed, Ordering::Relaxed));
    if new_reserved == 0 && new_executed == 0 {
        return String::new();
    }
    let Some(ring) = RING.get().and_then(Option::as_ref) else {
        if MISSING.load(Ordering::Relaxed) {
            return "the clamp ring (VICTORY_INDIRECT_CLAMP_RING=1): the watched clamp did not compile, the stock clamp runs and nothing is captured".to_owned();
        }
        return "the clamp ring (VICTORY_INDIRECT_CLAMP_RING=1): no ring to write records into".to_owned();
    };
    let journal = journal();
    let mut whole = 0u32;
    let mut torn = 0u32;
    for entry in journal.entries.iter().rev().filter(|entry| entry.executed()) {
        if whole + torn == REPORT_MOST as u32 {
            break;
        }
        if intact(entry.seq, &read(ring, entry.seq)) {
            whole += 1;
        } else {
            torn += 1;
        }
    }
    let dropped = journal.dropped;
    drop(journal);
    let mut text = format!(
        "the clamp ring (VICTORY_INDIRECT_CLAMP_RING=1): {new_reserved} records reserved and {new_executed} executions \
         noted since the last line; of the newest executed records in the journal {whole} are whole in the ring, {torn} \
         are not (their clamp passes are in flight, or were not watched); {dropped} old journal entries let go"
    );
    if MISSING.load(Ordering::Relaxed) {
        text.push_str("; the one-record watched clamp did not compile (the stock clamp ran)");
    }
    if BATCH_MISSING.load(Ordering::Relaxed) {
        text.push_str("; the batched watched clamp did not compile (the stock batch clamp ran)");
    }
    text
}

/// The distinct lists the report names, and the executions it counts per list.
const REPORT_LISTS: usize = 8;

/// The newest whole entry of each of up to REPORT_LISTS distinct lists, newest
/// first: the report's per-list section. Entries of a list already named are
/// skipped, and a list whose newest executions are torn is still named by its
/// newest whole one.
fn newest_per_list<'a>(
    entries: impl Iterator<Item = &'a Entry>,
    mut whole: impl FnMut(&Entry) -> bool,
) -> Vec<&'a Entry> {
    let mut lists = HashSet::new();
    let mut out = Vec::new();
    for entry in entries {
        if !entry.executed() || lists.contains(&entry.list) {
            continue;
        }
        if whole(entry) {
            lists.insert(entry.list);
            out.push(entry);
            if out.len() == REPORT_LISTS {
                break;
            }
        }
    }
    out
}

/// What the journal holds for one list of the report.
#[derive(Default)]
struct ListTally {
    /// Entries the journal still holds for it (reserved, executed or not).
    entries: u64,
    /// Of those, the ones an execution was noted for.
    executions: u64,
    /// Of its newest REPORT_LISTS executions, how many are whole in the ring.
    whole: u32,
    /// And how many are not.
    not: u32,
}

/// The tally of the entries is names, and the newest whole execution among
/// them.
fn tally_list<'a>(
    entries: impl Iterator<Item = &'a Entry>,
    mut is: impl FnMut(&Entry) -> bool,
    mut whole: impl FnMut(&Entry) -> bool,
) -> (ListTally, Option<&'a Entry>) {
    let mut tally = ListTally::default();
    let mut newest = None;
    for entry in entries {
        if !is(entry) {
            continue;
        }
        tally.entries += 1;
        if !entry.executed() {
            continue;
        }
        tally.executions += 1;
        let is_whole = whole(entry);
        if tally.executions <= REPORT_LISTS as u64 {
            if is_whole {
                tally.whole += 1;
            } else {
                tally.not += 1;
            }
        }
        if is_whole && newest.is_none() {
            newest = Some(entry);
        }
    }
    (tally, newest)
}

/// The newest `most` whole executions of the entries `is` names, newest
/// first, and how many whole executions there are in all.
fn newest_whole<'a>(
    entries: impl Iterator<Item = &'a Entry>,
    mut is: impl FnMut(&Entry) -> bool,
    mut whole: impl FnMut(&Entry) -> bool,
    most: usize,
) -> (u64, Vec<&'a Entry>) {
    let mut total = 0;
    let mut out = Vec::new();
    for entry in entries {
        if !entry.executed() || !is(entry) || !whole(entry) {
            continue;
        }
        total += 1;
        if out.len() < most {
            out.push(entry);
        }
    }
    (total, out)
}

/// The removal report of the capture: the newest executed records the ring
/// holds whole (the last one first), what the GPU was to read for each, the
/// executions noted after them that are not in the ring - the ones the card
/// stopped before they ran - and, per host list, the newest whole record the
/// journal holds, so the list DRED stopped (faulting_list) can be read
/// against what its clamps wrote. Empty with the switch off.
pub(crate) fn at_removal() -> String {
    if !on() {
        return String::new();
    }
    let reserved = RESERVED.load(Ordering::Relaxed);
    let executed = EXECUTED.load(Ordering::Relaxed);
    let mut text = String::new();
    let _ = write!(text, "the clamp ring (VICTORY_INDIRECT_CLAMP_RING=1): {reserved} records reserved, {executed} executions noted");
    let ring = match RING.get() {
        None => {
            text.push_str("; no indirect execution was reserved with the switch on, so nothing is captured");
            return text;
        }
        Some(None) => {
            text.push_str("; the ring was not made (no host memory the CPU maps), so no executed record is captured");
            return text;
        }
        Some(Some(ring)) => ring,
    };
    if MISSING.load(Ordering::Relaxed) {
        text.push_str(
            "; the one-record watched clamp did not compile, so one-record and window records are not captured \
             (the stock clamp ran)",
        );
    }
    if BATCH_MISSING.load(Ordering::Relaxed) {
        text.push_str(
            "; the batched watched clamp did not compile, so batch jobs are not captured (the stock batch clamp ran)",
        );
    }
    let journal = journal();
    let _ = write!(text, "; {} old journal entries let go", journal.dropped);
    let mut history: Vec<Seen> = Vec::new();
    let mut missing: Vec<Seen> = Vec::new();
    let mut last: Option<Seen> = None;
    for entry in journal.entries.iter().rev() {
        if !entry.executed() {
            continue;
        }
        let words = read(ring, entry.seq);
        if last.is_none() {
            if intact(entry.seq, &words) {
                last = Some(Seen::of(entry, &words));
            } else if missing.len() < 8 {
                missing.push(Seen::of(entry, &words));
            }
        } else if intact(entry.seq, &words) {
            if history.len() == 3 {
                break;
            }
            history.push(Seen::of(entry, &words));
        }
    }
    match last {
        None => {
            text.push_str(
                "; none of the executed records the journal still holds is whole in the ring: the watched clamp passes did \
                 not run (the stock clamp ran?) or their writes were overwritten",
            );
            if executed == 0 {
                text.push_str(
                    "; no indirect execution was noted at all (the switch may have been set after the run's last \
                     clamps, or only clamps whose watched pass did not compile ran)",
                );
            }
        }
        Some(last) => {
            let _ = write!(text, "; the last executed record the ring holds whole: {}", entry_line(&last, true));
            if !missing.is_empty() {
                // The same fields as the record above: a DRED stop can be
                // matched to the list, pipeline, kind and arguments of an
                // execution noted but never clamped.
                let missing: Vec<String> = missing.iter().map(|seen| entry_line(seen, true)).collect();
                let _ = write!(
                    text,
                    "; noted after it and not in the ring (their clamp passes did not complete before the removal): {}",
                    missing.join(" | ")
                );
            }
            if !history.is_empty() {
                let before: Vec<String> = history.iter().rev().map(|seen| entry_line(seen, false)).collect();
                let _ = write!(text, "; before it: {}", before.join(" | "));
            }
        }
    }
    // Per list: the newest whole record of each list the journal still holds,
    // newest first. The device-removed data names the list the card stopped
    // ([faulting_list]): its section then counts what the journal holds for it
    // and names its newest whole record.
    let by_list: Vec<Seen> = newest_per_list(journal.entries.iter().rev(), |entry| {
        intact(entry.seq, &read(ring, entry.seq))
    })
    .into_iter()
    .map(|entry| Seen::of(entry, &read(ring, entry.seq)))
    .collect();
    if by_list.is_empty() {
        text.push_str("; no whole record of any list is in the journal now");
    } else {
        text.push_str("; whole records by list (the newest whole record of each of up to 8 lists, newest first):");
        for seen in &by_list {
            let _ = write!(text, "\n  {}", entry_line(seen, true));
        }
    }
    let fault = FAULT.load(Ordering::Relaxed);
    if fault != 0 {
        let by_command = journal.entries.iter().rev().any(|entry| entry.cmd == fault);
        let is_fault = |entry: &Entry| entry.cmd == fault || entry.list == fault;
        let found = journal.entries.iter().rev().find(|entry| is_fault(entry)).map(|entry| entry.list);
        let (tally, newest) = tally_list(
            journal.entries.iter().rev(),
            is_fault,
            |entry| intact(entry.seq, &read(ring, entry.seq)),
        );
        if tally.entries == 0 {
            let _ = write!(
                text,
                "\n  the faulting list, {fault:#x} ({}): no journal entry matches it (its clamps were not captured, or the journal let them go)",
                if by_command { "a command list's pointer" } else { "a list address" },
            );
        } else {
            let address = found.unwrap_or(fault);
            let how = if by_command { format!("command list {fault:#x}") } else { "matched by its list address".to_owned() };
            let _ = write!(
                text,
                "\n  the faulting list {address:#x} ({how}): {} journal entries, {} executions noted; of its newest 8 executions {} whole and {} not",
                tally.entries, tally.executions, tally.whole, tally.not,
            );
            match newest {
                Some(entry) => {
                    let seen = Seen::of(entry, &read(ring, entry.seq));
                    let _ = write!(text, "; its newest whole: {}", entry_line(&seen, true));
                }
                None => text.push_str("; none of its executions is whole in the ring"),
            }
            // The stopped command's own record need not be the list's newest
            // whole one: the list has several batches and executions, so name
            // up to 8 of its newest whole records too - each with its kind,
            // stride, arguments VA and record index, which is what the
            // stopped EXECUTEINDIRECT's "indirect kind N max M at 0x..." names.
            let (whole_count, whole_list) = newest_whole(
                journal.entries.iter().rev(),
                is_fault,
                |entry| intact(entry.seq, &read(ring, entry.seq)),
                REPORT_LISTS,
            );
            if whole_count > 0 {
                let _ = write!(
                    text,
                    "\n  its whole records ({} of {} in the journal, newest first; match a stopped EXECUTEINDIRECT's kind and args VA):",
                    whole_list.len(),
                    whole_count,
                );
                for entry in &whole_list {
                    let seen = Seen::of(entry, &read(ring, entry.seq));
                    let _ = write!(text, "\n    {}", entry_line(&seen, true));
                }
            }
        }
    }
    text
}

/// One record for the removal report: the journal's account and the ring's
/// words.
fn entry_line(seen: &Seen, words: bool) -> String {
    let mut text = format!(
        "seq {} (frame {}, list {:#x}, {} title calls, execution {}, pipeline {}, indirect kind {} of {}-byte records at {:#x}, record {}{})",
        seen.seq,
        seen.frame,
        seen.list,
        seen.calls,
        seen.exec,
        seen.pipeline,
        seen.kind,
        seen.stride,
        seen.addr,
        seen.record,
        if seen.ahead {
            ", a window clamped ahead"
        } else if seen.batched {
            ", a batch job's one record"
        } else {
            ""
        },
    );
    if words {
        if seen.whole {
            let _ = write!(
                text,
                ": source {:08x?} clamped to {:08x?}, effective count {}",
                seen.src, seen.dst, seen.eff
            );
        } else {
            text.push_str(": not whole in the ring");
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The FNV-1a the check is made of, computed independently of check.
    fn reference(seq: u32, src: [u32; 5], dst: [u32; 5]) -> u32 {
        let mut h: u32 = 0x811c_9dc5;
        for word in src.into_iter().chain(dst) {
            for byte in word.to_le_bytes() {
                h ^= u32::from(byte);
                h = h.wrapping_mul(0x0100_0193);
            }
        }
        h ^ seq
    }

    /// The check names its seq and hashes the ten words: a whole entry is
    /// told from a torn one (any of the ten words changed, or another seq).
    #[test]
    fn the_check_tells_a_whole_ring_entry_from_a_torn_one() {
        let src = [0x1111_1111, 0x2222_2222, 0x3333_3333, 0x4444_4444, 0x5555_5555];
        let dst = [1, 2, 3, 4, 5];
        let seq = 7;
        let words = encode(seq, src, dst, 3);
        assert!(intact(seq, &words));
        assert_eq!(words[11], reference(seq, src, dst), "the shader and the CPU hash the same words");
        // The ten source and clamped words are what the check covers (the
        // effective count is beside it, not in it).
        for word in 0..10 {
            let mut torn = words;
            torn[word] ^= 0x0100_0000;
            assert!(!intact(seq, &torn), "word {word} changed");
        }
        // The slot's check names its own seq: another seq is another entry.
        assert!(!intact(seq + 1, &words));
        assert!(!intact(seq.wrapping_sub(1), &words));
        // The count is reported as the ring holds it.
        assert_eq!(words[10], 3);
        // The same words and seq are the same check every time.
        assert_eq!(check(seq, src, dst), check(seq, src, dst));
        assert_ne!(check(seq, src, dst), check(seq ^ 1, src, dst));
    }

    /// The ring's slots wrap at SLOTS: the seq names the entry.
    #[test]
    fn the_ring_slots_wrap_at_the_slot_count() {
        assert_eq!(SLOTS, 1 << 17);
        assert_eq!(slot(0), 0);
        assert_eq!(slot(SLOTS - 1), SLOTS - 1);
        assert_eq!(slot(SLOTS), 0);
        assert_eq!(slot(SLOTS + 5), 5);
        assert_eq!(slot(u32::MAX), u32::MAX & (SLOTS - 1));
        // The last word of the last slot is the ring's last word: the slots
        // cover the mapping exactly.
        assert_eq!(u64::from(slot(SLOTS - 1)) * WORDS as u64 + (WORDS as u64 - 1), BYTES / 4 - 1);
    }

    /// The journal keeps its newest JOURNAL reservations, lets the oldest go,
    /// and notes the executed one in place.
    #[test]
    fn the_journal_keeps_the_newest_entries_and_notes_executions() {
        let mut journal = Journal::default();
        let entry = |seq: u32| Entry { seq, ..Entry::default() };
        for seq in 0..JOURNAL as u32 {
            journal.push(entry(seq));
        }
        assert_eq!(journal.entries.len(), JOURNAL);
        assert_eq!(journal.dropped, 0);
        for seq in JOURNAL as u32..JOURNAL as u32 + 10 {
            journal.push(entry(seq));
        }
        assert_eq!(journal.entries.len(), JOURNAL);
        assert_eq!(journal.dropped, 10);
        assert_eq!(journal.entries.front().unwrap().seq, 10);
        assert_eq!(journal.entries.back().unwrap().seq, JOURNAL as u32 + 9);
        assert!(!journal.note(9, 1), "an entry let go is not found");
        assert!(!journal.note(5, 1));
        let last = JOURNAL as u32 + 9;
        assert!(journal.note(last, 4));
        assert_eq!(journal.entries.back().unwrap().exec, 4);
        assert_eq!(journal.dropped, 10);
    }

    /// An execution's record is found wherever its reservation sits in the
    /// journal (the reserving threads interleave): noting does not need the
    /// entry to be the last.
    #[test]
    fn the_journal_notes_a_record_buried_in_it() {
        let mut journal = Journal::default();
        for seq in (0..2000u32).rev() {
            journal.push(Entry { seq: seq * 3, ..Entry::default() });
        }
        assert!(journal.note(100 * 3, 9));
        let noted = journal.entries.iter().filter(|entry| entry.executed()).count();
        assert_eq!(noted, 1);
        assert_eq!(journal.entries.iter().find(|entry| entry.seq == 100 * 3).unwrap().exec, 9);
    }

    /// The per-list section names the newest whole record of each list, up to
    /// eight lists, newest first; a list whose newest executions are torn or
    /// never executed is named by its newest whole one.
    #[test]
    fn the_report_names_each_lists_newest_whole_record() {
        let entry = |list: u64, seq: u32, exec: u64| Entry { list, seq, exec, ..Entry::default() };
        // Oldest first, as the journal holds them.
        let journal = [
            entry(1, 10, 1),
            entry(2, 20, 1),
            entry(1, 11, 2), // the newest of list 1, torn
            entry(2, 21, 0), // the newest of list 2, never executed
            entry(3, 30, 1),
        ];
        let whole = |entry: &Entry| entry.seq != 11;
        let newest: Vec<u32> = newest_per_list(journal.iter().rev(), whole).iter().map(|entry| entry.seq).collect();
        assert_eq!(newest, [30, 20, 10]);
        // Past eight lists, the eight newest are named, each once.
        let many: Vec<Entry> = (0..12).map(|list| entry(u64::from(list), list + 100, 1)).collect();
        let newest = newest_per_list(many.iter().rev(), |_| true);
        assert_eq!(newest.len(), REPORT_LISTS);
        assert_eq!(newest[0].seq, 111);
        assert_eq!(newest[REPORT_LISTS - 1].seq, 104);
    }

    /// The faulting list's tally counts the journal entries it still holds,
    /// its noted executions, and how many of its newest eight are whole.
    #[test]
    fn the_report_counts_the_faulting_lists_entries_and_its_newest_eight() {
        let entry = |list: u64, seq: u32, exec: u64| Entry { list, seq, exec, ..Entry::default() };
        let mut journal: Vec<Entry> = (0..10).map(|i| entry(7, i, u64::from(i) + 1)).collect();
        journal.push(entry(7, 100, 0)); // a reservation never executed
        journal.push(entry(8, 200, 1)); // another list, not counted
        // The newest eight executions are seqs 9..2; 9 and 8 are not whole.
        let (tally, newest) = tally_list(
            journal.iter().rev(),
            |entry| entry.list == 7,
            |entry| entry.seq < 8,
        );
        assert_eq!((tally.entries, tally.executions), (11, 10));
        assert_eq!((tally.whole, tally.not), (6, 2));
        assert_eq!(newest.map(|entry| entry.seq), Some(7));
        assert_eq!(tally_list(journal.iter().rev(), |_| false, |_| true).0.entries, 0);
    }


    /// A faulting list's section names up to eight of its newest whole
    /// executions, newest first, and counts how many it has in all.
    #[test]
    fn the_report_lists_a_lists_newest_whole_records() {
        let entry = |list: u64, seq: u32, exec: u64| Entry { list, seq, exec, ..Entry::default() };
        // Oldest first: ten executions of list 7, seqs 10..19; 18 and 19 torn.
        let mut journal: Vec<Entry> = (10..20).map(|seq| entry(7, seq, u64::from(seq))).collect();
        journal.push(entry(8, 99, 1)); // another list's, never whole here
        let whole = |entry: &Entry| entry.seq != 18 && entry.seq != 19;
        let (count, newest) =
            newest_whole(journal.iter().rev(), |entry| entry.list == 7, whole, REPORT_LISTS);
        assert_eq!(count, 8, "all of the list's whole executions are counted");
        let seqs: Vec<u32> = newest.iter().map(|entry| entry.seq).collect();
        assert_eq!(seqs, [17, 16, 15, 14, 13, 12, 11, 10], "newest first");
        // Bounded to what is asked for, the count still all of them.
        let (count, newest) = newest_whole(journal.iter().rev(), |entry| entry.list == 7, whole, 3);
        assert_eq!((count, newest.len()), (8, 3));
        assert_eq!(newest.first().map(|entry| entry.seq), Some(17));
        // A list with nothing whole.
        let (count, newest) = newest_whole(journal.iter().rev(), |entry| entry.list == 8, |_| false, REPORT_LISTS);
        assert_eq!((count, newest.len()), (0, 0));
    }

    /// The pipeline registry names a host pipeline once, the same id every
    /// time, and resolves it back to its name (which carries its hash).
    #[test]
    fn the_pipeline_registry_names_a_pipeline_once() {
        let first = pipeline_id(0x1234_5678, "compute 0123456789abcdef");
        let second = pipeline_id(0x1234_5678, "another name of the same");
        assert_eq!(first, second);
        assert_eq!(pipeline_name(first), "compute 0123456789abcdef");
        let other = pipeline_id(0x8765_4321, "pixel fedcba9876543210");
        assert_ne!(other, first);
        assert_eq!(pipeline_name(other), "pixel fedcba9876543210");
    }
}
