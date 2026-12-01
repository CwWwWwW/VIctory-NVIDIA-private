//! A fault's own account (diagnostics, design section 125): the up-copy check's gated sparse
//! configuration crashed on the start screen without a dump that outlived the run (the title's
//! dumps went to the transient T:), and the first-chance fault it left was one of thousands of
//! page-protection faults the layer itself causes (the write watch). So: every first-chance
//! exception is kept cheaply in a table (by faulting instruction: the data address, its page's
//! state and protection, and how often), plus a ring of the last few with their stacks; and when
//! the fault goes unhandled (a last-chance handler, called before the title's own crash reporter)
//! the table and the ring are written to VICTORY_CRASH_NOTE (or a file in the temp directory).
//! Armed only while the up-copy check is on: normal runs are untouched.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery};

/// A fault's record, as Windows hands it to a vectored handler.
#[repr(C)]
struct ExceptionRecord {
    code: u32,
    flags: u32,
    record: *mut ExceptionRecord,
    address: *mut core::ffi::c_void,
    number: u32,
    information: [usize; 15],
}

#[repr(C)]
struct ExceptionPointers {
    record: *mut ExceptionRecord,
    context: *mut core::ffi::c_void,
}

unsafe extern "system" {
    fn RtlAddVectoredExceptionHandler(first: u32, handler: unsafe extern "system" fn(*mut ExceptionPointers) -> i32) -> *mut core::ffi::c_void;
    fn RtlCaptureStackBackTrace(skip: u32, capture: u32, frames: *mut *mut core::ffi::c_void, hash: *mut u32) -> u16;
    fn GetModuleHandleW(name: *const u16) -> *mut core::ffi::c_void;
    fn RtlPcToFileHeader(pc: *mut core::ffi::c_void, base: *mut *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    fn GetModuleFileNameW(module: *mut core::ffi::c_void, name: *mut u16, size: u32) -> u32;
}

/// An address as its module's name and its offset in it (empty if no module holds it).
fn module_of(address: usize) -> String {
    let mut base: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: RtlPcToFileHeader fills the base of the module holding the address, or leaves it null.
    let got = unsafe { RtlPcToFileHeader(address as *mut core::ffi::c_void, &mut base) };
    if got.is_null() || base.is_null() {
        return String::new();
    }
    let mut name = [0u16; 260];
    // SAFETY: the buffer is the size given.
    let n = unsafe { GetModuleFileNameW(base, name.as_mut_ptr(), name.len() as u32) } as usize;
    let full = String::from_utf16_lossy(&name[..n.min(name.len())]);
    let short = full.rsplit(['\\', '/']).next().unwrap_or("").to_string();
    format!("{short}+{:#x}", address.wrapping_sub(base as usize))
}

/// How many faulting instructions are kept.
const TABLE: usize = 48;
/// How many faults are kept whole (the last ones before the unhandled one).
const RING: usize = 8;
/// A ring entry's room.
const SLOT: usize = 320;

/// One faulting instruction's last fault.
struct Entry {
    at: AtomicU64,
    data: AtomicU64,
    state: AtomicU32,
    protect: AtomicU32,
    count: AtomicU64,
}

impl Entry {
    const fn new() -> Entry {
        Entry { at: AtomicU64::new(u64::MAX), data: AtomicU64::new(0), state: AtomicU32::new(0), protect: AtomicU32::new(0), count: AtomicU64::new(0) }
    }
}

static TABLE_ENTRIES: [Entry; TABLE] = [const { Entry::new() }; TABLE];

/// A ring entry: its length and bytes.
struct Slot {
    len: AtomicU32,
    bytes: std::cell::UnsafeCell<[u8; SLOT]>,
}

// SAFETY: a slot is written whole by the one faulting thread that claimed its index (the ring's
// counter hands each index to one caller at a time), and read only after its length is published.
unsafe impl Sync for Slot {}

static RING_SLOTS: [Slot; RING] = [const { Slot { len: AtomicU32::new(0), bytes: std::cell::UnsafeCell::new([0; SLOT]) } }; RING];
static RING_NEXT: AtomicU64 = AtomicU64::new(0);

/// Where the account goes: VICTORY_CRASH_NOTE, else victory-crash-note.txt in the temp directory.
fn note_path() -> std::path::PathBuf {
    std::env::var_os("VICTORY_CRASH_NOTE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("victory-crash-note.txt"))
}

/// A fault's kind, as the record has it.
fn details(record: *mut ExceptionRecord) -> (u32, usize, usize, bool) {
    if record.is_null() {
        return (0, 0, 0, false);
    }
    // SAFETY: Windows hands a valid record; it is only read.
    let record = unsafe { &*record };
    let address = record.address as usize;
    let (mut data, mut write) = (0, false);
    if record.number >= 2 {
        write = record.information[0] == 1;
        data = record.information[1];
    }
    (record.code, address, data, write)
}

/// The page data is in: committed, and its protection; 0 and 0 if not committed.
fn page_of(data: usize) -> (u32, u32) {
    // SAFETY: a zeroed MEMORY_BASIC_INFORMATION is a valid buffer for VirtualQuery.
    let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    let found = unsafe { VirtualQuery(data as *const _, &mut mbi, std::mem::size_of_val(&mbi)) } != 0;
    if !found || mbi.State != MEM_COMMIT {
        return (mbi.State, 0);
    }
    (mbi.State, mbi.Protect)
}

/// Keeps one fault: the instruction's last data address, state and protection, and the count.
fn keep(code: u32, address: usize, data: usize, write: bool) {
    let _ = write;
    if code != 0xc000_0005 {
        return;
    }
    let (state, protect) = page_of(data);
    for entry in &TABLE_ENTRIES {
        if entry.at.load(Ordering::Relaxed) == address as u64 {
            entry.data.store(data as u64, Ordering::Relaxed);
            entry.state.store(state, Ordering::Relaxed);
            entry.protect.store(protect, Ordering::Relaxed);
            entry.count.fetch_add(1, Ordering::Relaxed);
            return;
        }
    }
    for entry in &TABLE_ENTRIES {
        if entry
            .at
            .compare_exchange(u64::MAX, address as u64, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
        {
            entry.data.store(data as u64, Ordering::Relaxed);
            entry.state.store(state, Ordering::Relaxed);
            entry.protect.store(protect, Ordering::Relaxed);
            entry.count.store(1, Ordering::Relaxed);
            return;
        }
    }
}

/// Keeps the last few faults whole, with their stacks.
fn keep_whole(code: u32, address: usize, data: usize, write: bool, base: usize) {
    let (site, copy) = crate::host::upcheck::where_now();
    let (state, protect) = page_of(data);
    let mut text = format!(
        "fault {code:#x}: instruction {address:#x} (ours {:#x}), data {data:#x}, {}; state/protect {state:#x}/{protect:#x}; check at site {site}, copy {copy}\n",
        address.wrapping_sub(base),
        if write { "write" } else { "read" },
    );
    // SAFETY: up to 10 addresses are written into the array.
    let mut frames = [std::ptr::null_mut::<core::ffi::c_void>(); 10];
    let count = unsafe { RtlCaptureStackBackTrace(0, frames.len() as u32, frames.as_mut_ptr(), std::ptr::null_mut()) } as usize;
    for (i, frame) in frames[..count].iter().enumerate() {
        let at = *frame as usize;
        text.push_str(&format!("  frame {i}: {at:#x} ours {:#x}\n", at.wrapping_sub(base)));
    }
    let index = (RING_NEXT.fetch_add(1, Ordering::AcqRel) % RING as u64) as usize;
    let slot = &RING_SLOTS[index];
    let bytes = text.as_bytes();
    let n = bytes.len().min(SLOT);
    // SAFETY: this index is this thread's alone (RING_NEXT hands each out once until it wraps),
    // and a reader is the unhandled fault, after which nothing runs.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), slot.bytes.get() as *mut u8, n) };
    slot.len.store(n as u32, Ordering::Release);
}

/// The first-chance handler: keeps the fault and lets it go on to whoever handles it.
unsafe extern "system" fn note(info: *mut ExceptionPointers) -> i32 {
    // SAFETY: Windows hands a valid EXCEPTION_POINTERS to a vectored handler.
    let record = if info.is_null() { std::ptr::null_mut() } else { unsafe { (*info).record } };
    let (code, address, data, write) = details(record);
    // SAFETY: the running image's handle; a null name asks for the image itself.
    let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
    keep(code, address, data, write);
    if code == 0xc000_0005 {
        keep_whole(code, address, data, write, base);
    }
    0 // EXCEPTION_CONTINUE_SEARCH: the fault is handled, or reported, as it would have been.
}

/// The last-chance handler: the fault nothing handled, with what was kept of the ones before it.
unsafe extern "system" fn note_last(info: *mut ExceptionPointers) -> i32 {
    // SAFETY: Windows hands a valid EXCEPTION_POINTERS to a vectored handler.
    let record = if info.is_null() { std::ptr::null_mut() } else { unsafe { (*info).record } };
    let (code, address, data, write) = details(record);
    // SAFETY: the running image's handle; a null name asks for the image itself.
    let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
    let (state, protect) = page_of(data);
    let (site, copy) = crate::host::upcheck::where_now();
    let mut text = format!(
        "unhandled fault {code:#x}: instruction {address:#x} (ours {:#x}), data {data:#x}, {}; state/protect {state:#x}/{protect:#x}; check at site {site}, copy {copy}\n",
        address.wrapping_sub(base),
        if write { "write" } else { "read" },
    );
    text.push_str("(a data page that is not committed, or is no-access or guarded, is one no page handler can fix)\n");
    text.push_str("its stack, by module:\n");
    // SAFETY: up to 20 addresses are written into the array.
    let mut frames = [std::ptr::null_mut::<core::ffi::c_void>(); 20];
    let count = unsafe { RtlCaptureStackBackTrace(0, frames.len() as u32, frames.as_mut_ptr(), std::ptr::null_mut()) } as usize;
    for (i, frame) in frames[..count].iter().enumerate() {
        text.push_str(&format!("  frame {i}: {}\n", module_of(*frame as usize)));
    }
    text.push_str("\nfaulting instructions kept:\n");
    for entry in &TABLE_ENTRIES {
        let at = entry.at.load(Ordering::Relaxed);
        if at == u64::MAX {
            continue;
        }
        text.push_str(&format!(
            "  instruction {at:#x} (ours {:#x}) x{}, last data {:#x}, state/protect {:#x}/{:#x}\n",
            at.wrapping_sub(base as u64),
            entry.count.load(Ordering::Relaxed),
            entry.data.load(Ordering::Relaxed),
            entry.state.load(Ordering::Relaxed),
            entry.protect.load(Ordering::Relaxed)
        ));
    }
    text.push_str("\nthe last faults whole:\n");
    let next = RING_NEXT.load(Ordering::Acquire);
    for i in 0..RING {
        let index = ((next + i as u64) % RING as u64) as usize;
        let slot = &RING_SLOTS[index];
        let len = slot.len.load(Ordering::Acquire) as usize;
        if len == 0 {
            continue;
        }
        // SAFETY: the bytes were published by their writer and nothing overwrites this slot since.
        let bytes = unsafe { std::slice::from_raw_parts(slot.bytes.get() as *const u8, len.min(SLOT)) };
        text.push_str(&String::from_utf8_lossy(bytes));
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).truncate(true).write(true).open(note_path()) {
        use std::io::Write;
        let _ = file.write_all(text.as_bytes());
        let _ = file.flush();
    }
    0 // EXCEPTION_CONTINUE_SEARCH: the title's own crash reporter still gets it.
}

/// Arms the handlers once: the first-chance one and the last-chance one after it.
pub(crate) fn arm() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: the handlers only read the exception they are given and never unwind across the
        // FFI boundary.
        let first = unsafe { RtlAddVectoredExceptionHandler(1, note) };
        let last = unsafe { RtlAddVectoredExceptionHandler(0, note_last) };
        if first.is_null() || last.is_null() {
            tracing::warn!("crash note: a first-chance or last-chance handler was not armed");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page the code itself is on is committed and writable: what the note says of a good page.
    #[test]
    fn the_note_names_a_page_the_code_can_write() {
        static HERE: u8 = 1;
        let (state, protect) = page_of(&HERE as *const u8 as usize);
        assert_eq!(state, MEM_COMMIT, "the image's own page is not committed");
        assert_eq!(protect & (PAGE_NOACCESS | PAGE_GUARD), 0, "the image's own page is no-access or guarded");
    }

    /// Where the check says it is: what a fault's account reads.
    #[test]
    fn the_check_says_where_it_was() {
        crate::host::upcheck::mark(4, 7);
        assert_eq!(crate::host::upcheck::where_now(), (4, 7));
        crate::host::upcheck::mark(0, 0);
        assert_eq!(crate::host::upcheck::where_now(), (0, 0));
    }
}
