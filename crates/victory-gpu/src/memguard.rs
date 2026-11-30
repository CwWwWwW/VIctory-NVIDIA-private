//! The floors the driver's shader compiles are held to, and what a refused
//! compile is told to its maker.
//!
//! It sits beside the pressure switch of `crate::residency`, which it does not
//! replace: that switch limits optional work (texture prefetch, idle upload
//! storage) from the same system figures; this is the admission of one thing
//! that cannot be undone half way, a compile inside the driver.
//!
//! Why: the card's shader compiler runs inside our process and takes
//! gigabytes for a big program. Where it finds no memory it ends the process
//! (`ptxas fatal: Memory allocation failure`), and an allocation that fails
//! in a driver library cannot be caught, so it has to be kept from
//! happening: before the driver is asked to compile, the commit the PC can
//! still promise is looked at (`crate::compilemem`).
//!
//! Commit is the hard limit: when it is exhausted allocations fail for the
//! whole process (`VICTORY_COMMIT_FLOOR_MB`, default 4096: commit that must
//! remain; `0` turns that check off). Free physical memory is not: Windows
//! trims working sets and pages to the pagefile, and the title itself commits
//! some 17 GB, so on a 31 GB PC what is free sits near 3 GB in every run. It
//! is a soft throttle (`VICTORY_MEMORY_FLOOR_MB`, default 1024; `0` off):
//! under it nothing is refused for that alone, compiles are let start one at
//! a time. A floor of 3072 refused 4,182 compiles in one run.
//!
//! shortcut: the figures are the system's, read when asked, with no
//! reservation: two threads that ask together can both be let through. The
//! floors are large against any one compile, which covers that.

use std::sync::atomic::{AtomicU64, Ordering};

const PHYSICAL_FLOOR_MB: u64 = 1024;
const COMMIT_FLOOR_MB: u64 = 4096;

/// What the system says is free.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Figures {
    /// The PC's physical memory.
    pub(crate) physical: u64,
    /// Physical memory available now.
    pub(crate) free_physical: u64,
    /// Commit that can still be promised (the commit limit less the commit).
    pub(crate) free_commit: u64,
}

/// What must remain free after a compile starts (0: not checked).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Floors {
    pub(crate) physical: u64,
    pub(crate) commit: u64,
}

/// The answer for one compile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Allow,
    /// Free physical memory would fall under its (soft) floor: nothing is
    /// refused for that alone ([`Verdict::refuses`]).
    Throttle,
    /// The commit left would fall under its floor.
    Commit,
}

impl Verdict {
    /// Whether the compile is turned down: only for commit.
    pub(crate) fn refuses(self) -> bool {
        self == Verdict::Commit
    }

    fn text(self) -> &'static str {
        match self {
            Verdict::Allow => "allowed",
            Verdict::Throttle => "free physical memory would fall under its soft floor",
            Verdict::Commit => "the commit left would fall under its floor",
        }
    }
}

/// The commit a compile must leave free where no switch says: 4096 MB, but 1024 MB on a host of
/// 20 GB of RAM or less. The title's own pages are some 15 GB there and the layer's copies several
/// more, so a 4 GB reserve is more commit than the PC has left at all: every compile is refused and
/// the title's frames wait their full screen budget on a pipeline that cannot be made (measured: the
/// world sat at 0 fps with 10 s frames). A gigabyte still keeps the driver's compiler from the last
/// few hundred megabytes; the rest of the safety is the driver's own error being handled
/// (`crate::memguard`'s callers) and the machine's pagefile growing under the pressure.
fn default_commit_floor_mb(commit_limit: Option<u64>) -> u64 {
    // A thirty-second of what the PC can promise, kept between 256 MB (nothing smaller is a margin
    // for a driver's compiler) and the 4 GB the layer always kept. A host whose commit is 8 GB needs
    // the floor at 256 MB or no compile ever starts there; a 64 GB one keeps 2 GB, which is still
    // more than any one compile measured in this tree; unknown figures keep the old 4 GB. The
    // environment's VICTORY_COMMIT_FLOOR_MB overrides all of it.
    match commit_limit {
        Some(limit) => (limit / 32).clamp(256 << 20, COMMIT_FLOOR_MB << 20),
        None => COMMIT_FLOOR_MB << 20,
    }
}

/// The floors the switches name; a value that is not a number is the default for this host's size.
pub(crate) fn floors_of(physical_mb: Option<&str>, commit_mb: Option<&str>, commit_limit: Option<u64>) -> Floors {
    let mb = |v: Option<&str>| v.and_then(|v| v.trim().parse::<u64>().ok()).map(|mb| mb << 20);
    Floors {
        physical: mb(physical_mb).unwrap_or(PHYSICAL_FLOOR_MB << 20),
        commit: mb(commit_mb).unwrap_or_else(|| default_commit_floor_mb(commit_limit)),
    }
}

/// Whether `size` more bytes may be taken. Unknown figures (the call failed)
/// let it through: nothing is known to be wrong.
pub(crate) fn decide(size: u64, figures: Option<Figures>, floors: Floors) -> Verdict {
    let Some(f) = figures else {
        return Verdict::Allow;
    };
    if floors.commit > 0 && f.free_commit.saturating_sub(size) < floors.commit {
        return Verdict::Commit;
    }
    if floors.physical > 0 && f.free_physical.saturating_sub(size) < floors.physical {
        return Verdict::Throttle;
    }
    Verdict::Allow
}

/// The system's figures now (`crate::residency`'s own query).
pub(crate) fn figures_now() -> Option<Figures> {
    let m = crate::residency::memory_status()?;
    Some(Figures { physical: m.ullTotalPhys, free_physical: m.ullAvailPhys, free_commit: m.ullAvailPageFile })
}

/// The floors of this run.
pub(crate) fn floors() -> Floors {
    static FLOORS: std::sync::OnceLock<Floors> = std::sync::OnceLock::new();
    *FLOORS.get_or_init(|| {
        let limit = crate::residency::memory_status().map(|m| m.ullTotalPageFile as u64);
        let floors = floors_of(
            std::env::var("VICTORY_MEMORY_FLOOR_MB").ok().as_deref(),
            std::env::var("VICTORY_COMMIT_FLOOR_MB").ok().as_deref(),
            limit,
        );
        tracing::info!(
            physical_mb = floors.physical >> 20,
            commit_mb = floors.commit >> 20,
            "memory guard: a driver compile starts one at a time while free physical memory is under the first floor, and is put off while it would leave commit under the second (VICTORY_MEMORY_FLOOR_MB, VICTORY_COMMIT_FLOOR_MB; 0 turns a check off)"
        );
        floors
    })
}

/// Compiles refused (put off), since the start.
static REFUSED: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// Set when a compile on this thread was refused for the PC's memory
    /// ([`take_deferred`]).
    static DEFERRED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A compile the gate (`crate::compilemem`) did not let start: counted, said
/// in the log (the first, and every power of two after), and told to the
/// pipeline's maker, which makes the pipeline again later.
pub(crate) fn refuse_compile(what: &str, verdict: Verdict, figures: Option<Figures>) {
    let n = REFUSED.fetch_add(1, Ordering::Relaxed) + 1;
    if n == 1 || n.is_power_of_two() {
        tracing::warn!(
            what,
            so_far = n,
            free_physical_mb = figures.map_or(0, |f| f.free_physical >> 20),
            free_commit_mb = figures.map_or(0, |f| f.free_commit >> 20),
            reason = verdict.text(),
            "memory guard: a compile is put off (it is made again later; the process goes on)"
        );
    }
    DEFERRED.set(true);
}

/// Marks this thread's compile put off for the PC's memory where no gate refused it: the host's own
/// call failed with `E_OUTOFMEMORY` (design section 63). The pipeline's maker treats it as a
/// deferral - it is tried again later, not refused for good.
pub(crate) fn defer_compile() {
    DEFERRED.set(true);
}

/// Whether a compile on this thread was refused by the guard since the last
/// call. A pipeline whose compile was refused so is not refused for good: it
/// is made again later (`pipeline::make`).
pub(crate) fn take_deferred() -> bool {
    DEFERRED.replace(false)
}

/// Whether a compile on this thread was refused since [`take_deferred`]
/// (looked at, not taken).
pub(crate) fn deferred() -> bool {
    DEFERRED.get()
}

/// The error a refused compile gives: what the driver itself gives when it
/// finds no memory.
pub(crate) fn refusal() -> windows::core::Error {
    windows::core::Error::from(windows::Win32::Foundation::E_OUTOFMEMORY)
}

#[cfg(test)]
mod tests {
    use super::{Figures, Floors, Verdict, decide, floors_of};

    const MB: u64 = 1 << 20;
    const GB: u64 = 1 << 30;

    fn figures(free_physical: u64, free_commit: u64) -> Option<Figures> {
        Some(Figures { physical: 31 * GB, free_physical, free_commit })
    }

    fn floors() -> Floors {
        floors_of(None, None, None)
    }

    #[test]
    fn the_defaults_are_one_gb_of_memory_and_four_of_commit() {
        assert_eq!(floors(), Floors { physical: GB, commit: 4 * GB });
        assert_eq!(floors_of(Some(" 1024 "), Some("0"), None), Floors { physical: GB, commit: 0 });
        assert_eq!(floors_of(Some("many"), Some(""), None), floors(), "what is not a number is the default");
        assert_eq!(floors_of(None, None, None).commit, 4096 << 20, "unknown commit keeps the old floor");
        assert_eq!(floors_of(None, None, Some(32 << 30)).commit, 1 << 30, "a 32 GB commit keeps a GB");
        assert_eq!(floors_of(None, None, Some(8 << 30)).commit, 256 << 20, "an 8 GB commit keeps its 256 MB");
        assert_eq!(floors_of(None, None, Some(128 << 30)).commit, 4096 << 20, "a large one still keeps no more than 4 GB");
        assert_eq!(floors_of(None, None, Some(4 << 30)).commit, 256 << 20, "and never under 256 MB");
        assert_eq!(floors_of(None, Some("3072"), Some(16 << 30)).commit, 3072 << 20, "the switch still wins");
        assert_eq!(floors_of(None, Some("0"), Some(16 << 30)).commit, 0, "and 0 turns the check off");
    }

    #[test]
    fn plenty_of_room_lets_a_compile_through() {
        assert_eq!(decide(GB, figures(20 * GB, 40 * GB), floors()), Verdict::Allow);
        // Just on the floors: what remains is the floor, which is allowed.
        assert_eq!(decide(GB, figures(2 * GB, 5 * GB), floors()), Verdict::Allow);
    }

    #[test]
    fn free_memory_under_its_floor_throttles_and_refuses_nothing() {
        assert_eq!(decide(0, figures(GB - 1, 40 * GB), floors()), Verdict::Throttle);
        assert_eq!(decide(64 * MB, figures(GB + 63 * MB, 40 * GB), floors()), Verdict::Throttle);
        assert_eq!(decide(64 * MB, figures(GB + 64 * MB, 40 * GB), floors()), Verdict::Allow);
        // More than is free: throttled, not wrapped around, and not refused.
        let v = decide(40 * GB, figures(2 * GB, 400 * GB), floors());
        assert_eq!(v, Verdict::Throttle);
        assert!(!v.refuses());
        // Commit comes first: with both short the answer is the hard one.
        assert_eq!(decide(0, figures(0, 0), floors()), Verdict::Commit);
        assert!(Verdict::Commit.refuses() && !Verdict::Allow.refuses());
    }

    #[test]
    fn commit_under_its_floor_refuses_even_with_free_memory() {
        assert_eq!(decide(0, figures(20 * GB, 4 * GB - 1), floors()), Verdict::Commit);
        assert_eq!(decide(GB, figures(20 * GB, 4 * GB + GB - 1), floors()), Verdict::Commit);
        assert_eq!(decide(GB, figures(20 * GB, 5 * GB), floors()), Verdict::Allow);
    }

    #[test]
    fn a_floor_of_zero_is_not_checked_and_unknown_figures_let_it_through() {
        let off = floors_of(Some("0"), Some("0"), None);
        assert_eq!(decide(40 * GB, figures(0, 0), off), Verdict::Allow);
        assert_eq!(decide(40 * GB, None, floors()), Verdict::Allow);
        let commit_only = floors_of(Some("0"), None, None);
        assert_eq!(decide(0, figures(0, 40 * GB), commit_only), Verdict::Allow);
        assert_eq!(decide(0, figures(40 * GB, 0), commit_only), Verdict::Commit);
    }

    #[test]
    fn a_compile_refused_for_memory_is_told_to_its_maker_once() {
        super::take_deferred();
        assert!(!super::deferred());
        super::refuse_compile("a test", Verdict::Commit, figures(GB, 2 * GB));
        assert!(super::deferred(), "looking does not take it");
        assert!(super::take_deferred(), "refused: told");
        assert!(!super::take_deferred(), "and taken");
    }
}