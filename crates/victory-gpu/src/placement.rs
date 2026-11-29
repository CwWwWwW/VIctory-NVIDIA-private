//! Where a copy of title memory lives on the PC: the placement policy.
//!
//! The console has one memory; the PC has a system RAM and a card. The layer keeps a copy of every
//! title buffer or window the GPU touches, and until now the class of that copy was decided by its
//! size (shadow::card_limits, shadow::window_card_most) and a refusal was for the rest of the
//! session (shadow.rs:291). Size does not predict what the GPU does with the bytes, and an 8 GB card
//! starts the session with the classes its first few minutes happened to admit.
//!
//! This module is the decision of docs/pc-native-memory.md: given what the layer has seen of a copy
//! (its console memory attributes, whether shaders write it, how often they read it, how much the
//! title's CPU writes) and what the host has room for, it says which class the copy takes. The
//! classes and their measured costs on this machine (RTX 5050 Laptop, 8 GB, driver 32.0.16.2114,
//! host::bus, 2026-11-30):
//!
//! | class | one host buffer in | GPU reads | GPU stores | CPU writes | CPU reads |
//! | --- | --- | --- | --- | --- | --- |
//! | Direct | none: a heap over the title's bytes | 9.9 GB/s | 2.1 GB/s | direct | direct |
//! | Mapped | GPU_UPLOAD, card memory the CPU maps | 339 GB/s | 107 GB/s | 10.7 GB/s | copy down |
//! | Device | DEFAULT, card memory | 340 GB/s | 108 GB/s | staging | copy down |
//! | System | CUSTOM/WRITE_BACK/L0, PC memory | 9.9 GB/s | 2.1 GB/s | 25.6 GB/s | direct |
//!
//! The decision is pure so it can be tested without a device, and it is recorded
//! (placement::decided) so a run's line can be read back against what the copy machinery actually
//! used. Wiring it into shadow.rs replaces the size thresholds there; until that lands the module is
//! built and tested but not on the allocation path (hence the dead-code allowance).
#![allow(dead_code)]

use std::sync::atomic::{AtomicU64, Ordering};

/// Where a copy's GPU-visible bytes live. Exactly one class per copy
/// (docs/pc-native-memory.md section 3).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Placement {
    /// No host buffer: a heap is opened over the title's own bytes (crate::inplace). GPU access
    /// crosses the bus; the class with nothing to copy.
    Direct,
    /// One buffer in card memory the CPU maps (D3D12_HEAP_TYPE_GPU_UPLOAD). The CPU's writes land
    /// in card memory through the mapping; shader writes come back with a GPU copy.
    Mapped,
    /// One buffer in the card's own memory (D3D12_HEAP_TYPE_DEFAULT). The CPU's writes arrive
    /// through a transient staging ring; shader writes come back with a GPU copy.
    Device,
    /// One buffer in the PC's memory (CUSTOM/WRITE_BACK/L0) that shaders reach over the bus. The
    /// fallback when the card cannot hold the copy.
    System,
}

impl Placement {
    pub(crate) const ALL: [Placement; 4] =
        [Placement::Direct, Placement::Mapped, Placement::Device, Placement::System];

    pub(crate) fn index(self) -> usize {
        match self {
            Placement::Direct => 0,
            Placement::Mapped => 1,
            Placement::Device => 2,
            Placement::System => 3,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Placement::Direct => "direct",
            Placement::Mapped => "mapped",
            Placement::Device => "device",
            Placement::System => "system",
        }
    }
}

/// What the layer knows about one copy's use. A fresh copy has no counts; the first decision is
/// then taken from the console's own memory attributes (D4) and later ones from the counters (D2).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Profile {
    /// The title's allocation is write-combined (xmem::title_memory_write_combined): the title's
    /// CPU writes it and does not read it back.
    pub write_combined: bool,
    /// The title's allocation asked for card memory (an XMem GPU-optimal memory type): a hint that
    /// the GPU reads it, on the console's own reasoning.
    pub gpu_optimal: bool,
    /// The backing can be opened as a host heap (inplace::openability): a Direct copy is possible.
    pub openable: bool,
    /// Shaders have been declared to write it in the observation window.
    pub gpu_written: bool,
    /// GPU reads recorded in the observation window (one per draw or dispatch that named it).
    pub gpu_reads: u64,
    /// 64 KiB pages of it the title's CPU wrote in the observation window.
    pub cpu_writes: u64,
}

impl Profile {
    /// Whether the GPU has touched the copy at all: a copy with no GPU touch at all is a candidate
    /// for Direct, which has nothing to copy (D3).
    pub(crate) fn gpu_touched(&self) -> bool {
        self.gpu_written || self.gpu_reads > 0
    }

    /// A read-heavy copy: more than one GPU read of it in the observation window.
    pub(crate) fn read_hot(&self) -> bool {
        self.gpu_reads >= 2
    }
}

/// What the host has room for, in bytes, by class. The card's two classes share the card's budget;
/// they are passed separately because GPU_UPLOAD and DEFAULT are admitted by different DXGI/D3D12
/// rules and the ledger keeps them apart (residency).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Host {
    /// D3D12_HEAP_TYPE_GPU_UPLOAD is supported (resizable BAR and driver).
    pub mapped_vram: bool,
    /// Bytes free for Mapped copies of this size.
    pub mapped_room: u64,
    /// Bytes free for Device copies.
    pub device_room: u64,
    /// Bytes free of system memory for a System copy.
    pub system_room: u64,
}

impl Host {
    /// A host with no card memory at all: every copy is Direct or System.
    pub(crate) fn no_card(system_room: u64) -> Self {
        Self { mapped_vram: false, mapped_room: 0, device_room: 0, system_room }
    }

    fn fits(room: u64, size: u64) -> bool {
        room >= size
    }
}

/// Why a class was not taken: the ledger's way of showing a run what the machine refused. More than
/// one of these can be set for one decision.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Refused {
    /// The host has no GPU_UPLOAD heap.
    pub no_bar: bool,
    /// The card's mapped room is short.
    pub mapped_room: bool,
    /// The card's device room is short.
    pub device_room: bool,
    /// The PC's memory cannot take a System copy of this size.
    pub system_room: bool,
    /// The backing cannot be opened, so Direct is not possible.
    pub not_openable: bool,
}

/// The decision for one copy: its class and what was refused on the way.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Choice {
    pub place: Placement,
    pub refused: Refused,
    /// Whether the profile had been observed at all (a fresh copy is decided from attributes).
    pub observed: bool,
}

/// Chooses the class for a copy of size bytes (docs/pc-native-memory.md, D2 and D4).
///
/// The order of the rules is the order of the evidence:
/// 1. memory the GPU has not touched is Direct when it can be opened, System otherwise (D3);
/// 2. write-combined memory is written by the title's CPU and never read back, so Mapped is its
///    class when the host has it: the CPU's writes land in card memory with no mirror and no send;
/// 3. what shaders write needs a GPU-side compare and copy-back, which Device has today and Mapped
///    had not yet been given, so Device is preferred while the card's device room allows, then
///    Mapped; both are card memory and both cost a copy-back;
/// 4. what shaders only read is Mapped when the host has it (a refresh from title pages is then one
///    CPU copy, where Device needs staging), else Device, else System;
/// 5. a copy the card cannot hold is System when the PC's memory can take it, and Direct when the
///    backing is openable and system memory is short; a copy with nowhere left is System anyway,
///    because the data has to live somewhere and the title's pages are already the authority.
pub(crate) fn decide(size: u64, profile: &Profile, host: &Host) -> Choice {
    let mut refused = Refused::default();
    let fits_mapped = host.mapped_vram && Host::fits(host.mapped_room, size);
    if !host.mapped_vram {
        refused.no_bar = true;
    } else if !fits_mapped {
        refused.mapped_room = true;
    }
    let fits_device = Host::fits(host.device_room, size);
    if !fits_device {
        refused.device_room = true;
    }
    let fits_system = Host::fits(host.system_room, size);
    if !fits_system {
        refused.system_room = true;
    }
    if !profile.openable {
        refused.not_openable = true;
    }
    let observed = profile.gpu_touched() || profile.cpu_writes > 0;
    let place = if !profile.gpu_touched() {
        if profile.openable {
            Placement::Direct
        } else {
            Placement::System
        }
    } else if profile.write_combined {
        // Written by the title's CPU and never read back: Mapped is the class that keeps the CPU's
        // writes in card memory with no mirror and no send. Without it, a System copy is cheaper
        // than a Device one (no staging copy per write); Device is the last card class when the PC's
        // memory is short, and Direct when the backing can be opened.
        if fits_mapped {
            Placement::Mapped
        } else if fits_system {
            Placement::System
        } else if fits_device {
            Placement::Device
        } else if profile.openable {
            Placement::Direct
        } else {
            Placement::System
        }
    } else if profile.gpu_written {
        if fits_device {
            Placement::Device
        } else if fits_mapped {
            Placement::Mapped
        } else if fits_system {
            Placement::System
        } else if profile.openable {
            Placement::Direct
        } else {
            Placement::System
        }
    } else if profile.read_hot() || profile.gpu_optimal {
        if fits_mapped {
            Placement::Mapped
        } else if fits_device {
            Placement::Device
        } else if fits_system {
            Placement::System
        } else if profile.openable {
            Placement::Direct
        } else {
            Placement::System
        }
    } else if profile.cpu_writes > 0 && fits_mapped {
        // Written by the title and read by the GPU, but not hot: the CPU's copy into the mapping is
        // one hop where System would need no hop at all but the GPU would read over the bus for
        // every use. The card is preferred while it has room; System is cheaper when it does not.
        Placement::Mapped
    } else if fits_system {
        Placement::System
    } else if fits_device {
        Placement::Device
    } else if profile.openable {
        Placement::Direct
    } else {
        Placement::System
    };
    Choice { place, refused, observed }
}

/// Whether a class already chosen may be looked at again. Refusals used to be for the session; a
/// class is revisited when enough frames have passed (a minimum residency keeps a decision from
/// flapping) and the class it refused has freed at least its own size since.
pub(crate) const FRAMES_BEFORE_RECONSIDER: u32 = 30;

pub(crate) fn reconsider(frames_in_class: u32, freed_bytes_since: u64, size: u64) -> bool {
    frames_in_class >= FRAMES_BEFORE_RECONSIDER && (freed_bytes_since >= size || freed_bytes_since == 0)
}

// --- The ledger's record of the decisions -----------------------------------

const CLASSES: usize = 4;

/// Decisions taken since the start as (count, bytes) by class, and the bytes of copies alive by
/// class. Both are set here and read by residency::placement_line; the copy machinery's own counters
/// (residency::fallback_add, direct_add) count what it did.
static DECIDED: [[AtomicU64; 2]; CLASSES] = [const { [const { AtomicU64::new(0) }; 2] }; CLASSES];
static LIVE: [[AtomicU64; 2]; CLASSES] = [const { [const { AtomicU64::new(0) }; 2] }; CLASSES];
/// Copies whose class was reconsidered (a decision after the first one).
static REVISED: AtomicU64 = AtomicU64::new(0);
/// Refusals on the way, by the Refused field: bar, mapped room, device room, system room, not
/// openable.
static REFUSED: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

fn refused_slots(refused: Refused) -> [bool; 5] {
    [refused.no_bar, refused.mapped_room, refused.device_room, refused.system_room, refused.not_openable]
}

/// Records a decision for a copy of size bytes. Called by the copy machinery where it chooses (and
/// again where it revises); the live bytes are adjusted by placed and let_go.
pub(crate) fn decided(choice: Choice, size: u64) {
    let slot = &DECIDED[choice.place.index()];
    slot[0].fetch_add(1, Ordering::Relaxed);
    slot[1].fetch_add(size, Ordering::Relaxed);
    for (i, was) in refused_slots(choice.refused).into_iter().enumerate() {
        if was {
            REFUSED[i].fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// A decision that was not the first for its copy.
pub(crate) fn revised() {
    REVISED.fetch_add(1, Ordering::Relaxed);
}

/// A copy of size bytes now lives in the class the decision chose.
pub(crate) fn placed(place: Placement, size: u64) {
    let slot = &LIVE[place.index()];
    slot[0].fetch_add(1, Ordering::Relaxed);
    slot[1].fetch_add(size, Ordering::Relaxed);
}

/// That copy went.
pub(crate) fn let_go(place: Placement, size: u64) {
    let slot = &LIVE[place.index()];
    slot[0].fetch_sub(1, Ordering::Relaxed);
    slot[1].fetch_sub(size, Ordering::Relaxed);
}

/// What the decisions have chosen so far: (count, bytes) per class, bytes alive per class, revisions
/// and refusals. For the placement line and the tests.
pub(crate) fn counts() -> ([[u64; 2]; CLASSES], [[u64; 2]; CLASSES], u64, [u64; 5]) {
    let mut decided = [[0u64; 2]; CLASSES];
    let mut live = [[0u64; 2]; CLASSES];
    for place in Placement::ALL {
        let i = place.index();
        decided[i] = [DECIDED[i][0].load(Ordering::Relaxed), DECIDED[i][1].load(Ordering::Relaxed)];
        live[i] = [LIVE[i][0].load(Ordering::Relaxed), LIVE[i][1].load(Ordering::Relaxed)];
    }
    let mut refused = [0u64; 5];
    for (i, slot) in REFUSED.iter().enumerate() {
        refused[i] = slot.load(Ordering::Relaxed);
    }
    (decided, live, REVISED.load(Ordering::Relaxed), refused)
}

/// The placement line this module contributes: what was decided and what the host refused, class by
/// class. residency::placement_line prints it.
pub(crate) fn line() -> String {
    let (decided, live, revised, refused) = counts();
    let mut out = String::from("placement:");
    for place in Placement::ALL {
        let i = place.index();
        out.push_str(&format!(
            " {} {} alive ({} MB, {} made, {} MB)",
            place.name(),
            live[i][0],
            live[i][1] >> 20,
            decided[i][0],
            decided[i][1] >> 20
        ));
    }
    out.push_str(&format!(
        "; revised {revised}; refused bar {}, mapped room {}, device room {}, system room {}, not openable {}",
        refused[0], refused[1], refused[2], refused[3], refused[4]
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(mapped: bool, mapped_room: u64, device_room: u64, system_room: u64) -> Host {
        Host { mapped_vram: mapped, mapped_room, device_room, system_room }
    }

    fn profile() -> Profile {
        Profile::default()
    }

    #[test]
    fn memory_the_gpu_never_touched_is_direct_when_it_can_be_opened() {
        let p = Profile { openable: true, ..profile() };
        let choice = decide(1 << 20, &p, &host(true, 1 << 30, 1 << 30, 1 << 30));
        assert_eq!(choice.place, Placement::Direct);
        assert!(!choice.observed);
    }

    #[test]
    fn memory_the_gpu_never_touched_and_cannot_be_opened_is_a_system_copy() {
        let choice = decide(1 << 20, &profile(), &host(false, 0, 0, 1 << 30));
        assert_eq!(choice.place, Placement::System);
    }

    #[test]
    fn write_combined_memory_is_mapped_when_the_host_has_a_bar() {
        let p = Profile { write_combined: true, gpu_reads: 4, ..profile() };
        let choice = decide(1 << 20, &p, &host(true, 1 << 30, 1 << 30, 1 << 30));
        assert_eq!(choice.place, Placement::Mapped);
    }

    #[test]
    fn write_combined_memory_without_a_bar_is_a_system_copy() {
        let p = Profile { write_combined: true, gpu_reads: 4, ..profile() };
        let choice = decide(1 << 20, &p, &host(false, 0, 1 << 30, 1 << 30));
        assert_eq!(choice.place, Placement::System);
        assert!(choice.refused.no_bar);
    }

    #[test]
    fn write_combined_memory_with_its_card_room_short_is_a_system_copy() {
        let p = Profile { write_combined: true, gpu_reads: 4, ..profile() };
        let choice = decide(1 << 20, &p, &host(true, 1 << 10, 1 << 30, 1 << 30));
        assert_eq!(choice.place, Placement::System);
        assert!(choice.refused.mapped_room);
    }

    #[test]
    fn what_shaders_write_goes_to_the_device_class_while_the_card_has_room() {
        let p = Profile { gpu_written: true, ..profile() };
        let choice = decide(1 << 20, &p, &host(true, 1 << 30, 1 << 30, 1 << 30));
        assert_eq!(choice.place, Placement::Device);
    }

    #[test]
    fn what_shaders_write_is_mapped_when_only_the_bar_has_room() {
        let p = Profile { gpu_written: true, ..profile() };
        let choice = decide(1 << 20, &p, &host(true, 1 << 30, 0, 1 << 30));
        assert_eq!(choice.place, Placement::Mapped);
        assert!(choice.refused.device_room);
    }

    #[test]
    fn what_shaders_write_falls_to_system_when_the_card_has_no_room() {
        let p = Profile { gpu_written: true, ..profile() };
        let choice = decide(1 << 20, &p, &host(true, 0, 0, 1 << 30));
        assert_eq!(choice.place, Placement::System);
    }

    #[test]
    fn what_shaders_write_falls_to_direct_when_system_memory_is_short_and_it_can_be_opened() {
        let p = Profile { gpu_written: true, openable: true, ..profile() };
        let choice = decide(1 << 20, &p, &host(true, 0, 0, 0));
        assert_eq!(choice.place, Placement::Direct);
    }

    #[test]
    fn read_hot_memory_is_mapped_when_the_host_has_a_bar() {
        let p = Profile { gpu_reads: 8, ..profile() };
        let choice = decide(1 << 20, &p, &host(true, 1 << 30, 1 << 30, 1 << 30));
        assert_eq!(choice.place, Placement::Mapped);
        assert!(choice.observed);
    }

    #[test]
    fn read_hot_memory_without_a_bar_is_a_device_copy() {
        let p = Profile { gpu_reads: 8, ..profile() };
        let choice = decide(1 << 20, &p, &host(false, 0, 1 << 30, 1 << 30));
        assert_eq!(choice.place, Placement::Device);
    }

    #[test]
    fn read_hot_memory_with_no_card_room_is_a_system_copy() {
        let p = Profile { gpu_reads: 8, ..profile() };
        let choice = decide(1 << 20, &p, &host(true, 0, 0, 1 << 30));
        assert_eq!(choice.place, Placement::System);
    }

    #[test]
    fn read_hot_memory_with_nowhere_to_live_and_openable_is_direct() {
        let p = Profile { gpu_reads: 8, openable: true, ..profile() };
        let choice = decide(1 << 20, &p, &host(true, 0, 0, 0));
        assert_eq!(choice.place, Placement::Direct);
    }

    #[test]
    fn memory_the_title_writes_and_the_gpu_reads_once_is_mapped_when_the_card_has_room() {
        let p = Profile { gpu_reads: 1, cpu_writes: 4, ..profile() };
        let choice = decide(1 << 20, &p, &host(true, 1 << 30, 1 << 30, 1 << 30));
        assert_eq!(choice.place, Placement::Mapped);
    }

    #[test]
    fn gpu_optimal_memory_is_preferred_on_the_card() {
        let p = Profile { gpu_optimal: true, gpu_reads: 1, ..profile() };
        let choice = decide(1 << 20, &p, &host(true, 1 << 30, 1 << 30, 1 << 30));
        assert_eq!(choice.place, Placement::Mapped);
    }

    #[test]
    fn a_copy_with_nowhere_to_live_is_system_anyway() {
        let p = Profile { gpu_reads: 8, ..profile() };
        let choice = decide(1 << 20, &p, &host(true, 0, 0, 0));
        assert_eq!(choice.place, Placement::System);
        assert!(choice.refused.system_room);
    }

    #[test]
    fn a_decision_is_revisited_only_after_a_minimum_residency_and_enough_freed_room() {
        assert!(!reconsider(FRAMES_BEFORE_RECONSIDER - 1, 1 << 30, 1 << 20));
        assert!(!reconsider(FRAMES_BEFORE_RECONSIDER, 1 << 10, 1 << 20));
        assert!(reconsider(FRAMES_BEFORE_RECONSIDER, 1 << 20, 1 << 20));
        assert!(reconsider(FRAMES_BEFORE_RECONSIDER, 0, 1 << 20));
    }

    #[test]
    fn the_ledger_counts_decisions_placed_copies_revisions_and_refusals() {
        let p = Profile { gpu_written: true, ..profile() };
        let choice = decide(1 << 20, &p, &host(true, 0, 0, 1 << 30));
        decided(choice, 1 << 20);
        placed(Placement::System, 1 << 20);
        revised();
        let (by_choice, live, revised, refused) = counts();
        assert_eq!(by_choice[Placement::System.index()], [1, 1 << 20]);
        assert_eq!(live[Placement::System.index()], [1, 1 << 20]);
        assert_eq!(revised, 1);
        // The host had a BAR, no room in either card class, room in system memory, and the copy's
        // backing could not be opened.
        assert_eq!(refused[0], 0);
        assert_eq!(refused[1], 1);
        assert_eq!(refused[2], 1);
        assert_eq!(refused[3], 0);
        assert_eq!(refused[4], 1);
        let_go(Placement::System, 1 << 20);
        let (_, live, _, _) = counts();
        assert_eq!(live[Placement::System.index()], [0, 0]);
        let text = line();
        assert!(text.contains("system"));
        assert!(text.contains("revised"));
    }
}
