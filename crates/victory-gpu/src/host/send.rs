//! What goes up to copies in the card's memory goes up as it was when its
//! submission was prepared (`VICTORY_SEND_OWN`, on by default; `0`: as
//! before).
//!
//! Since stage S4.2 the shipping copy in the card's memory has no CPU side: a title-address
//! copy's sends read title memory at prepare ([`Shadow::title_sends`]), into the submission's own
//! memory, under the same submission lock as every other send.
//!
//! History: the sends used to be copies out of the copies' CPU sides, which the card makes
//! when it comes to the submission. By then later submissions are prepared
//! (two frames of them with `VICTORY_RELAY`), and their refreshes have
//! written the same CPU sides: the earlier submission's shaders then read a
//! later one's bytes. For what the title's CPU writes that is as on the
//! console (it does not write what the card still reads). But the title's
//! own buffer copies are commands in its lists, and those are done by us
//! when a submission is prepared: "a value to a buffer, a draw that reads
//! it" in one submission and the same with another value in the next is
//! ordinary, and both draws read the second value.
//!
//! The CPU-side send path is retained only for the two-sided by-address arena
//! (`VICTORY_ARENA_ONE=0`, the documented A/B control): there each submission's
//! bytes are taken out of its own CPU side into memory of the submission's own
//! when they are taken from the dirty lists, and the card copies them from
//! there. Runs of a few words, which a refresh that sends only what changed
//! makes many of, go as pairs of offset and value, stored by one dispatch per
//! copy; the others as a copy each. The shipping path's runs are whole ranges
//! copied from title memory.

use super::*;
use crate::shadow::Shadow;
use std::sync::atomic::AtomicU64;
use std::sync::Mutex;

/// Whether a send may read a whole move in one checked read instead of the per-64-KiB walk
/// (`VICTORY_SEND_CLUSTER`; off by default for the first arm). A merged success writes exactly the
/// move's bytes into its planned destination; a failure falls back to the walk below, so the kept
/// runs, the unmapped counters and the plan are the same as today. Only the calls differ: one
/// instead of `ceil(len/64 KiB)` for a long move, plus one failed attempt for a move with a hole.
pub(crate) fn merged_reads() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::asked_for!("VICTORY_SEND_CLUSTER");
        if on {
            tracing::info!(
                "a send reads each whole dirty move at a time, falling back to the 64-KiB walk for a hole \
                 (VICTORY_SEND_CLUSTER)"
            );
        }
        on
    })
}

/// Whether a send reads title memory in spans, merging the runs of a copy that lie within a small gap
/// (`VICTORY_SEND_SPANS=1`, off for its A/B): one checked read per span (the gap bytes read and never
/// sent; the plan and the prelude still carry exactly the runs), instead of one read per run. The
/// census (round 28) measured 12-36x fewer reads for 0.2-0.8 % extra bytes at a 256 B cap.
fn spans_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::asked_for!("VICTORY_SEND_SPANS");
        if on {
            tracing::info!(
                gap = spans_gap(),
                "a send reads title memory in spans: the runs of a copy within the gap are one checked read (VICTORY_SEND_SPANS)"
            );
        }
        on
    })
}

/// The largest gap (bytes) between two runs of a copy that one span may cover (`VICTORY_SEND_SPANS_GAP`,
/// 256 B).
fn spans_gap() -> usize {
    static GAP: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *GAP.get_or_init(|| {
        std::env::var("VICTORY_SEND_SPANS_GAP").ok().and_then(|v| v.trim().parse().ok()).map_or(256, |g: usize| g.min(1 << 16))
    })
}

/// The runs of `[from, from+len)` kept from title memory into `to..` (a destination region that is
/// contiguous by layout): one run for the whole move when the merged read succeeds, else today's
/// 64-KiB chunk walk, each chunk skipped and counted when its source pages are not mapped.
/// `merged` is [`merged_reads`], passed in so a test can cover both paths.
fn read_title_move(from: usize, to: usize, len: usize, merged: bool) -> Vec<(usize, usize, usize)> {
    if len > (64 << 10) && merged && super::copy_mapped_checked(to as *mut u8, from as *const u8, len) {
        crate::shadow::read_site(crate::shadow::READ_SITE_SEND_TITLE, len);
        return vec![(from, to, len)];
    }
    let mut runs = Vec::new();
    for (chunk_at, chunk_end) in super::chunks(from, from + len) {
        let chunk_len = chunk_end - chunk_at;
        let at = to + (chunk_at - from);
        if super::copy_mapped_checked(at as *mut u8, chunk_at as *const u8, chunk_len) {
            runs.push((chunk_at, at, chunk_len));
            crate::shadow::read_site(crate::shadow::READ_SITE_SEND_TITLE, chunk_len);
        } else {
            super::SEND_UNMAPPED_BYTES.fetch_add(chunk_len as u64, Ordering::Relaxed);
            super::SEND_UNMAPPED_CHUNKS.fetch_add(1, Ordering::Relaxed);
        }
    }
    runs
}

pub(crate) fn own() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_SEND_OWN").is_none_or(|v| v != "0"))
}

/// Runs up to this many bytes go as pairs.
const SHORT: usize = 256;

/// Whether a run of `len` bytes at offset `at` of a copy goes as pairs.
fn short(at: usize, len: usize) -> bool {
    len <= SHORT && at.is_multiple_of(4) && len.is_multiple_of(4)
}

/// Whether a run of `len` bytes at offset `at` of a copy in the card's memory
/// is no copy command of its own, but pairs of one dispatch.
pub(crate) fn goes_as_words(at: usize, len: usize) -> bool {
    own() && short(at, len)
}

/// Whether the title's bytes that go in under flights' writes
/// (`Shadow::merge_under_writes`) go in by whole words
/// (`VICTORY_UNDER_WORDS=0`: by the bytes that changed, as before).
///
/// By bytes nearly every run (a float's three low bytes) was a copy command
/// of its own, and a submission with more than 4,096 of them stood until the
/// flights had landed: 4 to 14 ms of a steady frame (session play-1125-0203:
/// "more changed runs than a submission sends up"), for some 20 KB. Whole
/// words are pairs of one dispatch, and are not counted.
///
/// A word is taken to be the title's or the shaders', not shared: where the
/// title changed a byte of a word of which a flight's shader writes another
/// byte, that byte is as it was before the flight. The landing rests on the
/// same ([`crate::shadow::exact_back`]).
pub(crate) fn words_under() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| own() && std::env::var_os("VICTORY_UNDER_WORDS").is_none_or(|v| v != "0"))
}

const SCATTER: &str = r#"
#define RS "RootConstants(num32BitConstants=2, b0), SRV(t0), UAV(u0)"
cbuffer Part : register(b0) { uint at; uint count; };
ByteAddressBuffer pairs : register(t0);
RWByteAddressBuffer card : register(u0);
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (id.x >= count) return;
    uint2 p = pairs.Load2(at + id.x * 8u);
    card.Store(p.x, p.y);
}
"#;

struct Pass {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
}

/// Whether the submitting thread leaves the pass to a thread of its own
/// (`VICTORY_SEND_PASS_AWAY=1`, or `VICTORY_SEND_PASS_ASIDE=1`, which asks
/// for the same; off by default): until it is made, the changed words go up
/// as copies, as with `VICTORY_SEND_OWN=0`.
///
/// Made by the submitting thread at its first use, the create can wait in
/// the driver for its shader cache while pipeline workers compile, longer
/// than 30 s in a run with an empty cache. The title's present waits on
/// the submitting thread (`Lane::wait_presents`), so its watchdog ends the
/// run.
fn away() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        ["VICTORY_SEND_PASS_AWAY", "VICTORY_SEND_PASS_ASIDE"].iter().any(|name| std::env::var_os(name).is_some_and(|v| v == "1"))
    })
}

fn pass(host: &Host) -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    if !away() {
        return PASS.get_or_init(|| make_pass(&host.device)).as_ref();
    }
    if let Some(made) = PASS.get() {
        return made.as_ref();
    }
    static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !ASKED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        let device = host.device.clone();
        let began = std::time::Instant::now();
        let spawned = std::thread::Builder::new()
            .name("victory-send-pass".into())
            .spawn(move || {
                PASS.get_or_init(|| make_pass(&device));
                tracing::info!(
                    ms = began.elapsed().as_millis() as u64,
                    "the pass for changed words is made (VICTORY_SEND_PASS_AWAY)"
                );
            });
        if spawned.is_err() {
            return PASS.get_or_init(|| make_pass(&host.device)).as_ref();
        }
    }
    None
}

fn make_pass(device: &ID3D12Device) -> Option<Pass> {
    let code = compile(
        SCATTER,
        windows::core::s!("main"),
        windows::core::s!("cs_5_1"),
    )
    .ok()?;
    // SAFETY: the code lives through the calls; the root signature is
    // inside it.
    unsafe {
        let root: ID3D12RootSignature = device.CreateRootSignature(0, &code).ok()?;
        let pso: ID3D12PipelineState = device
            .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: code.as_ptr().cast(),
                    BytecodeLength: code.len(),
                },
                ..Default::default()
            })
            .ok()?;
        name(&pso, || "victory: changed words sent to the card".into());
        Some(Pass { root, pso })
    }
}

/// Memory a submission's sends come from, mapped.
pub(super) struct Memory {
    buffer: ID3D12Resource,
    data: usize,
    size: u64,
    /// The number ([STARTED]'s) of the submission whose card work the
    /// memory's last use needed, stamped when [give_back] pools it (0: not
    /// pooled yet): the buffer-reuse check compares it with [FINISHED] when
    /// the memory is handed out again, and the review fix keeps the memory
    /// out of [SPARE] until FINISHED reaches it.
    number: u64,
}

// SAFETY: a D3D12 object (free-threaded) and its mapping, with one owner.
unsafe impl Send for Memory {}

/// What submissions that have run gave back, each stamped with the number of
/// the submission whose card work used it ([Memory::number]).
static SPARE: Mutex<Vec<Memory>> = Mutex::new(Vec::new());

/// Memories given back while [FINISHED] had not reached the submission whose
/// card work used them (`VICTORY_SCRATCH_KEEP_IN_FLIGHT=1`): kept out of
/// [SPARE] until a landing reaches that number ([drain_reuse]). Only filled
/// with the switch on.
static PENDING: Mutex<Vec<(u64, Memory)>> = Mutex::new(Vec::new());

/// At most this much is kept (of the card's memory, with [`on_card`]); a
/// fraction of it on a small host: these sit in L0, and with under 24 GiB of
/// RAM the L0 caches of ours add up past the 8 GiB Windows gives the card
/// (issue #1520).
fn kept() -> u64 {
    match (on_card(), crate::residency::small_host_ram()) {
        (true, true) => 64 << 20,
        (true, false) => 256 << 20,
        (false, true) => 128 << 20,
        (false, false) => 768 << 20,
    }
}

/// Under host memory pressure the spares go down to a hot floor, all gone
/// when commit is critical (as the copy sources' spares are, `spare_trim_to`
/// in `host.rs`). The sweep calls this with the others.
pub(super) fn trim() {
    let floor = if crate::residency::critical_commit() { 0 } else { 16 << 20 };
    let mut spare = SPARE.lock().unwrap_or_else(|e| e.into_inner());
    while spare.iter().map(|m| m.size).sum::<u64>() > floor && !spare.is_empty() {
        spare.remove(0);
    }
}

/// Whether the memory lies in the card's memory, written by the CPU through
/// the bus (`VICTORY_SEND_BAR=1`): the copies on the card's drawing queue, which
/// nothing overlaps, then cross no bus. In a captured frame they took 5.4 ms of
/// the card's 30 (342 copies), and take 0.4 this way; but filling it takes the
/// submitting thread 8-9 ms a frame instead of 3 (73-93 MB, run card-3 against
/// card-1), so it is a loss while the card waits for that thread: off by
/// default.
fn on_card() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    // Unset: on when the shared budget is small.
    *ON.get_or_init(|| match std::env::var_os("VICTORY_SEND_BAR") {
        Some(v) => v == "1",
        None => crate::residency::shared_is_small(),
    })
}

/// Whether submission send buffers use CPU write-back (`L0`) memory instead of
/// write-combined upload memory (`VICTORY_SEND_WB=1`; off by default). Large
/// send buffers (16–64 MiB) can evict hotter CPU working sets from L3 when
/// write-back cached, so write-combined upload memory remains the default.
fn writeback() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_SEND_WB").is_some_and(|v| v == "1"))
}

fn memory(host: &Host, size: u64) -> Option<Memory> {
    loop {
        let taken = {
            let mut spare = SPARE.lock().unwrap_or_else(|e| e.into_inner());
            let fit = spare.iter().enumerate().filter(|(_, m)| m.size >= size).min_by_key(|(_, m)| m.size).map(|(i, _)| i);
            fit.map(|i| spare.swap_remove(i))
        };
        let Some(memory) = taken else { break };
        if !reuse_stamp() {
            return Some(memory);
        }
        note_reuse_check(1);
        let finished = FINISHED.load(Ordering::Acquire);
        if !reuse_too_early(memory.number, finished) {
            return Some(memory);
        }
        note_reuse_found(
            1,
            format!(
                "send memory {:#x} of submission {} handed out while FINISHED was {finished}",
                memory.buffer.as_raw() as usize,
                memory.number
            ),
        );
        if !scratch_keep_in_flight() {
            return Some(memory);
        }
        note_reuse_kept(1, 1);
        // (One that reached the pool anyway: retired behind the submissions
        // running now - as a batch buffer a reset holds back is - rather than
        // handed to a recording whose clamp could run beside the card's read
        // of it.)
        retire(memory);
    }
    // By doubles, so that the next of about this size finds it: what
    // submissions send differs from frame to frame.
    let size = size.max(8 << 20).next_power_of_two();
    let mapped = if on_card() { host.mapped_card_buffer(size, false) } else { None };
    let (buffer, data) = match mapped {
        Some(made) => made,
        None => {
            let (b, d, _) = host.upload_buffer_maybe_wb(size, writeback())?;
            (b, d)
        }
    };
    name(&buffer, || "bytes a submission sends up".into());
    Some(Memory {
        buffer,
        data: data as usize,
        size,
        number: 0,
    })
}

/// `memory` into [SPARE], past its cap.
fn pool(memory: Memory) {
    let mut spare = SPARE.lock().unwrap_or_else(|e| e.into_inner());
    spare.push(memory);
    spare.sort_by_key(|m| std::cmp::Reverse(m.size));
    while spare.iter().map(|m| m.size).sum::<u64>() > kept() {
        spare.remove(0);
    }
}

/// The submission `number` ([STARTED]'s) that used `memory` has run:
/// stamped and pooled, or - when [FINISHED] has not reached that number and
/// `VICTORY_SCRATCH_KEEP_IN_FLIGHT=1` - held out of [SPARE] until a landing
/// reaches it. The card-work read of the memory is over either way; the stamp
/// records which submission that was, so a hand-out can be checked against
/// FINISHED exactly.
pub(super) fn give_back(memory: Memory, number: u64) {
    let mut memory = memory;
    if reuse_stamp() {
        memory.number = number;
        if scratch_keep_in_flight() && reuse_too_early(number, FINISHED.load(Ordering::Acquire)) {
            note_reuse_kept(1, 1);
            PENDING.lock().unwrap_or_else(|e| e.into_inner()).push((number, memory));
            return;
        }
    }
    pool(memory);
}

/// Gives back the memories [PENDING] held until FINISHED reached their
/// numbers. Called by `host::bury` at a landing, after FINISHED moved.
pub(super) fn drain_reuse(finished: u64) {
    let ready: Vec<Memory> = {
        let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        let mut ready = Vec::new();
        let mut i = 0;
        while i < pending.len() {
            if reuse_too_early(pending[i].0, finished) {
                i += 1;
            } else {
                ready.push(pending.swap_remove(i).1);
            }
        }
        ready
    };
    for memory in ready {
        pool(memory);
    }
}

/// Since the last frame-rate line: bytes copied (title memory's for the shipping path, a CPU
/// side's for the two-sided control path), runs copied, words stored, microseconds of taking them
/// out.
pub(super) static STATS: [std::sync::atomic::AtomicU64; 4] = [const { std::sync::atomic::AtomicU64::new(0) }; 4];

/// One copy's sends: ranges copied (offset in the copy, in the memory,
/// bytes), and its pairs (where in the memory, how many).
struct Copy {
    runs: Vec<(usize, u64, usize)>,
    pairs: (u64, u32),
    /// The ranges' bytes are read from title memory ([`Shadow::title_sends`]), not from a CPU side
    /// at `Shadow::card_data()`: every title-address copy in the card's memory since stage S4.2.
    title: bool,
}

/// Where a submission's bytes are taken to.
pub(super) struct Own {
    memory: Memory,
    copies: Vec<Copy>,
    used: u64,
    /// The long runs, still being copied on the kept threads
    /// ([`beside`]); [`Own::copied`] waits for them.
    copying: std::sync::Mutex<Option<crate::shadow::Beside>>,
}

/// Whether a submission's long runs are copied into its memory on the kept
/// threads while the submitting thread records the list that sends them,
/// and waited for before that list is handed to the card or the memory is
/// read (`VICTORY_SEND_BESIDE=1`; off by default: copied before the list is
/// recorded).
fn beside() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_SEND_BESIDE"))
}

/// Runs whose pairs are one piece of work.
const RUNS_AT_A_TIME: usize = 4096;

/// Target byte size per parallel copy task into upload memory.
const COPY_TASK_BYTES: usize = 128 << 10;
/// Minimum total long-run copy bytes to parallelize when there is no scatter work.
const PARALLEL_COPY_MIN_BYTES: u64 = 256 << 10;

/// Slices large copy runs into [`COPY_TASK_BYTES`] pieces and packs smaller runs
/// into contiguous task ranges `(piece_start, piece_end)` of ~[`COPY_TASK_BYTES`]
/// so parallel workers fill upload memory concurrently without fine-grained
/// claiming overhead.
fn pack_copy_tasks(moves: &[(usize, usize, usize)]) -> (Vec<(usize, usize, usize)>, Vec<(usize, usize)>) {
    let mut pieces = Vec::with_capacity(moves.len());
    let mut tasks = Vec::new();
    let mut task_start = 0usize;
    let mut task_bytes = 0usize;
    for &(mut from, mut to, mut len) in moves {
        while len > COPY_TASK_BYTES {
            if task_bytes > 0 {
                tasks.push((task_start, pieces.len()));
                task_start = pieces.len();
                task_bytes = 0;
            }
            pieces.push((from, to, COPY_TASK_BYTES));
            tasks.push((task_start, pieces.len()));
            task_start = pieces.len();
            from += COPY_TASK_BYTES;
            to += COPY_TASK_BYTES;
            len -= COPY_TASK_BYTES;
        }
        if len > 0 {
            if task_bytes > 0 && task_bytes + len > COPY_TASK_BYTES {
                tasks.push((task_start, pieces.len()));
                task_start = pieces.len();
                task_bytes = 0;
            }
            pieces.push((from, to, len));
            task_bytes += len;
        }
    }
    if task_start < pieces.len() {
        tasks.push((task_start, pieces.len()));
    }
    (pieces, tasks)
}

/// The COPY queue `VICTORY_SEND_DIRECT` fills a submission's send memory with: our own queue,
/// allocator, list and fence, made on first use - nothing of the host's submissions is touched.
struct DirectSend {
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    event: windows::Win32::Foundation::HANDLE,
    sent: u64,
}

static DIRECT_SEND: Mutex<Option<DirectSend>> = Mutex::new(None);

// SAFETY: the D3D12 objects are free-threaded and the event is an owned HANDLE.
unsafe impl Send for DirectSend {}

/// Figures of the GPU-side send: takes it served, commands recorded, bytes, and the CPU wait.
pub(super) static DIRECT: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

fn direct_send_make(device: &ID3D12Device) -> Option<DirectSend> {
    // SAFETY: plain creation of objects of our own.
    unsafe {
        let queue: ID3D12CommandQueue = device
            .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_COPY, ..Default::default() })
            .ok()?;
        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY).ok()?;
        let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None).ok()?;
        list.Close().ok()?;
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).ok()?;
        let event = windows::Win32::System::Threading::CreateEventW(None, false, false, None).ok()?;
        Some(DirectSend { queue, allocator, list, fence, event, sent: 0 })
    }
}

/// Fills `memory` at each planned offset with the title pages the copy-only source reads
/// (`VICTORY_SEND_DIRECT`): one `CopyBufferRegion` per move on our COPY queue, submitted and waited
/// for on the CPU before the caller prepares the prelude that reads the memory - the bytes are the
/// at-prepare bytes, and the card sees exactly what the CPU read would have put there. False when the
/// queue is unavailable or the copy failed: the caller then does the checked CPU read.
fn send_direct_fill(
    host: &Host,
    memory: &Memory,
    moves: &[(usize, usize, usize, std::sync::Arc<crate::inplace::SendSource>)],
) -> bool {
    if moves.is_empty() {
        return false;
    }
    let began = std::time::Instant::now();
    let mut guard = DIRECT_SEND.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = direct_send_make(&host.device);
    }
    let Some(q) = guard.as_mut() else {
        return false;
    };
    // SAFETY: our own allocator, list, queue and fence; the sources are held by the caller for the
    // whole copy; the wait is bounded.
    let ok = unsafe {
        (|| -> windows::core::Result<()> {
            q.allocator.Reset()?;
            q.list.Reset(&q.allocator, None)?;
            for (from, to, len, source) in moves {
                let source_off = source.placed.bias + (*from - source.start) as u64;
                let to_off = (*to - memory.data) as u64;
                q.list.CopyBufferRegion(&memory.buffer, to_off, &source.placed.buffer, source_off, *len as u64);
            }
            q.list.Close()?;
            q.queue.ExecuteCommandLists(&[Some(q.list.cast::<ID3D12CommandList>()?)]);
            q.sent += 1;
            q.queue.Signal(&q.fence, q.sent)?;
            q.fence.SetEventOnCompletion(q.sent, q.event)?;
            if windows::Win32::System::Threading::WaitForSingleObject(q.event, 5_000).0 != 0 {
                return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL));
            }
            Ok(())
        })()
    };
    match ok {
        Ok(()) => {
            DIRECT[0].fetch_add(1, Ordering::Relaxed);
            DIRECT[1].fetch_add(moves.len() as u64, Ordering::Relaxed);
            DIRECT[2].fetch_add(moves.iter().map(|m| m.2 as u64).sum::<u64>(), Ordering::Relaxed);
            DIRECT[3].fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
            true
        }
        Err(e) => {
            static SAID: AtomicU64 = AtomicU64::new(0);
            let n = SAID.fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 8 {
                tracing::warn!(error = %e, "the send's GPU-side read failed: this take does the checked CPU read");
            }
            false
        }
    }
}

/// Which of `title_moves` the COPY queue filled (`VICTORY_SEND_DIRECT`): the moves of copies whose
/// copy-only source exists, in one batch. A failed batch leaves every move to the CPU read.
fn send_direct_kept(
    host: &Host,
    memory: &Memory,
    dirty: &[(std::sync::Arc<Shadow>, crate::shadow::DirtyRanges)],
    title_moves: &[(usize, usize, usize, usize)],
) -> Vec<bool> {
    let mut kept = vec![false; title_moves.len()];
    if !crate::inplace::send_direct_on() {
        return kept;
    }
    let mut cache: Vec<Option<std::sync::Arc<crate::inplace::SendSource>>> = Vec::new();
    let mut plans: Vec<(usize, usize, usize, std::sync::Arc<crate::inplace::SendSource>, usize)> = Vec::new();
    for (i, &(from, to, len, copy)) in title_moves.iter().enumerate() {
        if cache.len() <= copy {
            cache.resize_with(copy + 1, || None);
        }
        if cache[copy].is_none() {
            cache[copy] = dirty[copy].0.send_direct_source();
        }
        if let Some(source) = &cache[copy] {
            plans.push((from, to, len, source.clone(), i));
        }
    }
    if plans.is_empty() {
        return kept;
    }
    let moves: Vec<(usize, usize, usize, std::sync::Arc<crate::inplace::SendSource>)> =
        plans.iter().map(|p| (p.0, p.1, p.2, p.3.clone())).collect();
    if send_direct_fill(host, memory, &moves) {
        for plan in plans {
            kept[plan.4] = true;
        }
    }
    kept
}
/// The send take's span-batching census (diagnostics only, behind `VICTORY_READ_STAT=1`): for the
/// runs of one copy, and a gap cap, the spans a merge would read and their bytes (gaps included).
/// Pure, for the test.
fn span_census(runs: &[(usize, usize)], cap: usize) -> (u64, u64) {
    let (mut groups, mut span) = (0u64, 0u64);
    let mut cur: Option<(usize, usize)> = None;
    for &(a, len) in runs {
        let end = a + len;
        match cur {
            Some((start, last)) if a >= last && a - last <= cap => cur = Some((start, end)),
            Some((start, last)) => {
                groups += 1;
                span += (last - start) as u64;
                cur = Some((a, end));
            }
            None => cur = Some((a, end)),
        }
    }
    if let Some((start, last)) = cur {
        groups += 1;
        span += (last - start) as u64;
    }
    (groups, span)
}

/// The span path's figures since the last line: spans laid out, spans read whole, the runs they served,
/// the bytes they read (gaps included), and the spans that fell back to the per-run walk.
pub(super) static SPAN_STATS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// Prints the span path's figures when any (`VICTORY_READ_STAT=1`).
pub(super) fn log_span_runtime(frames: f64) {
    let mut s = [0u64; 5];
    let mut any = false;
    for (i, slot) in SPAN_STATS.iter().enumerate() {
        s[i] = slot.swap(0, Ordering::Relaxed);
        any |= s[i] != 0;
    }
    if any {
        tracing::info!(
            "send spans (VICTORY_SEND_SPANS): {:.0} laid out, {:.0} read whole ({:.1} MB), {:.0} runs served, {:.0} fell back a frame",
            s[0] as f64 / frames,
            s[1] as f64 / frames,
            s[3] as f64 / 1e6 / frames,
            s[2] as f64 / frames,
            s[4] as f64 / frames
        );
    }
}

/// A sanity bound on the number of spans one take lays out (the layout is the read plan; a runaway
/// would be a bug, and the take then packs the runs as before).
const SPANS_MOST: usize = 1 << 20;

/// What the span census has seen since its last line: title runs, their bytes, and for the gap caps
/// 256 B, 1 KiB, 4 KiB the spans a merge would read and their bytes (gaps included).
pub(super) static SPAN_CENSUS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
const SPAN_CAPS: [usize; 3] = [256, 1024, 4096];

/// Notes one title copy's runs for the census (`VICTORY_READ_STAT=1`): what a span merge would read.
fn note_span_census(runs: &[(usize, u64, usize)]) {
    let mut by_at: Vec<(usize, usize)> = runs.iter().map(|&(a, _, len)| (a, len)).collect();
    by_at.sort_unstable();
    let run_bytes: u64 = by_at.iter().map(|&(_, len)| len as u64).sum();
    SPAN_CENSUS[0].fetch_add(by_at.len() as u64, Ordering::Relaxed);
    SPAN_CENSUS[1].fetch_add(run_bytes, Ordering::Relaxed);
    for (i, &cap) in SPAN_CAPS.iter().enumerate() {
        let (groups, span) = span_census(&by_at, cap);
        SPAN_CENSUS[2 + 2 * i].fetch_add(groups, Ordering::Relaxed);
        SPAN_CENSUS[3 + 2 * i].fetch_add(span, Ordering::Relaxed);
    }
}

/// The census, taken: runs, run bytes, and per gap cap the spans and span bytes.
fn span_census_stats() -> [u64; 8] {
    let mut out = [0u64; 8];
    for (i, slot) in SPAN_CENSUS.iter().enumerate() {
        out[i] = slot.swap(0, Ordering::Relaxed);
    }
    out
}

/// Prints the take's span census when it saw runs (`VICTORY_READ_STAT=1`): the calls a span merge at
/// each gap cap would make, against the calls the take made, and the extra bytes its spans would read.
pub(super) fn log_span_census(frames: f64) {
    let s = span_census_stats();
    if s[0] == 0 {
        return;
    }
    let parts: Vec<String> = SPAN_CAPS
        .iter()
        .enumerate()
        .map(|(i, &cap)| {
            format!(
                "cap {cap} B: {:.0} calls ({:.1} MB, +{:.1} MB gaps)",
                s[2 + 2 * i] as f64 / frames,
                s[3 + 2 * i] as f64 / 1e6 / frames,
                (s[3 + 2 * i].saturating_sub(s[1])) as f64 / 1e6 / frames
            )
        })
        .collect();
    tracing::info!(
        "send span census (VICTORY_READ_STAT=1): {:.0} title runs a frame, {:.1} MB of runs; {}",
        s[0] as f64 / frames,
        s[1] as f64 / 1e6 / frames,
        parts.join("; ")
    );
}
/// Takes what `dirty` sends up: out of title memory for a title-address copy (every copy in the
/// card's memory since stage S4.2), out of its own CPU side for the two-sided by-address arena's.
/// The shipping send reads title memory here, at prepare, under the same submission lock as every
/// other send, and into the submission's own memory.
pub(super) fn take(host: &Host, dirty: &[(std::sync::Arc<Shadow>, crate::shadow::DirtyRanges)]) -> Option<Own> {
    let began = std::time::Instant::now();
    pass(host)?;
    // Runs of whole words of the copy: only those are pairs. (A byte beside
    // them in a word may be the card's.) A copy with no CPU side reads title
    // memory, whose bytes are page-faulted in: its every range goes as a copy.
    let short = |&(a, b): &(usize, usize)| short(a, b - a);
    let mut at = 0u64;
    let mut copies = Vec::with_capacity(dirty.len());
    let mut chunk_plans: Vec<(usize, usize, usize, u64)> = Vec::new();
    // VICTORY_SEND_SPANS: per copy, the spans its title runs are read in (global span id per copy), and
    // per run the span it belongs to (usize::MAX when off), for the reading stage's kept marking.
    let spans_on = spans_on() && super::send_unmapped();
    let mut spans: Vec<(usize, usize, u64, usize)> = Vec::new();
    let mut copy_spans: Vec<Vec<usize>> = Vec::with_capacity(dirty.len());
    let mut copy_run_span: Vec<Vec<usize>> = Vec::with_capacity(dirty.len());
    let mut total_run_bytes = 0u64;
    let mut total_moves = 0usize;
    let mut total_pair_words = 0u64;
    for (dirty_idx, (shadow, ranges)) in dirty.iter().enumerate() {
        // Stage S4.2: a title-address copy in the card's memory always sends from title memory;
        // only a two-sided by-address arena's copy sends its own CPU side's bytes.
        let title = shadow.title_sends();
        let mut runs = Vec::new();
        // A title copy's runs are laid out after the loop: packed (as before) or span-based.
        let mut raw_title: Vec<(usize, usize)> = Vec::new();
        let mut run_span: Vec<usize> = Vec::new();
        let mut my_spans: Vec<usize> = Vec::new();
        let mut words = 0usize;
        let mut chunk_start = 0usize;
        let mut chunk_words = 0usize;
        let mut chunk_rel_words = 0usize;
        for (idx, &(a, b)) in ranges.iter().enumerate() {
            let len = b - a;
            if !title && short(&(a, b)) {
                let w = len / 4;
                words += w;
                chunk_words += w;
            } else if title {
                raw_title.push((a, len));
                total_run_bytes += len as u64;
            } else {
                runs.push((a, at, len));
                at += (len as u64).next_multiple_of(16);
                total_run_bytes += len as u64;
            }
            if idx + 1 - chunk_start == RUNS_AT_A_TIME || idx + 1 == ranges.len() {
                if chunk_words > 0 {
                    chunk_plans.push((dirty_idx, chunk_start, idx + 1, (chunk_rel_words * 8) as u64));
                    chunk_rel_words += chunk_words;
                    chunk_words = 0;
                }
                chunk_start = idx + 1;
            }
        }
        // The title runs' layout: packed for a read a run, or span-based when VICTORY_SEND_SPANS is on
        // (each span's gaps kept in the memory, so a span is one contiguous read and the prelude still
        // carries only the runs).
        if title {
            raw_title.sort_unstable_by_key(|r| r.0);
            if spans_on && raw_title.len() > 1 && spans.len() < SPANS_MOST {
                let gap = spans_gap();
                let mut i = 0;
                while i < raw_title.len() {
                    let span_start = raw_title[i].0;
                    let mut span_end = span_start + raw_title[i].1;
                    let mut j = i + 1;
                    while j < raw_title.len() {
                        let (a, len) = raw_title[j];
                        if a.saturating_sub(span_end) > gap {
                            break;
                        }
                        span_end = span_end.max(a + len);
                        j += 1;
                    }
                    let span_len = span_end - span_start;
                    at = at.next_multiple_of(16);
                    let id = spans.len();
                    spans.push((dirty_idx, span_start, at, span_len));
                    my_spans.push(id);
                    for &(a, len) in &raw_title[i..j] {
                        runs.push((a, at + (a - span_start) as u64, len));
                        run_span.push(id);
                    }
                    at += (span_len as u64).next_multiple_of(16);
                    i = j;
                }
            } else {
                for &(a, len) in &raw_title {
                    runs.push((a, at, len));
                    run_span.push(usize::MAX);
                    at += (len as u64).next_multiple_of(16);
                }
            }
        }
        copy_spans.push(my_spans);
        copy_run_span.push(run_span);
        // The plan's completeness (design section 84): the bytes taken from `card_dirty` against
        // the bytes this copy's plan carries. A range lost in the joined runs leaves the card side
        // old with nothing dirty to send later.
        let taken: u64 = ranges.iter().map(|&(a, b)| (b - a) as u64).sum();
        let scheduled = runs.iter().map(|&(_, _, len)| len as u64).sum::<u64>() + words as u64 * 4;
        if taken != scheduled {
            static LOST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = LOST.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            if n <= 8 || n.is_power_of_two() {
                tracing::warn!(
                    copy = shadow.id(),
                    start = format_args!("{:#x}", shadow.span().0),
                    len = shadow.span().1,
                    taken,
                    scheduled,
                    title,
                    "a send's plan does not carry the bytes its dirty ranges took (design section 84)"
                );
            }
        }
        if crate::shadow::history_target(shadow) {
            let mut first = [0u8; 16];
            let mut shown = 0usize;
            if let Some(&(a, _, len)) = runs.first() {
                shown = len.min(16);
                if title {
                    let _ = crate::host::read_into((shadow.span().0 as usize + a) as *const u8, &mut first[..shown]);
                } else {
                    let data = shadow.card_data();
                    if !data.is_null() {
                        // SAFETY: the copy's CPU side holds its length; the range lies in it.
                        unsafe { std::ptr::copy_nonoverlapping(data.add(a), first.as_mut_ptr(), shown) };
                    }
                }
            }
            tracing::info!(
                copy = shadow.id(),
                title,
                runs = runs.len(),
                words,
                bytes = runs.iter().map(|&(_, _, len)| len as u64).sum::<u64>(),
                first = format_args!("{:02x?}", &first[..shown]),
                "history: a send carries (design section 86)"
            );
        }
        total_moves += runs.len();
        total_pair_words += words as u64;
        copies.push(Copy { runs, pairs: (at, words as u32), title });
        at += (words as u64 * 8).next_multiple_of(16);
    }
    // The span-batching census (VICTORY_READ_STAT=1 only): what a merge of each copy's runs would read.
    if crate::host::read_stat() {
        for copy in copies.iter().filter(|c| c.title && c.runs.len() > 1) {
            note_span_census(&copy.runs);
        }
    }
    if at == 0 {
        return None;
    }
    let memory = memory(host, at)?;
    let mut moves: Vec<(usize, usize, usize)> = Vec::with_capacity(total_moves);
    // The title reads, with the index of the copy each is for: a chunk kept from a read is kept for
    // the copy it is in.
    let mut title_moves: Vec<(usize, usize, usize, usize)> = Vec::new();
    // The span each title move belongs to (usize::MAX: read run by run, as before).
    let mut move_span: Vec<usize> = Vec::new();
    for (copy_idx, ((shadow, _), copy)) in dirty.iter().zip(&copies).enumerate() {
        if copy.runs.is_empty() {
            continue;
        }
        if copy.title {
            let from = shadow.span().0 as usize;
            for (run, &(a, to, n)) in copy.runs.iter().enumerate() {
                title_moves.push((from + a, memory.data + to as usize, n, copy_idx));
                move_span.push(copy_run_span.get(copy_idx).and_then(|v| v.get(run)).copied().unwrap_or(usize::MAX));
            }
        } else {
            let from = shadow.card_data() as usize;
            moves.extend(copy.runs.iter().map(|&(a, to, n)| (from + a, memory.data + to as usize, n)));
        }
    }
    let checked = super::send_unmapped();
    let mut title_run_count = 0usize;
    let mut unmapped_bytes = 0u64;
    if !title_moves.is_empty() {
        // VICTORY_SEND_SPANS: read each laid-out span in one checked read straight into its memory span
        // (gaps included, but never sent: the plan and the prelude carry only the runs). A failed span
        // is read run by run below, so a hole inside one skips only its chunk, as the chunk walk did.
        let span_ok: Mutex<Vec<bool>> = Mutex::new(vec![false; spans.len()]);
        let mut served: Vec<bool> = vec![false; title_moves.len()];
        if !spans.is_empty() && let Some(first) = spans.first() {
            if spans.len() > 1 {
                let one = |i: usize| {
                    let (copy_idx, span_start, span_at, span_len) = spans[i];
                    let from = dirty[copy_idx].0.span().0 as usize + span_start;
                    // SAFETY: the destination is the submission's own memory at the span's laid-out
                    // offset (the whole span was reserved) and the source is title memory the copy's
                    // span was recorded for; the checked read reports an unmapped page.
                    let ok = crate::host::copy_mapped_checked((memory.data + span_at as usize) as *mut u8, from as *const u8, span_len);
                    SPAN_STATS[0].fetch_add(1, Ordering::Relaxed);
                    if ok {
                        SPAN_STATS[1].fetch_add(1, Ordering::Relaxed);
                        SPAN_STATS[3].fetch_add(span_len as u64, Ordering::Relaxed);
                    } else {
                        SPAN_STATS[4].fetch_add(1, Ordering::Relaxed);
                    }
                    span_ok.lock().unwrap_or_else(|e| e.into_inner())[i] = ok;
                };
                crate::land::each_under(spans.len(), &one);
            } else {
                let (copy_idx, span_start, span_at, span_len) = first;
                let from = dirty[*copy_idx].0.span().0 as usize + span_start;
                // SAFETY: as above.
                let ok = crate::host::copy_mapped_checked((memory.data + *span_at as usize) as *mut u8, from as *const u8, *span_len);
                SPAN_STATS[0].fetch_add(1, Ordering::Relaxed);
                if ok {
                    SPAN_STATS[1].fetch_add(1, Ordering::Relaxed);
                    SPAN_STATS[3].fetch_add(*span_len as u64, Ordering::Relaxed);
                } else {
                    SPAN_STATS[4].fetch_add(1, Ordering::Relaxed);
                }
                span_ok.lock().unwrap_or_else(|e| e.into_inner())[0] = ok;
            }
            let span_ok = span_ok.into_inner().unwrap_or_else(|e| e.into_inner());
            for (i, ok) in span_ok.iter().enumerate() {
                if *ok {
                    let (_, _, _, span_len) = spans[i];
                    crate::shadow::read_site(crate::shadow::READ_SITE_SEND_TITLE, span_len);
                }
            }
            served = move_span.iter().map(|&s| s != usize::MAX && span_ok.get(s).copied().unwrap_or(false)).collect();
            SPAN_STATS[2].fetch_add(served.iter().filter(|s| **s).count() as u64, Ordering::Relaxed);
        }
        // Contiguous runs are one read: the dirty ranges arrive page by page, and a `copy_mapped` a
        // page is overhead enough to show (design section 56: the class's title sends cost 459-597 ms
        // of preparing a frame against 76-161 ms with mirrors; batching the reads is the first fix).
        // (With spans on, the moves are not joined: the served marking is per move and the spans
        // already batch the reads.)
        if title_moves.len() > 1 && spans.is_empty() {
            title_moves.sort_unstable();
            let mut at = 0usize;
            for i in 1..title_moves.len() {
                let (from, to, len, copy) = title_moves[at];
                let (next_from, next_to, next_len, next_copy) = title_moves[i];
                // (A checked read's kept chunks belong to one copy, so those reads stop at a copy's
                // span; the control arm's reads join across spans as before.)
                if from + len == next_from && to + len == next_to && (!checked || copy == next_copy) {
                    title_moves[at] = (from, to, len + next_len, copy);
                } else {
                    at += 1;
                    title_moves[at] = title_moves[i];
                }
            }
            title_moves.truncate(at + 1);
        }
        if !checked {
            // The A/B control arm (`VICTORY_SEND_UNMAPPED=0`): read everything and keep every run,
            // zeros where a source page is not mapped, as before.
            let one = |i: usize| {
                let (from, to, len, _) = title_moves[i];
                crate::host::copy_mapped(to as *mut u8, from as *const u8, len, false);
                crate::shadow::read_site(crate::shadow::READ_SITE_SEND_TITLE, len);
            };
            if title_moves.len() > 1 {
                crate::land::each_under(title_moves.len(), &one);
            } else {
                one(0);
            }
            title_run_count = title_moves.len();
        } else {
            // The shipping default (`VICTORY_SEND_UNMAPPED`, on): each read is validated at 64 KiB
            // granularity, and a chunk whose source pages are not mapped is left out of the plan, so
            // the card keeps its own bytes for it instead of receiving zeros over them - the property
            // the dense pre-state side had before S4.2 (its last valid bytes). The skipped bytes and
            // chunks are counted for `host::log_send_unmapped` (design section 155's round-136
            // hypothesis).
            let kept: Mutex<Vec<Vec<(usize, usize, usize)>>> = Mutex::new(vec![Vec::new(); title_moves.len()]);
            let merged = merged_reads();
            // VICTORY_SEND_DIRECT: the copies whose copy-only placement exists are read from title
            // pages by the COPY queue into this submission's memory, the CPU waiting for the copies
            // before it goes on; every other move keeps the checked CPU read below.
            let gpu_kept = send_direct_kept(host, &memory, dirty, &title_moves);
            let one = |i: usize| {
                let (from, to, len, _) = title_moves[i];
                if served[i] {
                    // The span's one checked read carried this move whole: keep it, as a merged read does.
                    let mut slots = kept.lock().unwrap_or_else(|e| e.into_inner());
                    slots[i] = vec![(from, to, len)];
                    return;
                }
                if gpu_kept[i] {
                    // The COPY queue wrote exactly the planned bytes for this move: the run is kept
                    // whole, as a successful merged read keeps it.
                    let mut slots = kept.lock().unwrap_or_else(|e| e.into_inner());
                    slots[i] = vec![(from, to, len)];
                    return;
                }
                // SAFETY: the destination is the submission's own memory at this run's planned offset
                // (the layout reserved the whole run), and the source is title memory the copy's span
                // was recorded for. The checked read reports an unmapped source page instead of
                // reading it as zeros; a failed merged read falls back to the same chunk walk.
                let runs = read_title_move(from, to, len, merged);
                let mut slots = kept.lock().unwrap_or_else(|e| e.into_inner());
                slots[i] = runs;
            };
            if title_moves.len() > 1 {
                crate::land::each_under(title_moves.len(), &one);
            } else {
                one(0);
            }
            // The plan's runs are the chunks that were read, joined where they are contiguous in the
            // copy and in the memory, so the card is copied exactly those bytes and keeps its own
            // for the rest. The memory layout is not repacked (the dropped chunks' offsets are left
            // unused), so every kept run keeps the offset it was planned at.
            let mut kept = kept.into_inner().unwrap_or_else(|e| e.into_inner());
            let mut kept_runs: Vec<Vec<(usize, usize, usize)>> = vec![Vec::new(); copies.len()];
            for (i, runs) in kept.iter_mut().enumerate() {
                kept_runs[title_moves[i].3].append(runs);
            }
            for (i, copy) in copies.iter_mut().enumerate() {
                if !copy.title {
                    continue;
                }
                let candidate = copy.runs.iter().map(|&(_, _, n)| n as u64).sum::<u64>();
                let start = dirty[i].0.span().0 as usize;
                let mut runs: Vec<(usize, u64, usize)> = Vec::with_capacity(kept_runs[i].len());
                for &(from, to, len) in &kept_runs[i] {
                    let a = from - start;
                    let at = (to - memory.data as usize) as u64;
                    if let Some(last) = runs.last_mut()
                        && last.0 + last.2 == a
                        && last.1 + last.2 as u64 == at
                    {
                        last.2 += len;
                        continue;
                    }
                    runs.push((a, at, len));
                }
                unmapped_bytes += candidate.saturating_sub(runs.iter().map(|&(_, _, n)| n as u64).sum::<u64>());
                copy.runs = runs;
            }
            title_run_count = copies.iter().filter(|c| c.title).map(|c| c.runs.len()).sum();
        }
        // (The pre-state is filled by the refresh - design section 71 - so a send has nothing to
        // do here for it. History: the off-by-default I-B candidate filled the sparse reference
        // from the sent bytes and checked it afterwards; both switches and their code were
        // removed by the S4.3 residual cleanup.)
    }
    let work: Vec<(usize, &[(usize, usize)], usize)> = chunk_plans
        .into_iter()
        .map(|(dirty_idx, start, end, rel_bytes)| {
            let (shadow, ranges) = &dirty[dirty_idx];
            let from = shadow.card_data() as usize;
            let to = memory.data + copies[dirty_idx].pairs.0 as usize + rel_bytes as usize;
            (from, &ranges[start..end], to)
        })
        .collect();
    let run_scatter = |i: usize| {
        let (from, ranges, to) = work[i];
        let mut to = to as *mut [u32; 2];
        for &(a, b) in ranges.iter().filter(|r| short(r)) {
            for offset in (a..b).step_by(4) {
                // SAFETY: inside the copy's mapping (its CPU side, which
                // the thread that asked, and waits, alone writes in these
                // ranges) and inside the memory, which has room for every
                // pair, a piece of work's behind the last one's.
                unsafe {
                    let word = ((from + offset) as *const u32).read_unaligned();
                    to.write([offset as u32, word]);
                    to = to.add(1);
                }
            }
        }
    };
    total_run_bytes = total_run_bytes.saturating_sub(unmapped_bytes);
    STATS[0].fetch_add(total_run_bytes, Ordering::Relaxed);
    STATS[1].fetch_add((moves.len() + title_run_count) as u64, Ordering::Relaxed);
    let beside = beside();
    let parallelize_copies =
        !beside && !moves.is_empty() && (!work.is_empty() || total_run_bytes >= PARALLEL_COPY_MIN_BYTES);
    let mut copying = None;
    if parallelize_copies {
        let (copy_pieces, copy_tasks) = pack_copy_tasks(&moves);
        let n_scatter = work.len();
        let total_tasks = n_scatter + copy_tasks.len();
        let one = |i: usize| {
            if i < n_scatter {
                run_scatter(i);
            } else {
                let (lo, hi) = copy_tasks[i - n_scatter];
                for &(from, to, len) in &copy_pieces[lo..hi] {
                    // SAFETY: disjoint non-overlapping destination slices in
                    // `memory.data` and read-only CPU-side source mappings.
                    unsafe { std::ptr::copy_nonoverlapping(from as *const u8, to as *mut u8, len) };
                }
            }
        };
        if total_tasks > 1 {
            crate::land::each_under(total_tasks, &one);
        } else if total_tasks == 1 {
            one(0);
        }
    } else {
        if !work.is_empty() {
            if work.len() > 1 {
                crate::land::each_under(work.len(), &run_scatter);
            } else {
                run_scatter(0);
            }
        }
        if beside {
            copying = Some(crate::shadow::copy_beside(moves));
        } else {
            for &(from, to, len) in &moves {
                // SAFETY: inside the CPU-side mapping and `memory.data`.
                unsafe { std::ptr::copy_nonoverlapping(from as *const u8, to as *mut u8, len) };
            }
        }
    }
    STATS[2].fetch_add(total_pair_words, Ordering::Relaxed);
    STATS[3].fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
    Some(Own { memory, copies, used: at, copying: std::sync::Mutex::new(copying) })
}

impl Own {
    /// Used extent, including the packed scatter pairs, for the copy queue
    /// (the long runs copied first, [`Own::copied`]).
    pub(super) fn source(&self) -> (&ID3D12Resource, u64) {
        self.copied();
        (&self.memory.buffer, self.used)
    }

    /// Waits for the long runs still being copied into the memory; its time
    /// is counted with taking them.
    pub(super) fn copied(&self) {
        let copying = self.copying.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(copying) = copying {
            let began = std::time::Instant::now();
            copying.join();
            STATS[3].fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
        }
    }

    /// Records the sends into `list`; the copies that `looked` says are in
    /// `COPY_DEST`, the others in the common state. Those with a "before" are
    /// left readable by compute shaders.
    ///
    /// # Safety
    /// An open list of ours, whose compute state is set anew behind this.
    pub(super) unsafe fn record(
        &self,
        host: &Host,
        list: &ID3D12GraphicsCommandList,
        dirty: &[(std::sync::Arc<Shadow>, crate::shadow::DirtyRanges)],
        looked: impl Fn(&Shadow) -> bool,
        from: Option<&ID3D12Resource>,
    ) {
        let source = from.unwrap_or(&self.memory.buffer);
        let read = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
        let write = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        let dest = D3D12_RESOURCE_STATE_COPY_DEST;
        let (mut first, mut last) = (Vec::new(), Vec::new());
        for ((shadow, _), copy) in dirty.iter().zip(&self.copies) {
            if crate::shadow::history_target(shadow) {
                // What the plan memory holds at the offset the copy will read (design section 92):
                // the bytes must be there by the time the list executes.
                let plan_first = copy.runs.first().map(|&(_, from, n)| {
                    let span = n.min(16);
                    // SAFETY: the plan's own mapping, and `from + span` is inside what it holds.
                    unsafe { std::slice::from_raw_parts((self.memory.data + from as usize) as *const u8, span) }.to_vec()
                });
                tracing::info!(
                    copy = shadow.id(),
                    dest = format_args!("{:?}", windows::core::Interface::as_raw(&shadow.buffer)),
                    source = format_args!("{:?}", windows::core::Interface::as_raw(source)),
                    runs = copy.runs.len(),
                    pairs = copy.pairs.1,
                    copies = self.copies.len(),
                    dirty = dirty.len(),
                    plan_first = format_args!("{:?}", plan_first),
                    "history: the send plan records a copy (design section 91/92)"
                );
            }
            for &(a, from, n) in &copy.runs {
                // SAFETY: the caller's; live buffers, ranges inside them.
                unsafe { list.CopyBufferRegion(&shadow.buffer, a as u64, source, from, n as u64) };
            }
            let mut state = (looked(shadow) || !copy.runs.is_empty()).then_some(dest);
            if copy.pairs.1 > 0 {
                if let Some(was) = state {
                    first.push(transition(&shadow.buffer, was, write));
                }
                state = Some(write);
            }
            let hashed = shadow.card_has_before();
            let has_writes = !copy.runs.is_empty() || copy.pairs.1 > 0;
            // Bytes this copy writes (runs, and pairs as 8-byte words).
            let wrote = copy.runs.iter().map(|&(_, _, n)| n as u64).sum::<u64>() + u64::from(copy.pairs.1) * 8;
            if let Some(was) = state
                && has_writes
            {
                if hashed {
                    last.push(transition(&shadow.buffer, was, read));
                } else {
                    // A copy with no "before" hash is left in COPY_DEST (runs)
                    // or UNORDERED_ACCESS (pairs) with no closing transition,
                    // where a shader of this submission may read it as an SRV -
                    // the indirect clamp reads the title's argument buffer: the
                    // D3D12 copy -> shader-read visibility hazard of round 122's
                    // hot window. Counted always; the transition is recorded only
                    // with VICTORY_SEND_BARRIER=1 (opt-in: the confirmation
                    // block's first pair reversed the hot-window separation).
                    note_send_without_before(wrote);
                    note_send_transition_who(shadow, wrote);
                    if send_barrier() {
                        last.push(transition(&shadow.buffer, was, read));
                        note_send_closed_after(wrote);
                    }
                }
            }
        }
        // SAFETY: the caller's; live objects.
        unsafe {
            if !first.is_empty() {
                crate::barstat::rb(list, &first);
            }
            if let Some(pass) = pass(host)
                && self.copies.iter().any(|c| c.pairs.1 > 0)
            {
                list.SetComputeRootSignature(&pass.root);
                list.SetPipelineState(&pass.pso);
                list.SetComputeRootShaderResourceView(1, source.GetGPUVirtualAddress());
                for ((shadow, _), copy) in dirty.iter().zip(&self.copies).filter(|(_, c)| c.pairs.1 > 0) {
                    list.SetComputeRootUnorderedAccessView(2, shadow.buffer_gpu());
                    const MOST: u32 = 64 * D3D12_CS_DISPATCH_MAX_THREAD_GROUPS_PER_DIMENSION;
                    let (at, words) = copy.pairs;
                    let mut done = 0;
                    while done < words {
                        let n = (words - done).min(MOST);
                        let constants = [at as u32 + done * 8, n];
                        list.SetComputeRoot32BitConstants(0, 2, constants.as_ptr().cast(), 0);
                        list.Dispatch(n.div_ceil(64), 1, 1);
                        done += n;
                    }
                }
            }
            if !last.is_empty() {
                crate::barstat::rb(list, &last);
            }
        }
    }

    /// The memory, to be kept until the submission has run.
    pub(super) fn memory(self) -> Memory {
        self.copied();
        self.memory
    }
}

#[cfg(test)]
mod tests {
    use super::{COPY_TASK_BYTES, pack_copy_tasks, span_census};

    #[test]
    fn the_span_census_merges_runs_within_the_gap_cap() {
        // (offset in the copy, bytes): two runs touching, a third 150 bytes behind, one far away.
        let runs = [(0usize, 100usize), (100, 50), (300, 50), (1000, 10)];
        assert_eq!(span_census(&runs, 256), (2, 360), "gaps of 0 and 150 merge; 650 does not");
        assert_eq!(span_census(&runs, 64), (3, 210), "only the touching pair merges");
        assert_eq!(span_census(&[(0, 0)], 256), (1, 0), "an empty run is a span of no bytes");
    }

    #[test]
    fn pack_copy_tasks_splits_large_and_groups_small() {
        let moves = vec![
            (0x1000, 0x2000, 4096),
            (0x3000, 0x4000, 8192),
            (0x10_0000, 0x20_0000, COPY_TASK_BYTES * 2 + 5000),
            (0x90_0000, 0xa0_0000, 1024),
        ];
        let (pieces, tasks) = pack_copy_tasks(&moves);
        assert!(tasks.len() >= 3);
        let mut covered = 0usize;
        let mut reconstructed = Vec::new();
        for &(lo, hi) in &tasks {
            assert!(lo < hi);
            assert_eq!(lo, covered);
            covered = hi;
            for &p in &pieces[lo..hi] {
                reconstructed.push(p);
            }
        }
        assert_eq!(covered, pieces.len());
        let expected_bytes: usize = moves.iter().map(|m| m.2).sum();
        let actual_bytes: usize = reconstructed.iter().map(|m| m.2).sum();
        assert_eq!(actual_bytes, expected_bytes);
        // Verify contiguous reconstruction of the large split move
        assert_eq!(reconstructed[2], (0x10_0000, 0x20_0000, COPY_TASK_BYTES));
        assert_eq!(reconstructed[3], (0x10_0000 + COPY_TASK_BYTES, 0x20_0000 + COPY_TASK_BYTES, COPY_TASK_BYTES));
        assert_eq!(reconstructed[4], (0x10_0000 + COPY_TASK_BYTES * 2, 0x20_0000 + COPY_TASK_BYTES * 2, 5000));
    }

    #[test]
    fn pack_copy_tasks_handles_empty_exact_and_zero_length() {
        let (pieces, tasks) = pack_copy_tasks(&[]);
        assert!(pieces.is_empty());
        assert!(tasks.is_empty());

        let (pieces, tasks) = pack_copy_tasks(&[(0x1000, 0x2000, 0), (0x3000, 0x4000, 0)]);
        assert!(pieces.is_empty());
        assert!(tasks.is_empty());

        let (pieces, tasks) = pack_copy_tasks(&[
            (0x1000, 0x2000, 0),
            (0x10_0000, 0x20_0000, COPY_TASK_BYTES),
            (0x30_0000, 0x40_0000, 0),
        ]);
        assert_eq!(pieces, vec![(0x10_0000, 0x20_0000, COPY_TASK_BYTES)]);
        assert_eq!(tasks, vec![(0, 1)]);
    }

    use super::*;

    /// A compiler that drops the embedded root signature must not silently
    /// turn submission-owned short uploads into missing writes.
    #[test]
    #[ignore = "requires a D3D12 adapter and a working helper-shader compiler"]
    fn scatter_updates_selected_words_and_keeps_the_rest() {
        let host = host().expect("a real D3D12 host is required");
        let pass = pass(host).expect("the submission-owned scatter shader must be available");
        let initial: [u32; 64] = std::array::from_fn(|i| 0x1234_0000 | i as u32);
        let updates = [(3usize, 0xdead_beefu32), (29, 0x0123_4567), (61, 0x89ab_cdef)];
        let mut expected = initial;
        for &(index, value) in &updates {
            expected[index] = value;
        }
        let (upload, data) = host.upload_buffer(296).expect("upload buffer");
        let output = host.uav_buffer(256).expect("scatter destination");
        let readback = host.read_back_buffer(256).expect("readback buffer");
        let commands = host.new_list().expect("command list");
        // SAFETY: all mappings and copies stay inside their owned buffers.
        // Every resource remains alive until the synchronous submission ends.
        let actual = unsafe {
            data.cast::<u32>().copy_from_nonoverlapping(initial.as_ptr(), initial.len());
            data.add(256).write_bytes(0, 40);
            for (i, &(index, value)) in updates.iter().enumerate() {
                let pair = data.add(272 + i * 8).cast::<u32>();
                pair.write((index * 4) as u32);
                pair.add(1).write(value);
            }
            commands.list.ResourceBarrier(&[transition(
                &output, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST,
            )]);
            commands.list.CopyBufferRegion(&output, 0, &upload, 0, 256);
            commands.list.ResourceBarrier(&[transition(
                &output, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            )]);
            commands.list.SetComputeRootSignature(&pass.root);
            commands.list.SetPipelineState(&pass.pso);
            let constants = [16u32, updates.len() as u32];
            commands.list.SetComputeRoot32BitConstants(0, 2, constants.as_ptr().cast(), 0);
            commands.list.SetComputeRootShaderResourceView(1, upload.GetGPUVirtualAddress() + 256);
            commands.list.SetComputeRootUnorderedAccessView(2, output.GetGPUVirtualAddress());
            commands.list.Dispatch(1, 1, 1);
            commands.list.ResourceBarrier(&[transition(
                &output, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            commands.list.CopyBufferRegion(&readback, 0, &output, 0, 256);
            commands.list.Close().expect("close scatter list");
            host.execute_sync_internal(&commands);
            let mut mapped = std::ptr::null_mut();
            readback.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 256 }), Some(&mut mapped))
                .expect("map completed readback");
            let words = *mapped.cast::<[u32; 64]>();
            readback.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
            host.device.GetDeviceRemovedReason().expect("device remains healthy");
            words
        };
        assert_eq!(actual, expected, "changed words and untouched neighbors");
    }
}
#[cfg(test)]
mod merged_read_tests {
    use super::read_title_move;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree,
    };

    /// A source region `len` bytes long: `commit` bytes are committed and filled with `byte`, the
    /// rest is reserved and never committed (an unmapped page, as a title send may meet).
    fn source(len: usize, commit: usize, byte: u8) -> Option<*mut std::ffi::c_void> {
        let base = unsafe { VirtualAlloc(std::ptr::null(), len, MEM_RESERVE, PAGE_READWRITE) };
        if base.is_null() {
            return None;
        }
        if commit != 0 && unsafe { VirtualAlloc(base, commit, MEM_COMMIT, PAGE_READWRITE) }.is_null() {
            unsafe { VirtualFree(base, 0, MEM_RELEASE) };
            return None;
        }
        if commit != 0 {
            // SAFETY: the first `commit` bytes of our reservation are committed above.
            unsafe { std::slice::from_raw_parts_mut(base.cast::<u8>(), commit) }.fill(byte);
        }
        Some(base)
    }

    /// A long move with every page mapped goes as ONE read and carries exactly the move's bytes.
    #[test]
    fn a_long_fully_mapped_move_is_one_read() {
        const K: usize = 64 << 10;
        let len = 2 * K + 9;
        let Some(base) = source(len, len, 0x5a) else { return };
        let mut dst = vec![0u8; len];
        let (from, to) = (base as usize, dst.as_mut_ptr() as usize);
        let runs = read_title_move(from, to, len, true);
        // SAFETY: our reservation and destination buffer of `len` bytes; compared before the free.
        let copied = unsafe { std::slice::from_raw_parts(from as *const u8, len) }.to_vec();
        unsafe { VirtualFree(base, 0, MEM_RELEASE) };
        assert_eq!(runs, vec![(from, to, len)], "one merged read keeps the whole move");
        assert_eq!(dst, copied, "the destination holds the move's bytes");
    }

    /// A hole in the second 64 KiB chunk: the merged read fails and the chunk walk keeps exactly the
    /// mapped chunk, counts the skipped one, and gives the same runs on both paths.
    #[test]
    fn a_hole_falls_back_to_the_chunk_walk_unchanged() {
        const K: usize = 64 << 10;
        let Some(base) = source(2 * K, K, 0xa5) else { return };
        let mut dst = vec![0u8; 2 * K];
        let (from, to) = (base as usize, dst.as_mut_ptr() as usize);
        let chunks_before = super::super::SEND_UNMAPPED_CHUNKS.load(std::sync::atomic::Ordering::Relaxed);
        let merged = read_title_move(from, to, 2 * K, true);
        let chunks_after_merged = super::super::SEND_UNMAPPED_CHUNKS.load(std::sync::atomic::Ordering::Relaxed);
        let walked = read_title_move(from, to, 2 * K, false);
        let chunks_after_walk = super::super::SEND_UNMAPPED_CHUNKS.load(std::sync::atomic::Ordering::Relaxed);
        // SAFETY: our reservation and destination buffer of 2 * K bytes; copied before the free.
        let copied = unsafe { std::slice::from_raw_parts(from as *const u8, K) }.to_vec();
        unsafe { VirtualFree(base, 0, MEM_RELEASE) };
        assert_eq!(merged, vec![(from, to, K)], "only the mapped chunk is kept");
        assert_eq!(walked, merged, "the fallback keeps the same runs as the walk");
        assert_eq!(chunks_after_merged - chunks_before, 1, "the skipped chunk is counted");
        assert_eq!(chunks_after_walk - chunks_after_merged, 1, "and counted the same way by the walk");
        assert_eq!(&dst[..K], copied, "the mapped chunk's bytes reach the destination");
    }

    /// A move shorter than one chunk is one read either way (nothing to merge).
    #[test]
    fn a_short_move_is_the_same_single_chunk() {
        let len = 100;
        let Some(base) = source(len, len, 0x11) else { return };
        let mut dst = vec![0u8; len];
        let (from, to) = (base as usize, dst.as_mut_ptr() as usize);
        let merged = read_title_move(from, to, len, true);
        let walked = read_title_move(from, to, len, false);
        unsafe { VirtualFree(base, 0, MEM_RELEASE) };
        assert_eq!(merged, vec![(from, to, len)]);
        assert_eq!(merged, walked);
    }
}
