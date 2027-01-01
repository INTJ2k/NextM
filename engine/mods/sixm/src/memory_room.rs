//! How much memory this computer can still spare, read at run time: the limit for what grows
//! with content (area resources' files, pictures, collision), in place of fixed byte caps.
//!
//! The room is what an allocation can still get: the larger of the physical memory free now and
//! the commit the system can still grant (physical plus page file; the game itself can take most
//! of the physical memory while the system still has plenty to give), less a [`reserve`] the
//! game, the driver and everything else keep. Where nothing can be read, or nothing a computer
//! could give (a layer in between answering for its own pretend machine), [`FALLBACK`] is the room.
//! What was read is said once in the log ([`note`]).

/// What stays free whatever content wants: a sixteenth of the computer's memory, from 512 MiB to
/// 2 GiB.
pub fn reserve(total: u64) -> u64 {
    (total / 16).clamp(512 << 20, 2 << 30)
}

/// The room content gets when the computer's free memory can't be read: enough for the areas
/// around a player, small next to any computer that runs the game.
pub const FALLBACK: u64 = 2 << 30;

/// Less memory in all than this is no reading of a computer that runs the game.
const LEAST_TOTAL: u64 = 1 << 30;

/// One reading of this computer's memory, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    /// Physical memory free now (standby included) and in all.
    pub free: u64,
    pub total: u64,
    /// Commit the system can still grant, and its limit (0, 0: not read).
    pub commit_free: u64,
    pub commit_limit: u64,
}

impl Reading {
    /// Whether it can be a computer's: some memory in all, some free, no more free than all.
    fn plausible(&self) -> bool {
        self.total >= LEAST_TOTAL && self.free > 0 && self.free <= self.total
    }

    /// What an allocation can still get.
    fn available(&self) -> u64 {
        let commit = if self.commit_limit >= self.commit_free { self.commit_free } else { 0 };
        self.free.max(commit)
    }
}

/// This computer's memory now (`None`: unknown on this system).
///
/// On Windows from the system's performance counters and its memory status, the larger free of
/// the two: a game layer may answer one of them for its own machine, never the counters too.
pub fn now() -> Option<Reading> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::{K32GetPerformanceInfo, PERFORMANCE_INFORMATION};
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut p: PERFORMANCE_INFORMATION = unsafe { std::mem::zeroed() };
        p.cb = std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32;
        // SAFETY: a zeroed struct with its size set, written by the call alone.
        let counters = (unsafe { K32GetPerformanceInfo(&mut p, p.cb) } != 0).then(|| {
            let page = p.PageSize as u64;
            Reading {
                free: p.PhysicalAvailable as u64 * page,
                total: p.PhysicalTotal as u64 * page,
                commit_free: (p.CommitLimit as u64).saturating_sub(p.CommitTotal as u64) * page,
                commit_limit: p.CommitLimit as u64 * page,
            }
        });
        let mut s: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        s.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        // SAFETY: as above.
        let status = (unsafe { GlobalMemoryStatusEx(&mut s) } != 0).then_some(Reading {
            free: s.ullAvailPhys,
            total: s.ullTotalPhys,
            commit_free: s.ullAvailPageFile,
            commit_limit: s.ullTotalPageFile,
        });
        match (counters.filter(Reading::plausible), status.filter(Reading::plausible)) {
            (Some(a), Some(b)) => Some(if b.available() > a.available() { b } else { a }),
            (a, b) => a.or(b),
        }
    }
    #[cfg(target_os = "linux")]
    {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        let field = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)?.trim().strip_suffix("kB")?.trim().parse::<u64>().ok());
        let (limit, committed) = (field("CommitLimit:").unwrap_or(0) << 10, field("Committed_AS:").unwrap_or(0) << 10);
        Some(Reading {
            free: field("MemAvailable:")? << 10,
            total: field("MemTotal:")? << 10,
            commit_free: limit.saturating_sub(committed),
            commit_limit: limit,
        })
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

/// Bytes content may still take, from a reading; [`FALLBACK`] where nothing (or nothing a
/// computer could have) was read. Never `None`, and never zero for want of a reading.
pub fn spare_of(reading: Option<Reading>) -> Option<u64> {
    Some(match reading.filter(Reading::plausible) {
        Some(r) => r.available().saturating_sub(reserve(r.total)),
        None => FALLBACK,
    })
}

static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Bytes content may still take now.
pub fn spare() -> Option<u64> {
    spare_of(now())
}

/// The log line for a reading: the raw numbers, the reserve and the room.
pub fn describe(reading: Option<Reading>) -> String {
    const M: u64 = 1 << 20;
    let room = spare_of(reading).unwrap_or(0) / M;
    match reading {
        Some(r) if r.plausible() => format!(
            "memory: {} MiB free of {} MiB, commit {} MiB free of {} MiB, {} MiB kept back: {} MiB of room for content",
            r.free / M, r.total / M, r.commit_free / M, r.commit_limit / M, reserve(r.total) / M, room),
        Some(r) => format!("memory: read {r:?}, which no computer gives; content gets {room} MiB of room"),
        None => format!("memory: this computer's free memory can't be read here; content gets {room} MiB of room"),
    }
}

/// Once a run: what was read, for the log.
pub fn note() -> Option<String> {
    (!SAID.swap(true, std::sync::atomic::Ordering::Relaxed)).then(|| describe(now()))
}

/// Whether `charge` more bytes fit now.
pub fn fits(charge: u64) -> bool {
    spare().is_none_or(|s| charge <= s)
}

#[cfg(test)]
mod tests {
    use super::*;
    const G: u64 = 1 << 30;

    fn phys(free: u64, total: u64) -> Option<Reading> {
        Some(Reading { free, total, ..Reading::default() })
    }

    #[test]
    fn a_sixteenth_kept_back_within_half_a_gibibyte_and_two() {
        assert_eq!(reserve(4 * G), G / 2);
        assert_eq!(reserve(16 * G), G);
        assert_eq!(reserve(64 * G), 2 * G);
        assert_eq!(spare_of(phys(5 * G, 8 * G)), Some(5 * G - G / 2));
        assert_eq!(spare_of(phys(G / 4, 8 * G)), Some(0), "short: nothing more");
    }

    #[test]
    fn a_game_holding_most_of_the_memory_still_leaves_the_commit_room() {
        // 32 GiB, the game holding all but 2.5 GiB of it, 80 GiB of commit with 30 GiB left.
        // The old sum (physical free less a tenth) gave nothing.
        let r = Reading { free: 5 * G / 2, total: 32 * G, commit_free: 30 * G, commit_limit: 80 * G };
        assert_eq!(spare_of(Some(r)), Some(28 * G));
        // Physical alone, the game taking much: still what is free past the reserve.
        assert_eq!(spare_of(phys(5 * G / 2, 32 * G)), Some(G / 2));
        // A commit field that reads wrong is left out.
        let wrong = Reading { commit_free: 90 * G, commit_limit: 10 * G, ..r };
        assert_eq!(spare_of(Some(wrong)), Some(G / 2));
    }

    #[test]
    fn a_room_that_cant_be_read_is_never_zero() {
        assert_eq!(spare_of(None), Some(FALLBACK), "unknown");
        assert_eq!(spare_of(phys(0, 16 * G)), Some(FALLBACK), "nothing free: a pretend machine answered");
        assert_eq!(spare_of(phys(0, 0)), Some(FALLBACK), "nothing at all");
        assert_eq!(spare_of(phys(4 * G, 2 * G)), Some(FALLBACK), "more free than there is");
        assert_eq!(spare_of(phys(1 << 20, 512 << 20)), Some(FALLBACK), "smaller than any computer that runs the game");
        assert!(describe(None).contains("can't be read"));
        assert!(describe(phys(0, 0)).contains("no computer gives"));
        assert!(describe(phys(5 * G, 8 * G)).contains("5120 MiB free of 8192 MiB"));
    }

    #[test]
    fn this_system_reads_and_has_room() {
        // The real reading of the machine the tests run on, printed (cargo test -- --nocapture).
        let r = now();
        println!("{}", describe(r));
        if let Some(r) = r {
            assert!(r.plausible(), "{r:?}");
        }
        assert!(spare().is_some_and(|s| s > 0), "{r:?}");
    }
}
