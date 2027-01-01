//! Heat: the police search that stays once the wanted stars are gone (the
//! red heat stars, and the icons for what police know of you). No native
//! ends it, and the title calls none when it ends by itself: it lives in
//! police records in memory, each with its heat tier's hash at +0xD0 and
//! the tag 0x6B1418B5 after it. A tier of 0 in every record ends it, and the
//! title says "Heat cleared".
//!
//! Records, tiers and the clear: Kerosene's research on the supported image,
//! https://kerosene.gg/research/player/heat/ (facts only; no code taken).
//! What else a record holds was read in our own game (2026-12-17, VODKA,
//! tier 2 after a two-star chase; the record is in the tests): two small
//! counts at its head and another two just before the tier, where the crime
//! was at tier + 0x30 (x, y, z) and the search's radius at tier + 0x40
//! (180.0 there; Kerosene saw 400.0 elsewhere). Each record was there twice.
//! Records are found by walking the title's private read-write memory,
//! which takes seconds, so the search runs on a thread of its own. It only
//! reads, and hands what it found to the game thread: there, right after the
//! title's scripts ran, each record is read again whole and checked, and its
//! tier set to 0 only if it is still a record with heat and the same tier.
//! The check and the write are in the same tick, with nothing of ours in
//! between. Every read and write goes through ReadProcessMemory and
//! WriteProcessMemory on ourselves, so an address no longer there fails a
//! call rather than the game. A clear belongs to the character that asked,
//! in free roam, and for `/neverwanted` to the hold that asked: a find for
//! another character, out of free roam, or from a hold since ended is
//! dropped. `cancel` (the god resource stopped, the connection ended, the
//! character died) drops a search under way and anything it found.
//!
//! The write is off for now (`WRITE`): a record found by its shape is not
//! proven live or ours. Memory the title frees mostly stays mapped with its
//! old bytes, so a freed record still looks like one, and nothing in it says
//! whose it is. The search still runs for `/clearwanted` and logs what it
//! finds, writing nothing, until a record can be reached from the local
//! player's own wanted data instead.

use larp_mod_api::Guid;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The tiers' hashes, 1 to 6.
const TIERS: [u32; 6] = [
    0xDCE6_E966,
    0xB846_A9F9,
    0x7989_9614,
    0x622E_EB4E,
    0x5D81_EFFB,
    0x9326_A70C,
];
/// What follows a record's tier.
const TAG: u32 = 0x6B14_18B5;
const TIER_AT: usize = 0xD0;
const WHERE_AT: usize = TIER_AT + 0x30;
const RADIUS_AT: usize = TIER_AT + 0x40;
const RECORD: usize = TIER_AT + 0x50;
/// Records sit below this.
const LIMIT: usize = 8 << 30;
/// More would be something else.
const MOST: usize = 32;
const CHUNK: usize = 1 << 20;
/// The stars are held at 0 this long first, so a chase still running
/// doesn't start a new search after the clear.
const AFTER: Duration = Duration::from_millis(1500);
/// Found records older than this are not written: the game thread takes
/// them on its next tick, so older means the game was held up meanwhile.
const FRESH: Duration = Duration::from_secs(1);
/// Off until a record's lifetime and owner are proven (see the top).
const WRITE: bool = false;

const MEM_COMMIT: u32 = 0x1000;
const MEM_PRIVATE: u32 = 0x2_0000;
const PAGE_READWRITE: u32 = 0x04;

#[repr(C)]
struct Region {
    base: usize,
    allocation: usize,
    allocation_protect: u32,
    partition: u16,
    size: usize,
    state: u32,
    protect: u32,
    kind: u32,
}

#[cfg_attr(windows, link(name = "kernel32"))]
unsafe extern "win64" {
    fn VirtualQuery(at: *const u8, info: *mut Region, size: usize) -> usize;
    fn WriteProcessMemory(
        process: isize,
        at: *mut u8,
        from: *const u8,
        size: usize,
        put: *mut usize,
    ) -> i32;
}

static STOP: AtomicBool = AtomicBool::new(false);
/// Which ask a search belongs to: `cancel` moves it on, and a search or its
/// finds from before are dropped.
static ASKED: AtomicU64 = AtomicU64::new(0);
/// Which never-wanted hold a search belongs to: moves on when one ends.
static HOLD: AtomicU64 = AtomicU64::new(0);
/// The search under way, and who it is for.
static WORKER: Mutex<Option<(Ask, JoinHandle<()>)>> = Mutex::new(None);
/// What a search found, for the game thread to check and write.
static FOUND: Mutex<Option<Found>> = Mutex::new(None);

/// Who a clear is for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ask {
    asked: u64,
    /// The character that asked.
    player: Guid,
    /// For `/neverwanted`, the hold that asked.
    hold: Option<u64>,
}

impl Ask {
    /// Why a find for this ask is no longer wanted, if it isn't: `player` is
    /// our character now, if we are in free roam.
    fn gone(&self, asked: u64, hold: u64, player: Option<Guid>) -> Option<&'static str> {
        if self.asked != asked {
            Some("cancelled")
        } else if self.hold.is_some_and(|h| h != hold) {
            Some("never wanted ended")
        } else if player != Some(self.player) {
            Some("not the character that asked, or not in free roam")
        } else {
            None
        }
    }
}

struct Found {
    ask: Ask,
    at: Instant,
    /// Where each record starts.
    records: Vec<usize>,
    took: Duration,
}

/// Starts a clear for `player`, our character in free roam, unless one for
/// the same ask is still running. `never`: asked by a `/neverwanted` hold.
pub(crate) fn clear(player: Guid, never: bool) {
    // With the write off, only `/clearwanted` searches, to log what it finds:
    // a hold would walk the memory every few seconds for nothing.
    if !WRITE && never {
        return;
    }
    let ask = Ask {
        asked: ASKED.load(Ordering::Acquire),
        player,
        hold: never.then(|| HOLD.load(Ordering::Acquire)),
    };
    let mut worker = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((of, w)) = worker.as_ref()
        && !w.is_finished()
    {
        if *of == ask {
            return;
        }
        // Someone else's: it ends, so the join below doesn't wait for its walk.
        if of.asked == ask.asked {
            cancel();
        }
    }
    let ask = Ask {
        asked: ASKED.load(Ordering::Acquire),
        ..ask
    };
    // One of an ask cancelled sees that within a chunk's read and ends.
    if let Some((_, done)) = worker.take() {
        let _ = done.join();
    }
    STOP.store(false, Ordering::Release);
    *worker = std::thread::Builder::new()
        .name("sixm-heat".into())
        .spawn(move || {
            let from = Instant::now();
            while from.elapsed() < AFTER {
                if !wanted(&ask) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let walk = Instant::now();
            let records = find_records(|| wanted(&ask));
            if !wanted(&ask) {
                return;
            }
            *FOUND.lock().unwrap_or_else(|e| e.into_inner()) = Some(Found {
                ask,
                at: Instant::now(),
                records,
                took: walk.elapsed(),
            });
        })
        .ok()
        .map(|w| (ask, w));
}

/// Whether a search for `ask` is still wanted, as far as another thread can
/// tell: the game thread checks the character too.
fn wanted(ask: &Ask) -> bool {
    !STOP.load(Ordering::Acquire)
        && ask.asked == ASKED.load(Ordering::Acquire)
        && ask.hold.is_none_or(|h| h == HOLD.load(Ordering::Acquire))
}

/// What asked is gone (the god resource stopped, the connection ended, the
/// character died): a search under way ends, and nothing it found is written.
pub(crate) fn cancel() {
    ASKED.fetch_add(1, Ordering::AcqRel);
    FOUND.lock().unwrap_or_else(|e| e.into_inner()).take();
}

/// `/neverwanted` is off: what its hold asked for is dropped, a clear
/// from `/clearwanted` is kept.
pub(crate) fn never_ended() {
    HOLD.fetch_add(1, Ordering::AcqRel);
}

/// On the game thread, each tick: checks what the last search found again,
/// sets its tier to 0 if `WRITE`, and logs it. `player` is our character, if
/// we are in free roam; only called when there is something to check.
pub(crate) fn tick(m: &larp_mod_api::Mod, player: impl FnOnce() -> Option<Guid>) {
    let Some(found) = FOUND.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        return;
    };
    let asked = ASKED.load(Ordering::Acquire);
    let hold = HOLD.load(Ordering::Acquire);
    if let Some(why) = found.ask.gone(asked, hold, player()) {
        m.log(&format!("heat: clear dropped ({why}), nothing written"));
        return;
    }
    if found.at.elapsed() > FRESH {
        m.log(&format!(
            "heat: {} record(s) found {} ms ago, too old: nothing written",
            found.records.len(),
            found.at.elapsed().as_millis()
        ));
        return;
    }
    let (still, cleared) = clear_found(&found.records, WRITE);
    let did = if WRITE {
        format!("{cleared} set to 0")
    } else {
        "writing is off, nothing written".to_owned()
    };
    m.log(&format!(
        "heat: {} police record(s) with heat found in {} ms, {still} still there, {did}",
        found.records.len(),
        found.took.as_millis()
    ));
}

/// Ends a clear under way, before the DLL goes.
pub fn stop() {
    STOP.store(true, Ordering::Release);
    if let Some((_, w)) = WORKER.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = w.join();
    }
    FOUND.lock().unwrap_or_else(|e| e.into_inner()).take();
}

fn query(at: usize) -> Option<Region> {
    // SAFETY: an all-zero Region is a value; the call only fills it.
    let mut r: Region = unsafe { std::mem::zeroed() };
    // SAFETY: VirtualQuery reads no memory at `at`.
    let n = unsafe { VirtualQuery(at as *const u8, &raw mut r, size_of::<Region>()) };
    (n != 0).then_some(r)
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn f32_at(b: &[u8], at: usize) -> f32 {
    f32::from_bits(u32_at(b, at))
}

/// Whether `record` (its bytes from the start) is a police record with heat.
fn is_record(record: &[u8]) -> bool {
    if record.len() < RECORD
        || !TIERS.contains(&u32_at(record, TIER_AT))
        || u32_at(record, TIER_AT + 4) != TAG
    {
        return false;
    }
    let small = |at: usize, most: u32| u32_at(record, at) <= most;
    let (x, y, z) = (
        f32_at(record, WHERE_AT),
        f32_at(record, WHERE_AT + 4),
        f32_at(record, WHERE_AT + 8),
    );
    let radius = f32_at(record, RADIUS_AT);
    (1..=16).contains(&u32_at(record, 0))
        && small(4, 16)
        && small(TIER_AT - 0x10, 64)
        && small(TIER_AT - 0xC, 64)
        && [x, y, z].iter().all(|v| v.is_finite())
        && x.abs() <= 50_000.0
        && y.abs() <= 50_000.0
        && z.abs() <= 10_000.0
        && radius.is_finite()
        && radius > 0.0
        && radius <= 10_000.0
}

/// Where in `chunk` a record's tier may be: a tier hash with the tag after it.
fn tiers_in(chunk: &[u8]) -> impl Iterator<Item = usize> + '_ {
    (0..chunk.len().saturating_sub(7))
        .step_by(4)
        .filter(|&o| u32_at(chunk, o + 4) == TAG && TIERS.contains(&u32_at(chunk, o)))
}

/// Where every police record with heat starts; reads only. Ends early when
/// `go` turns false.
fn find_records(go: impl Fn() -> bool) -> Vec<usize> {
    let mut found = Vec::new();
    let mut chunk = vec![0u8; CHUNK + 4];
    let mut record = [0u8; RECORD];
    let mut at = 0x1_0000;
    while at < LIMIT && found.len() < MOST {
        if !go() {
            break;
        }
        let Some(r) = query(at) else { break };
        let Some(next) = r.base.checked_add(r.size) else {
            break;
        };
        if r.state == MEM_COMMIT && r.kind == MEM_PRIVATE && r.protect == PAGE_READWRITE {
            let mut from = r.base;
            while from < next && found.len() < MOST && go() {
                // 4 bytes back, so a tier just before the chunk is seen with its tag.
                let start = from.saturating_sub(4).max(r.base);
                let len = (next - start).min(chunk.len());
                if crate::pool::copy(start, &mut chunk[..len]) {
                    for o in tiers_in(&chunk[..len]) {
                        let Some(base) = (start + o).checked_sub(TIER_AT) else {
                            continue;
                        };
                        if !crate::pool::copy(base, &mut record) || !is_record(&record) {
                            continue;
                        }
                        found.push(base);
                        if found.len() >= MOST {
                            break;
                        }
                    }
                }
                from = start + len;
                if len < 8 {
                    break;
                }
            }
        }
        at = next;
    }
    found
}

/// Sets to 0 the tier of each record found that is still a record with heat,
/// if `write`: (still there, cleared).
fn clear_found(records: &[usize], write: bool) -> (usize, usize) {
    let (mut still, mut cleared) = (0, 0);
    let mut record = [0u8; RECORD];
    for &base in records {
        if !crate::pool::copy(base, &mut record) || !is_record(&record) {
            continue;
        }
        still += 1;
        if write && set_tier(base + TIER_AT, u32_at(&record, TIER_AT)) {
            cleared += 1;
        }
    }
    (still, cleared)
}

/// Writes 0 over `was` at `at`, if it is still there.
fn set_tier(at: usize, was: u32) -> bool {
    let mut now = [0u8; 4];
    if !crate::pool::copy(at, &mut now) || u32::from_le_bytes(now) != was {
        return false;
    }
    let zero = 0u32.to_le_bytes();
    let mut put = 0;
    // SAFETY: to ourselves (-1), where an address no longer there fails the call.
    unsafe { WriteProcessMemory(-1, at as *mut u8, zero.as_ptr(), 4, &mut put) != 0 && put == 4 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A record as it was in the game: from its head to past the radius.
    fn seen() -> Vec<u8> {
        const ROWS: &[&str] = &[
            "02000000 01000000 10f9f135 01000000",
            "a381b0e5 00000000 09ce1364 901ce244",
            "f7e595a6 901ce244 00000000 00000000",
            "9f2db949 00000000 02bc5dae 97fad518",
            "01000101 3b083d53 c9015a87 00000000",
            "00000000 4cea9039 f2b40343 ecd5a2da",
            "8cbf6e45 00000000 694f0300 01000100",
            "00000000 00000000 17000000 00000000",
            "00000000 00000000 00000000 ffff0100",
            "10000000 664cf5db 24080000 664cf5db",
            "00000000 00000000 06000000 f87f0000",
            "2008ab9d 03000000 01000000 00000000",
            "09000000 08000000 60c0cd3c 01000000",
            "f9a946b8 b518146b ac375389 f2ff9238",
            "01000000 03000000 8a69bb5d 00000000",
            "1557bb5d 75120000 b6030000 00000000",
            "4b75adc3 69759344 1cb76940 00000000",
            "00003443 05000000 ab15bdf3 dabaa0a2",
        ];
        let hex: String = ROWS.concat().split_whitespace().collect();
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect()
    }

    fn put(r: &mut [u8], at: usize, v: u32) {
        r[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    #[test]
    fn the_record_seen_in_the_game_is_one() {
        let r = seen();
        assert_eq!(r.len(), RECORD);
        assert_eq!(u32_at(&r, TIER_AT), TIERS[1], "tier 2");
        assert_eq!(f32_at(&r, RADIUS_AT), 180.0);
        assert!(is_record(&r));
    }

    #[test]
    fn anything_else_is_not() {
        let changed = |at: usize, v: u32| {
            let mut r = seen();
            put(&mut r, at, v);
            is_record(&r)
        };
        assert!(!changed(TIER_AT, 0), "no heat: nothing to clear");
        assert!(!changed(TIER_AT, 0x1234_5678));
        assert!(!changed(TIER_AT + 4, 0));
        assert!(!changed(0, 0), "head");
        assert!(!changed(0, 1000));
        assert!(!changed(TIER_AT - 0x10, 1 << 20));
        assert!(!changed(WHERE_AT, f32::NAN.to_bits()));
        assert!(!changed(WHERE_AT + 4, 1.0e9f32.to_bits()));
        assert!(!changed(RADIUS_AT, 0));
        assert!(!changed(RADIUS_AT, (-5.0f32).to_bits()));
        assert!(!is_record(&seen()[..RECORD - 1]));
    }

    #[test]
    fn tiers_are_found_on_four_byte_steps_only() {
        let mut chunk = vec![0u8; 0x100];
        chunk.extend_from_slice(&seen());
        assert_eq!(tiers_in(&chunk).collect::<Vec<_>>(), [0x100 + TIER_AT]);
        let mut odd = vec![0u8; 2];
        odd.extend_from_slice(&chunk);
        assert_eq!(tiers_in(&odd).count(), 0);
    }

    #[test]
    fn found_records_are_checked_again_before_the_write() {
        let mut r = seen();
        let mut gone = seen();
        put(&mut gone, RADIUS_AT, 0);
        let mut moved = seen();
        put(&mut moved, TIER_AT + 4, 0);
        let at = |b: &mut Vec<u8>| b.as_mut_ptr() as usize;
        let found = [at(&mut r), at(&mut gone), at(&mut moved)];
        assert_eq!(clear_found(&found, false), (1, 0), "write off: counted");
        assert_eq!(u32_at(std::hint::black_box(&r), TIER_AT), TIERS[1]);
        assert_eq!(clear_found(&found, true), (1, 1));
        let (r, gone, moved) = std::hint::black_box((r, gone, moved));
        assert_eq!(u32_at(&r, TIER_AT), 0, "still a record: cleared");
        assert_eq!(
            u32_at(&gone, TIER_AT),
            TIERS[1],
            "not a record now: left alone"
        );
        assert_eq!(u32_at(&moved, TIER_AT), TIERS[1], "tag gone: left alone");
        assert_eq!(clear_found(&found[..1], true), (0, 0), "no heat left");
    }

    #[test]
    fn a_find_is_dropped_once_what_asked_is_gone() {
        let me = Guid { low: 7, high: 0 };
        let clear = Ask {
            asked: 3,
            player: me,
            hold: None,
        };
        let held = Ask {
            hold: Some(5),
            ..clear
        };
        assert_eq!(clear.gone(3, 5, Some(me)), None);
        assert_eq!(held.gone(3, 5, Some(me)), None);
        assert_eq!(clear.gone(4, 5, Some(me)), Some("cancelled"));
        assert_eq!(held.gone(3, 6, Some(me)), Some("never wanted ended"));
        assert_eq!(clear.gone(3, 6, Some(me)), None, "a clear outlives a hold");
        let other = Guid { low: 8, high: 0 };
        assert!(clear.gone(3, 5, Some(other)).is_some(), "another character");
        assert!(clear.gone(3, 5, None).is_some(), "out of free roam");
    }

    #[test]
    fn a_tier_is_set_to_0_only_if_still_there() {
        let mut r = seen();
        let at = r.as_mut_ptr() as usize;
        assert!(set_tier(at + TIER_AT, TIERS[1]));
        assert_eq!(u32_at(std::hint::black_box(&r), TIER_AT), 0);
        assert!(
            !set_tier(at + TIER_AT, TIERS[1]),
            "changed meanwhile: left alone"
        );
    }
}
