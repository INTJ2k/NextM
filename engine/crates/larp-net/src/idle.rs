//! Players standing still. A game sends its pose and state ~20 times a second
//! whether anything moved or not (the mod's pose.rs: "the same bones each
//! time, moved or not"). Of a run that says nothing new the server passes on
//! one often enough that the gaps stay within [`MOST_APART`], and drops the
//! rest; the first that differs goes at once.
//!
//! "Nothing new" is against the last one passed on, never the last one seen:
//! a slow turn adds up and goes out once it is a step from what the others
//! have. Of a pose only the playback stamp (the top bit of the first 40
//! rotations) and the datagram's sender and count are left out; a rotation
//! may be one step of the compact codec off (the error compact receivers
//! always take, under 0.3 degrees), a placement one millimetre. The model,
//! rig print, mask, which bones are placed and the clips must be the same to
//! the byte. Of a state only its count and clock are left out: its place
//! within 2 cm, its speeds near nought and all it says the same (what the
//! outbox calls [`said`], model, aim, armour, driver inputs). What a state
//! says changing lets the next pose go too. A pose whose layout is not read
//! for certain always goes.
//!
//! Receivers need no word of this. Gaps of at most [`MOST_APART`] stay inside
//! what a game's pose playback takes (it cuts after 350 ms between arrivals
//! or 300 ms between stamps, and lets a body go after 500 ms), and a game
//! plays states back on the sender's clock, so a still one stays still.
//! What goes as a heartbeat is not thinned again by a player's feed
//! ([`crate::feed`]): it goes to all who get that thing at any rate.
//!
//! Rotations are compared as turns, not as bytes: a pose's codec leaves out
//! a rotation's largest part and names which it was, and where two parts are
//! about as large that name flips between poses of one rotation (of a game's
//! still player, ~3 poses in 4 had such a flip; 2026-12-16).
//!
//! A body is seldom quite still: a game's own idle animation turns many bones
//! a few degrees between two poses (most often 2-8 degrees for the one that
//! turned most, measured on a player standing). So of a player whose state is
//! still, or who sits in a car, at most every other pose goes ([`CALM_APART`]
//! apart at most): one for each ~90 ms instead of each ~45. Busy ones
//! (aiming, shooting, reloading, falling, jumping, climbing, vaulting, in the
//! air, dead), and one with other clips, bones, model or rig, or after what
//! a state says changed, go at once. Gaps that short keep a receiver's
//! playback reserve where it is (pose/playback.rs grows it past 100 ms only
//! for gaps over 78 ms with a pad, and lets a grown one go slowly).
//!
//! Leave out a seated player's movement only while the registered car's
//! own stream supplies it. A private car, a pending seat or a stalled
//! owner needs the player's movement even when its inputs haven't changed.
//!
//! A host can turn it off (`idle_heartbeat = false` in server.toml,
//! [`crate::server::ServerOptions::idle`]): then everything goes, as before.
//!
//! A game whose server said it has it on holds back the same itself
//! ([`Uplink`]), so a still player stops sending what would be dropped.
use std::time::{Duration, Instant};

use crate::outbox::said;
use crate::proto::{PlayerState, flags};

/// The longest gap between two of a still player's poses or states.
pub(crate) const MOST_APART: Duration = Duration::from_millis(250);
const MOST_MS: u32 = 250;
/// Resume sending movement after three missed 50 ms car updates.
const CAR_FRESH: Duration = Duration::from_millis(150);
/// One step of the compact pose codec (15 bits to 10) in a rotation's 15-bit
/// components, and a placement's in millimetres.
const TURN_STEP: u64 = 32;
/// The longest gap between two of a calm player's poses: still, or sitting
/// in a car ([`Idle::calm`]).
const CALM_APART: Duration = Duration::from_millis(100);
const CALM_MS: u32 = 100;
/// What a body does that its watchers should see at full rate.
const BUSY: u16 = flags::AIMING
    | flags::SHOOTING
    | flags::RELOADING
    | flags::DEAD
    | flags::RAGDOLL
    | flags::JUMPING
    | flags::CLIMBING
    | flags::VAULTING
    | flags::IN_AIR;
const PLACE_STEP: i32 = 1;
/// A still state: within this of the place passed on (m), these speeds (m/s)
/// and angles (degrees).
const PLACE_M: f32 = 0.02;
const SPEED: f32 = 0.05;
const ANGLE: f32 = 0.5;

/// What to do with one that came.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Go {
    /// It says something new: on as always.
    Changed,
    /// Nothing new, but the gap would grow too long: on to all who get it.
    Beat,
    /// Nothing new: dropped.
    Hold,
}

/// When the last came and was passed on, by when it came and by the
/// sender's clock (ms) where there is one, and the last step between two.
#[derive(Default)]
struct Clock {
    seen: Option<(Instant, Option<u32>)>,
    step: (Duration, u32),
    passed: Option<(Instant, Option<u32>)>,
}

impl Clock {
    /// Notes one that came at `now`, stamped `stamp`; whether one with
    /// nothing new must go now, as the next would come too late.
    /// `early` (ms): that much sooner.
    fn due(&mut self, now: Instant, stamp: Option<u32>, early: u32) -> bool {
        if let Some((at, old)) = self.seen {
            self.step = (now.saturating_duration_since(at), stamp.zip(old).map_or(0, |(a, b)| a.wrapping_sub(b)));
        }
        self.seen = Some((now, stamp));
        self.over(
            now,
            stamp,
            MOST_APART - Duration::from_millis(early.into()),
            MOST_MS - early,
        )
    }

    /// Whether, of one noted by [`Clock::due`], the next would come more
    /// than `most` (`most_ms` by the stamps) after the last passed on.
    fn over(&self, now: Instant, stamp: Option<u32>, most: Duration, most_ms: u32) -> bool {
        let Some((at, old)) = self.passed else { return true };
        let by_arrival = now.saturating_duration_since(at) + self.step.0 > most;
        // By the stamps too: what the network bunched still came that far apart.
        // A clock that went back, or a step that big, goes as well.
        let by_stamp = stamp.zip(old).is_some_and(|(a, b)| {
            let since = a.wrapping_sub(b);
            since >= 1 << 31 || since.saturating_add(self.step.1.min(1 << 30)) > most_ms
        });
        by_arrival || by_stamp
    }

    fn passed(&mut self, now: Instant, stamp: Option<u32>) {
        self.passed = Some((now, stamp));
    }
}

/// One player's poses and states, on their connection.
#[derive(Default)]
pub(crate) struct Idle {
    /// Turned off by the host: everything goes.
    off: bool,
    /// A heartbeat this much sooner (ms): a game's own ([`Uplink`]).
    early: u32,
    pose: Option<Vec<u8>>,
    pose_clock: Clock,
    state: Option<PlayerState>,
    state_clock: Clock,
    /// What a state says changed: the next pose goes too.
    stirred: bool,
    /// The last state was still, or sat in a car, and nothing busy: at most
    /// every other pose goes.
    calm: bool,
}

impl Idle {
    /// `on`: the host has it on ([`crate::server::ServerOptions::idle`]).
    pub(crate) fn new(on: bool) -> Self {
        Idle { off: !on, ..Default::default() }
    }

    /// Whether the host has it on.
    pub(crate) fn on(&self) -> bool {
        !self.off
    }

    /// A pose datagram as it came (tag, sender, count, `SXR2` pose).
    #[cfg(test)]
    pub(crate) fn pose(&mut self, datagram: &[u8], now: Instant) -> Go {
        self.pose_held(datagram, now).0
    }

    /// [`Idle::pose`], and whether one held was held only as a calm body's
    /// (it showed something new).
    pub(crate) fn pose_held(&mut self, datagram: &[u8], now: Instant) -> (Go, bool) {
        if self.off {
            return (Go::Changed, false);
        }
        let layout = crate::compact_pose::layout(datagram, false);
        let stamp = layout.and_then(|l| stamp(datagram, l));
        let due = self.pose_clock.due(now, stamp, self.early);
        let stirred = std::mem::take(&mut self.stirred);
        let same = !stirred
            && layout.is_some_and(|l| self.pose.as_deref().is_some_and(|last| same_pose(last, datagram, l)));
        let go = match (same, due) {
            // A calm body: every other, unless it starts something.
            (false, _)
                if self.calm
                    && !stirred
                    && !self.pose_clock.over(now, stamp, CALM_APART, CALM_MS)
                    && layout.is_some_and(|l| self.pose.as_deref().is_some_and(|last| same_kind(last, datagram, l))) =>
            {
                return (Go::Hold, true);
            }
            (false, _) => Go::Changed,
            (true, true) => Go::Beat,
            (true, false) => return (Go::Hold, false),
        };
        self.pose = layout.map(|_| datagram.to_vec());
        self.pose_clock.passed(now, stamp);
        (go, false)
    }

    /// A player's state as it will be passed on.
    pub(crate) fn state(&mut self, s: &PlayerState, car_age: Option<Duration>, now: Instant) -> Go {
        if self.off {
            return Go::Changed;
        }
        let due = self.state_clock.due(now, Some(s.time), self.early);
        let seated = s.flags & flags::IN_VEHICLE != 0;
        let calm = s.flags & BUSY == 0 && self.state.as_ref().is_some_and(|last| seated || still(last, s));
        self.calm = calm;
        let go = match &self.state {
            Some(last) if said(last) != said(s) => {
                self.stirred = true;
                self.calm = false;
                Go::Changed
            }
            Some(last) if still(last, s) || (car_fresh(car_age) && sitting_still(last, s)) => {
                if !due {
                    return Go::Hold;
                }
                Go::Beat
            }
            _ => Go::Changed,
        };
        self.state = Some(*s);
        self.state_clock.passed(now, Some(s.time));
        go
    }
}

/// Confirm a sample that passed the idle filter when a stream settles.
/// Refresh on an occasional heartbeat in case the first receipt was late.
#[derive(Default)]
pub(crate) struct Receipts {
    changed: Option<u32>,
    last: Option<Instant>,
}

impl Receipts {
    pub(crate) fn observe(&mut self, go: Go, seq: u32, now: Instant) -> Option<u32> {
        let (seen, limit) = match go {
            Go::Changed => {
                self.changed = Some(seq);
                return None;
            }
            Go::Hold => (self.changed.take()?, CALM_APART),
            Go::Beat => {
                let settled = self.changed.take().is_some();
                (
                    seq,
                    if settled {
                        CALM_APART
                    } else {
                        Duration::from_secs(3)
                    },
                )
            }
        };
        if self
            .last
            .is_some_and(|at| now.saturating_duration_since(at) < limit)
        {
            return None;
        }
        self.last = Some(now);
        Some(seen)
    }
}

/// Keep a short record only while waiting for the server to confirm a
/// change. Use the sender's own timestamp to align the next heartbeat.
#[derive(Default)]
struct Stream {
    pending: std::collections::VecDeque<(u32, Instant, Option<u32>)>,
    repeat: bool,
}

impl Stream {
    fn send(&mut self, seq: u32, go: Go, clock: &Clock) -> bool {
        if go == Go::Changed {
            self.pending.clear();
        }
        if go == Go::Changed || !self.pending.is_empty() {
            if self.pending.len() == 32 {
                self.pending.pop_front();
            }
            let (at, stamp) = clock.seen.expect("uplink clock observed this packet");
            self.pending.push_back((seq, at, stamp));
        }
        let passed = go != Go::Hold;
        let repeat = std::mem::replace(&mut self.repeat, passed);
        passed || repeat || !self.pending.is_empty()
    }

    fn seen(&mut self, seq: u32, clock: &mut Clock) {
        let Some(&(_, at, stamp)) = self.pending.iter().rev().find(|&&(s, _, _)| s == seq) else {
            return;
        };
        if clock
            .seen
            .is_some_and(|(now, _)| now.saturating_duration_since(at) + clock.step.0 > MOST_APART)
        {
            return;
        }
        clock.passed(at, stamp);
        self.pending.clear();
    }
}

/// Only suppress duplicates once the server has seen the latest change.
/// The first repeat after each heartbeat still goes to cover a lost beat.
pub(crate) struct Uplink {
    idle: Idle,
    states: Stream,
    poses: Stream,
}

impl Default for Uplink {
    fn default() -> Self {
        Uplink {
            idle: Idle {
                early: 10,
                ..Idle::default()
            },
            states: Stream::default(),
            poses: Stream::default(),
        }
    }
}

impl Uplink {
    pub(crate) fn seen(&mut self, pose: bool, seq: u32) {
        if pose {
            self.poses.seen(seq, &mut self.idle.pose_clock);
        } else {
            self.states.seen(seq, &mut self.idle.state_clock);
        }
    }

    pub(crate) fn pose(&mut self, datagram: &[u8], now: Instant) -> bool {
        let Some((_, seq, _)) = crate::proto::decode_pose(datagram) else {
            return true;
        };
        let (go, calm) = self.idle.pose_held(datagram, now);
        // The server may sample a changing idle animation at half rate.
        // Never sample it twice or treat the final movement as a duplicate.
        self.poses.send(
            seq,
            if calm { Go::Changed } else { go },
            &self.idle.pose_clock,
        )
    }

    pub(crate) fn state(&mut self, s: &PlayerState, now: Instant) -> bool {
        let go = self.idle.state(s, None, now);
        let seated = s.flags & flags::IN_VEHICLE != 0 || s.vehicle != 0 || s.seat_parent != 0;
        self.states.send(s.seq, go, &self.idle.state_clock) || seated
    }
}

/// The playback stamp in the top bits of the first 40 rotations, if it
/// checks out (the mod's pose/playback.rs).
fn stamp(b: &[u8], (start, _): (usize, usize)) -> Option<u32> {
    let bits = (0..40).try_fold(0u64, |v, i| Some(v | (u64::from(*b.get(start + i * 6 + 5)? >> 7) << i)))?;
    let t = bits as u32;
    let check = t.to_le_bytes().into_iter().fold(0u8, |a, b| a.rotate_left(1) ^ b);
    (bits == u64::from(t) | (u64::from(check ^ 0xd1) << 32)).then_some(t)
}

/// A rotation as the pose codec has it (the mod's pose.rs `pack_quat`): the
/// index of the largest part, left out, then 15 bits for each of the other
/// three; bit 47, the playback stamp's, is not read.
fn turn(q: &[u8]) -> [f64; 4] {
    let mut w = [0; 8];
    w[..6].copy_from_slice(&q[..6]);
    let bits = u64::from_le_bytes(w);
    let big = (bits & 3) as usize;
    let mut r = [0.0; 4];
    let mut sum = 0.0;
    for (k, i) in (0..4).filter(|&i| i != big).enumerate() {
        let v = (((bits >> (2 + 15 * k)) & 32767) as f64 / 16383.0 - 1.0) / std::f64::consts::SQRT_2;
        r[i] = v;
        sum += v * v;
    }
    r[big] = (1.0 - sum).max(0.0).sqrt();
    r
}

/// Whether two coded rotations are within one compact step of each other,
/// as turns: the sine of half the angle between them, against one step's.
fn near_turns(x: &[u8], y: &[u8]) -> bool {
    let (p, q) = (turn(x), turn(y));
    let dot = (0..4).map(|k| p[k] * q[k]).sum::<f64>().abs().min(1.0);
    let step = TURN_STEP as f64 / 16383.0 / std::f64::consts::SQRT_2;
    1.0 - dot * dot <= step * step
}

/// Whether pose datagram `b`, of layout `(start, count)`
/// ([`crate::compact_pose::layout`]), shows what `a` did.
fn same_pose(a: &[u8], b: &[u8], (start, count): (usize, usize)) -> bool {
    // The same header and mask: the same layout up to the placements.
    if a.len() != b.len() || a.get(9..start) != b.get(9..start) {
        return false;
    }
    let end = start + 6 * count;
    let turns = a[start..end].chunks_exact(6).zip(b[start..end].chunks_exact(6)).all(|(x, y)| near_turns(x, y));
    let (x, y) = (&a[end..], &b[end..]);
    if !turns || x.first() != y.first() {
        return false;
    }
    let Some(&places) = x.first() else { return false };
    let n = 1 + 8 * usize::from(places);
    let (Some(px), Some(py)) = (x.get(1..n), y.get(1..n)) else { return false };
    px.chunks_exact(8).zip(py.chunks_exact(8)).all(|(p, q)| {
        let v = |e: &[u8], k: usize| i32::from(i16::from_le_bytes([e[2 + 2 * k], e[3 + 2 * k]]));
        p[..2] == q[..2] && (0..3).all(|k| (v(p, k) - v(q, k)).abs() <= PLACE_STEP)
    }) && x[n..] == y[n..]
}

/// Whether pose datagram `b` moves the bones `a` did, placed the same and
/// with the same clips: of the same model, rig and mask, whatever the turns
/// and how far the placed bones moved.
fn same_kind(a: &[u8], b: &[u8], (start, count): (usize, usize)) -> bool {
    if a.len() != b.len() || a.get(9..start) != b.get(9..start) {
        return false;
    }
    let end = start + 6 * count;
    let (x, y) = (&a[end..], &b[end..]);
    let Some(&places) = x.first() else { return false };
    if y.first() != Some(&places) {
        return false;
    }
    let n = 1 + 8 * usize::from(places);
    let (Some(px), Some(py)) = (x.get(1..n), y.get(1..n)) else { return false };
    px.chunks_exact(8).zip(py.chunks_exact(8)).all(|(p, q)| p[..2] == q[..2]) && x[n..] == y[n..]
}

/// Stop correcting passenger positions as soon as we relay their own movement.
pub(crate) fn car_fresh(age: Option<Duration>) -> bool {
    age.is_some_and(|age| age < CAR_FRESH)
}

/// A state of one sitting in the same car and seat as before, saying the
/// same: its place and speeds are the car's (the car's own state has them).
fn sitting_still(last: &PlayerState, s: &PlayerState) -> bool {
    s.flags & flags::IN_VEHICLE != 0
        && s.flags & BUSY == 0
        && s.vehicle != 0
        && last.vehicle == s.vehicle
        && last.seat == s.seat
        && last.seat_parent == s.seat_parent
        && last.model == s.model
        && last.armour == s.armour
        && last.phone == s.phone
        && last.driver_inputs == s.driver_inputs
}

fn still(last: &PlayerState, s: &PlayerState) -> bool {
    let near = |a: [f32; 3], b: [f32; 3], most: f32| a.iter().zip(b).all(|(x, y)| (x - y).abs() <= most);
    let turn = |a: f32, b: f32| ((a - b + 180.).rem_euclid(360.) - 180.).abs() <= ANGLE;
    s.speed.abs() <= SPEED
        && near(s.velocity, [0.; 3], SPEED)
        && near(last.velocity, [0.; 3], SPEED)
        && near(last.pos, s.pos, PLACE_M)
        && turn(last.heading, s.heading)
        && turn(last.pitch, s.pitch)
        && turn(last.roll, s.roll)
        && near(last.aim, s.aim, PLACE_M)
        // A car's payload moved out of `aim` (crate::drive_by) still counts as it did there.
        && last.vehicle_damage.is_some() == s.vehicle_damage.is_some()
        && near(last.vehicle_damage.unwrap_or_default(), s.vehicle_damage.unwrap_or_default(), PLACE_M)
        && last.model == s.model
        && last.armour == s.armour
        && last.phone == s.phone
        && last.driver_inputs == s.driver_inputs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::encode_pose;

    fn tag(t: u32) -> u64 {
        let check = t.to_le_bytes().into_iter().fold(0u8, |a, b| a.rotate_left(1) ^ b);
        u64::from(t) | (u64::from(check ^ 0xd1) << 32)
    }

    /// A player's pose datagram as a game sends it: 80 of 560 bones,
    /// rotation `i` with first component `turns[i]`, two placements, the
    /// playback stamp `ms`, and a clip when `clip` is some.
    fn pose(ms: u32, seq: u32, turns: &[u64; 80], place: i16, clip: Option<f32>) -> Vec<u8> {
        let mut b = b"SXR2".to_vec();
        b.extend(42u64.to_le_bytes());
        b.extend(560u16.to_le_bytes());
        b.extend(123u32.to_le_bytes());
        b.extend([255u8; 10]);
        b.resize(18 + 70, 0);
        let bits = tag(ms);
        for (i, &x) in turns.iter().enumerate() {
            let mut q = 3 | (x << 2) | (16383u64 << 17) | (16383u64 << 32);
            if i < 40 {
                q |= ((bits >> i) & 1) << 47;
            }
            b.extend_from_slice(&q.to_le_bytes()[..6]);
        }
        b.push(2);
        for i in 0..2u16 {
            b.extend((i * 7).to_le_bytes());
            b.extend(place.to_le_bytes());
            b.extend([0, 0, 20, 0]);
        }
        if let Some(t) = clip {
            b.extend(1u64.to_le_bytes());
            b.extend(t.to_le_bytes());
            b.extend(0.9f32.to_le_bytes());
            b.extend([1, 0x5c, 0x1c]);
        }
        encode_pose(0, seq, &b)
    }

    const STILL: [u64; 80] = [16383; 80];

    /// Poses of one still player every `every` ms (by stamp) for ten
    /// seconds, arriving `late(n)` ms later: the gaps between those that go,
    /// by arrival and by stamp, and how many went.
    fn still_run(every: u32, late: impl Fn(u32) -> u32) -> (u32, u32, usize) {
        let (mut idle, start) = (Idle::default(), Instant::now());
        let (mut gone, mut last): (usize, Option<(u32, u32)>) = (0, None);
        let (mut worst_arrival, mut worst_stamp) = (0, 0);
        for n in 0..10_000 / every {
            let ms = n * every;
            let at = ms + late(n);
            let go = idle.pose(&pose(ms, n, &STILL, 0, None), start + Duration::from_millis(at.into()));
            if go == Go::Hold {
                continue;
            }
            assert_eq!(go, if n == 0 { Go::Changed } else { Go::Beat });
            if let Some((a, s)) = last {
                worst_arrival = worst_arrival.max(at.saturating_sub(a));
                worst_stamp = worst_stamp.max(ms - s);
            }
            last = Some((at, ms));
            gone += 1;
        }
        (worst_arrival, worst_stamp, gone)
    }

    #[test]
    fn a_still_player_goes_four_or_five_times_a_second() {
        // 45 ms apart (a game at 60 frames or more), 66 (at 30), 50, 100:
        // gaps of 225, 198, 250 and 200 ms.
        for (every, least, most) in [(45, 43, 45), (66, 49, 51), (50, 39, 41), (100, 49, 51)] {
            let (arrival, stamp, gone) = still_run(every, |_| 0);
            assert!(arrival <= 250 && stamp <= 250, "{every}: {arrival} {stamp}");
            assert!((least..=most).contains(&gone), "{every}: {gone} in ten seconds");
        }
    }

    #[test]
    fn what_the_network_bunches_still_stays_within_the_receivers_limits() {
        // Held up and let go five at a time: by arrival 0 ms apart, then 225.
        let (arrival, stamp, _) = still_run(45, |n| 4 * 45 - (n % 5) * 45);
        // A receiver's pose playback cuts after 300 ms between stamps or
        // 350 ms between arrivals (pose/playback.rs), and lets go after 500.
        assert!(stamp <= 250, "{stamp}");
        assert!(arrival <= 350, "{arrival}");
        // Jitter of up to 40 ms either way.
        let (arrival, stamp, _) = still_run(45, |n| (n * 7919 % 41) * 2);
        assert!(stamp <= 250 && arrival <= 330, "{arrival} {stamp}");
    }

    #[test]
    fn the_first_movement_goes_at_once() {
        let (mut idle, t) = (Idle::default(), Instant::now());
        let at = |ms: u64| t + Duration::from_millis(ms);
        assert_eq!(idle.pose(&pose(0, 1, &STILL, 0, None), at(0)), Go::Changed);
        assert_eq!(idle.pose(&pose(45, 2, &STILL, 0, None), at(45)), Go::Hold);
        let mut moved = STILL;
        moved[60] += TURN_STEP + 1;
        assert_eq!(idle.pose(&pose(90, 3, &moved, 0, None), at(90)), Go::Changed);
        assert_eq!(idle.pose(&pose(135, 4, &moved, 0, None), at(135)), Go::Hold);
        // A placement two millimetres off, a clip, a clip's time.
        assert_eq!(idle.pose(&pose(180, 5, &moved, 2, None), at(180)), Go::Changed);
        assert_eq!(idle.pose(&pose(225, 6, &moved, 2, Some(0.1)), at(225)), Go::Changed);
        assert_eq!(idle.pose(&pose(270, 7, &moved, 2, Some(0.1)), at(270)), Go::Hold);
        assert_eq!(idle.pose(&pose(315, 8, &moved, 2, Some(0.2)), at(315)), Go::Changed);
        // Another model, rig print or mask.
        for (byte, value) in [(13, 43), (23, 124), (27 + 10, 1)] {
            let mut p = pose(360, 9, &moved, 2, Some(0.2));
            p[byte] = value;
            assert_eq!(idle.pose(&p, at(360)), Go::Changed, "byte {byte}");
            assert_eq!(idle.pose(&pose(405, 10, &moved, 2, Some(0.2)), at(405)), Go::Changed);
        }
    }

    #[test]
    fn a_slow_turn_adds_up_against_what_was_passed_on() {
        let (mut idle, t) = (Idle::default(), Instant::now());
        // A bone turning a fifth of a step each pose: never a step from the
        // last one seen, but it goes once it is one from the last passed on.
        let mut sent = None;
        for n in 0..200u64 {
            let mut turns = STILL;
            turns[5] = 10_000 + n * TURN_STEP / 5;
            let go = idle.pose(&pose(n as u32 * 45, n as u32, &turns, 0, None), t + Duration::from_millis(n * 45));
            if go != Go::Hold {
                sent = Some(turns[5]);
            }
            assert!(turns[5] - sent.unwrap() <= TURN_STEP);
        }
    }

    #[test]
    fn turned_off_everything_goes() {
        let (mut idle, t) = (Idle::new(false), Instant::now());
        for n in 0..20u32 {
            let at = t + Duration::from_millis(u64::from(n) * 45);
            assert_eq!(idle.pose(&pose(n * 45, n, &STILL, 0, None), at), Go::Changed);
            assert_eq!(idle.state(&state(n * 45), None, at), Go::Changed);
        }
        let mut idle = Idle::new(true);
        assert_eq!(idle.state(&state(0), None, t), Go::Changed);
        assert_eq!(idle.state(&state(45), None, t + Duration::from_millis(45)), Go::Hold);
    }

    #[test]
    fn a_layout_not_read_for_certain_always_goes() {
        let (mut idle, t) = (Idle::default(), Instant::now());
        // Fewer than 40 bones in play, and no SXR2 at all.
        let mut few = pose(0, 1, &STILL, 0, None);
        few[27..37].fill(0);
        let other = encode_pose(0, 1, b"SXR1 something else");
        for n in 0..10 {
            assert_eq!(idle.pose(&few, t + Duration::from_millis(n)), Go::Changed);
            assert_eq!(idle.pose(&other, t + Duration::from_millis(n)), Go::Changed);
        }
    }

    fn state(ms: u32) -> PlayerState {
        PlayerState { seq: ms, time: ms, pos: [10., 20., 30.], heading: 90., health: 200, model: 7, ..Default::default() }
    }

    #[test]
    fn a_still_player_goes_down_and_gets_up_without_waiting_for_a_heartbeat() {
        let (mut idle, t) = (Idle::default(), Instant::now());
        for (ms, down, expected) in [
            (0, false, Go::Changed),
            (50, true, Go::Changed),
            (100, true, Go::Hold),
            (150, false, Go::Changed),
            (200, false, Go::Hold),
        ] {
            let s = PlayerState { down, ..state(ms) };
            let at = t + Duration::from_millis(ms.into());
            assert_eq!(idle.state(&s, None, at), expected, "at {ms} ms");
        }
    }

    #[test]
    fn a_still_state_goes_four_or_five_times_a_second_and_a_change_at_once() {
        let (mut idle, t) = (Idle::default(), Instant::now());
        let mut gone = Vec::new();
        for ms in (0..2000).step_by(50) {
            if idle.state(&state(ms), None, t + Duration::from_millis(ms.into())) != Go::Hold {
                gone.push(ms);
            }
        }
        assert_eq!(gone, (0..2000).step_by(250).collect::<Vec<_>>());
        // Drawing a weapon: at once, and the next pose too.
        assert_eq!(idle.pose(&pose(2000, 1, &STILL, 0, None), t + Duration::from_millis(2000)), Go::Changed);
        assert_eq!(idle.pose(&pose(2045, 2, &STILL, 0, None), t + Duration::from_millis(2045)), Go::Hold);
        let armed = PlayerState { weapon: 5, ..state(2050) };
        assert_eq!(idle.state(&armed, None, t + Duration::from_millis(2050)), Go::Changed);
        assert_eq!(idle.pose(&pose(2090, 3, &STILL, 0, None), t + Duration::from_millis(2090)), Go::Changed);
        // Each of these alone is a change.
        let changes = [
            PlayerState { speed: 0.5, ..armed },
            PlayerState { velocity: [0., 0.2, 0.], ..armed },
            PlayerState { heading: 91., ..armed },
            PlayerState { aim: [1., 0., 0.], ..armed },
            PlayerState { armour: Some(50.), ..armed },
            PlayerState { model: 8, ..armed },
            PlayerState { flags: crate::proto::flags::AIMING, ..armed },
            PlayerState { sit: Some(crate::proto::Sit { hash: 5, at: [10., 20., 30.], heading: 90. }), ..armed },
        ];
        for (n, s) in changes.into_iter().enumerate() {
            let mut idle = Idle::default();
            assert_eq!(idle.state(&armed, None, t), Go::Changed);
            assert_eq!(idle.state(&PlayerState { time: 2060, ..armed }, None, t + Duration::from_millis(10)), Go::Hold);
            assert_eq!(idle.state(&PlayerState { time: 2070, ..s }, None, t + Duration::from_millis(20)), Go::Changed, "{n}");
        }
        // Creeping a centimetre at a time goes every other: against what was
        // passed on, not what was seen.
        let mut idle = Idle::default();
        assert_eq!(idle.state(&PlayerState { time: 3000, ..armed }, None, t), Go::Changed);
        let mut gone = 0;
        for n in 1..=20u32 {
            let s = PlayerState { time: 3000 + n, pos: [10. + 0.011 * n as f32, 20., 30.], ..armed };
            gone += usize::from(idle.state(&s, None, t + Duration::from_millis(u64::from(n))) == Go::Changed);
        }
        assert_eq!(gone, 10);
    }

    /// A rotation coded as the mod's pose.rs `pack_quat` does.
    fn pack(q: [f64; 4]) -> [u8; 6] {
        let big = (0..4).max_by(|&a, &b| q[a].abs().total_cmp(&q[b].abs())).unwrap();
        let sign = if q[big] < 0.0 { -1.0 } else { 1.0 };
        let mut bits = big as u64;
        for (k, i) in (0..4).filter(|&i| i != big).enumerate() {
            let v = (q[i] * sign * std::f64::consts::SQRT_2).clamp(-1.0, 1.0);
            bits |= (((v + 1.0) * 16383.0).round() as u64) << (2 + 15 * k);
        }
        bits.to_le_bytes()[..6].try_into().unwrap()
    }

    #[test]
    fn a_rotation_is_the_same_whichever_part_the_codec_left_out() {
        // Two parts about as large: a hair either way names the other.
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let (a, b) = (pack([h, h + 1e-5, 0., 0.]), pack([h + 1e-5, h, 0., 0.]));
        assert_ne!(a[0] & 3, b[0] & 3);
        assert!(near_turns(&a, &b));
        // Half a degree is more than a step.
        let r = 0.25f64.to_radians();
        assert!(!near_turns(&pack([0., 0., r.sin(), r.cos()]), &pack([0., 0., 0., 1.])));
    }

    #[test]
    fn a_still_pose_whose_codec_flips_is_still() {
        let (mut idle, t) = (Idle::default(), Instant::now());
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let mut gone = 0;
        for n in 0..40u32 {
            let mut p = pose(n * 45, n, &STILL, 0, None);
            // Bone 50 (no stamp bit) coded leaving out one part, then the other.
            let start = p.len() - 6 * 80 - 1 - 16;
            let q = if n % 2 == 0 { pack([h, h + 1e-5, 0., 0.]) } else { pack([h + 1e-5, h, 0., 0.]) };
            p[start + 50 * 6..start + 51 * 6].copy_from_slice(&q);
            gone += usize::from(idle.pose(&p, t + Duration::from_millis(u64::from(n) * 45)) != Go::Hold);
        }
        assert!(gone <= 9, "{gone} of 40 went");
    }

    /// A still body in its idle animation: bone `n % 80` turned a little more
    /// each pose, so no two are the same.
    fn breathing(n: u32) -> [u64; 80] {
        let mut turns = STILL;
        for (i, v) in turns.iter_mut().enumerate() {
            *v = 16383 + ((n as u64 * 7 + i as u64 * 13) % 200);
        }
        turns
    }

    /// Of poses 45 ms apart for ten seconds after state `s`: the longest gap
    /// between those that went (ms) and how many went.
    fn calm_run(s: PlayerState) -> (u64, usize) {
        let (mut idle, t) = (Idle::default(), Instant::now());
        let at = |ms: u32| t + Duration::from_millis(ms.into());
        let (mut last, mut worst, mut gone) = (None, 0, 0);
        for n in 0..222u32 {
            let ms = n * 45;
            {
                idle.state(&PlayerState { seq: n, time: ms, pos: [s.pos[0] + if s.flags & crate::proto::flags::IN_VEHICLE != 0 { n as f32 } else { 0. }, s.pos[1], s.pos[2]], ..s }, None, at(ms));
            }
            if idle.pose(&pose(ms, n, &breathing(n), 0, None), at(ms)) != Go::Hold {
                if let Some(l) = last {
                    worst = worst.max(u64::from(ms - l));
                }
                last = Some(ms);
                gone += 1;
            }
        }
        (worst, gone)
    }

    #[test]
    fn a_calm_body_goes_every_other_pose() {
        // Standing still, and sitting in a moving car.
        let car = PlayerState { flags: crate::proto::flags::IN_VEHICLE, vehicle: 9, seat: 0, seat_parent: 4, ..state(0) };
        for s in [state(0), car] {
            let (worst, gone) = calm_run(s);
            assert!(worst <= 100, "gaps of {worst} ms");
            assert!((105..=115).contains(&gone), "{gone} of 222 went");
        }
        // Walking, aiming or shooting: every one.
        let walking = PlayerState { speed: 1.4, velocity: [1.4, 0., 0.], ..state(0) };
        let aiming = PlayerState { flags: crate::proto::flags::IN_VEHICLE | crate::proto::flags::AIMING, ..car };
        for s in [walking, aiming] {
            assert_eq!(calm_run(s).1, 222);
        }
    }

    #[test]
    fn a_calm_body_starting_something_goes_at_once() {
        let (mut idle, t) = (Idle::default(), Instant::now());
        let at = |ms: u64| t + Duration::from_millis(ms);
        idle.state(&state(0), None, at(0));
        idle.state(&state(45), None, at(45));
        assert_eq!(idle.pose(&pose(45, 1, &breathing(1), 0, None), at(45)), Go::Changed);
        assert_eq!(idle.pose(&pose(90, 2, &breathing(2), 0, None), at(90)), Go::Hold);
        // A clip starting (a gesture, a punch): at once.
        assert_eq!(idle.pose(&pose(135, 3, &breathing(3), 0, Some(0.)), at(135)), Go::Changed);
        assert_eq!(idle.pose(&pose(180, 4, &breathing(4), 0, Some(0.)), at(180)), Go::Hold);
        // Drawing a weapon: the state goes, and the next pose with it.
        idle.state(&PlayerState { weapon: 5, ..state(200) }, None, at(200));
        assert_eq!(idle.pose(&pose(225, 5, &breathing(5), 0, Some(0.)), at(225)), Go::Changed);
    }

    #[test]
    fn a_moving_driver_needs_a_car_stream_to_skip_positions() {
        let t = Instant::now();
        let pending = crate::proto::UNRESOLVED_SEAT_PARENT;
        for (seat_parent, age) in [(0, None), (pending, None), (4, None), (4, Some(CAR_FRESH))] {
            let mut idle = Idle::default();
            let driving = |ms, x| PlayerState {
                flags: flags::IN_VEHICLE | flags::DRIVER, vehicle: 9, seat: -1, seat_parent,
                pos: [x, 0., 0.], speed: 30., velocity: [30., 0., 0.], ..state(ms)
            };
            idle.state(&driving(0, 0.), age, t);
            let next = idle.state(&driving(50, 1.5), age, t + Duration::from_millis(50));
            assert_eq!(next, Go::Changed, "parent {seat_parent}, age {age:?}");
        }
    }

    #[test]
    fn a_sitting_state_leaves_out_the_cars_place() {
        let (mut idle, t) = (Idle::default(), Instant::now());
        let inputs = crate::proto::DriverInputs { steer: 0.1, throttle: 0.5, brake: 0., handbrake: false };
        let sit = |ms: u32, x: f32, inputs| PlayerState {
            flags: crate::proto::flags::IN_VEHICLE,
            vehicle: 9,
            seat: -1,
            seat_parent: 4,
            pos: [x, 20., 30.],
            speed: 15.,
            velocity: [15., 0., 0.],
            driver_inputs: Some(inputs),
            ..state(ms)
        };
        let mut gone = Vec::new();
        for ms in (0..2000u32).step_by(50) {
            if idle.state(&sit(ms, ms as f32 * 0.015, inputs), Some(Duration::ZERO), t + Duration::from_millis(ms.into())) != Go::Hold {
                gone.push(ms);
            }
        }
        assert_eq!(gone, (0..2000).step_by(250).collect::<Vec<_>>());
        // The driver steers: at once. Another seat or car: at once.
        let steering = crate::proto::DriverInputs { steer: 0.4, ..inputs };
        assert_eq!(idle.state(&sit(2000, 30., steering), Some(Duration::ZERO), t + Duration::from_millis(2000)), Go::Changed);
        assert_eq!(idle.state(&PlayerState { seat: 0, ..sit(2050, 31., steering) }, Some(Duration::ZERO), t + Duration::from_millis(2050)), Go::Changed);
        assert_eq!(idle.state(&PlayerState { vehicle: 10, ..sit(2100, 32., steering) }, Some(Duration::ZERO), t + Duration::from_millis(2100)), Go::Changed);
        // Getting out (no IN_VEHICLE): at once.
        assert_eq!(idle.state(&PlayerState { flags: 0, vehicle: 0, ..sit(2150, 33., steering) }, Some(Duration::ZERO), t + Duration::from_millis(2150)), Go::Changed);
    }

    /// What a game sends.
    enum Sent {
        State(PlayerState),
        Pose(Vec<u8>),
    }

    /// Twenty seconds of one player, a state every 50 ms and a pose every
    /// 45: standing, breathing, walking, stopping, drawing and aiming,
    /// creeping a centimetre a state with a clip playing, riding in a car,
    /// turning slowly, going down and getting up.
    fn a_day() -> Vec<(u32, Sent)> {
        let mut sent = Vec::new();
        for ms in (0..20_000u32).step_by(50) {
            let at = |from: u32, to: u32| (from..to).contains(&ms);
            let (walked, crept) = (
                ms.clamp(6000, 7000) - 6000,
                ms.clamp(10_000, 12_000) - 10_000,
            );
            let pos = [
                10. + walked as f32 * 0.0014,
                20. + crept as f32 * 0.0002,
                30.,
            ];
            let mut s = PlayerState { pos, ..state(ms) };
            if at(6000, 7000) {
                (s.speed, s.velocity) = (1.4, [1.4, 0., 0.]);
            }
            if at(9000, 12_000) {
                s.weapon = 5;
            }
            if at(9500, 9700) {
                s.flags = flags::AIMING;
            }
            if at(12_000, 14_000) {
                let x = (ms - 12_000) as f32 * 0.01;
                let (velocity, pos) = ([10., 0., 0.], [s.pos[0] + x, s.pos[1], s.pos[2]]);
                s = PlayerState {
                    flags: flags::IN_VEHICLE,
                    vehicle: 9,
                    seat: 0,
                    seat_parent: 4,
                    speed: 10.,
                    velocity,
                    pos,
                    ..s
                };
            }
            // A tenth of a degree a state, then turned.
            s.heading += ms.clamp(14_000, 16_000).saturating_sub(14_000) as f32 * 0.002;
            s.down = at(16_500, 17_000);
            sent.push((ms, Sent::State(s)));
        }
        for n in 0..20_000 / 45 {
            let ms = n * 45;
            let breathes = (3000..7000).contains(&ms) || (12_000..14_000).contains(&ms);
            let turns = if breathes { breathing(n) } else { STILL };
            let clip = (10_500..10_700)
                .contains(&ms)
                .then(|| 0.1 + (ms - 10_500) as f32 * 0.001);
            sent.push((ms, Sent::Pose(pose(ms, n, &turns, 0, clip))));
        }
        // By when they were sent, a state first.
        sent.sort_by_key(|(ms, _)| *ms);
        sent
    }

    /// What the server passes on of `sent` (by index, and how) when those
    /// that `arrive` reach it, each 30 ms after it was sent.
    fn passed_on(sent: &[(u32, Sent)], arrive: impl Fn(usize) -> bool) -> Vec<(usize, Go)> {
        let (mut idle, t) = (Idle::default(), Instant::now());
        let mut out = Vec::new();
        for (i, (ms, what)) in sent.iter().enumerate().filter(|(i, _)| arrive(*i)) {
            let at = t + Duration::from_millis(u64::from(*ms) + 30);
            let go = match what {
                Sent::State(s) => idle.state(s, None, at),
                Sent::Pose(p) => idle.pose(p, at),
            };
            if go != Go::Hold {
                out.push((i, go));
            }
        }
        out
    }

    /// Which of `sent` a game's [`Uplink`] lets go.
    fn sent_up(sent: &[(u32, Sent)]) -> Vec<bool> {
        let (mut up, t) = (Uplink::default(), Instant::now());
        let mut server = Idle::default();
        let mut receipts = [Receipts::default(), Receipts::default()];
        sent.iter()
            .map(|(ms, what)| {
                let at = t + Duration::from_millis((*ms).into());
                let (pose, seq, go) = match what {
                    Sent::State(s) if up.state(s, at) => (false, s.seq, server.state(s, None, at)),
                    Sent::Pose(p) if up.pose(p, at) => {
                        let (go, calm) = server.pose_held(p, at);
                        if calm {
                            return true;
                        }
                        (true, crate::proto::decode_pose(p).unwrap().1, go)
                    }
                    _ => return false,
                };
                if let Some(seq) = receipts[usize::from(pose)].observe(go, seq, at) {
                    up.seen(pose, seq);
                }
                true
            })
            .collect()
    }

    /// The longest gaps (ms) between the states and between the poses passed on.
    fn gaps(sent: &[(u32, Sent)], passed: &[(usize, Go)]) -> [u32; 2] {
        let (mut last, mut most) = ([None::<u32>; 2], [0; 2]);
        for &(i, _) in passed {
            let (ms, what) = &sent[i];
            let k = usize::from(matches!(what, Sent::Pose(_)));
            if let Some(l) = last[k] {
                most[k] = most[k].max(ms - l);
            }
            last[k] = Some(*ms);
        }
        most
    }

    #[test]
    fn a_game_holding_back_leaves_what_the_server_passes_on_as_it_was() {
        let sent = a_day();
        let up = sent_up(&sent);
        let all = passed_on(&sent, |_| true);
        let now = passed_on(&sent, |i| up[i]);
        // What says something new goes on the same; a heartbeat may go a
        // little sooner, never later.
        let changed = |p: &[(usize, Go)]| {
            p.iter()
                .filter(|(_, go)| *go == Go::Changed)
                .map(|(i, _)| *i)
                .collect::<Vec<_>>()
        };
        assert_eq!(changed(&now), changed(&all));
        let (gap, was) = (gaps(&sent, &now), gaps(&sent, &all));
        assert!(
            gap[0] <= was[0] && gap[1] <= was[1],
            "{gap:?}, before {was:?}"
        );
        assert!(
            now.len() <= all.len() * 5 / 4,
            "{} passed on, before {}",
            now.len(),
            all.len()
        );
        // A moving or seated player's states all go, a walker's poses too.
        for ((ms, what), &u) in sent.iter().zip(&up) {
            let state = matches!(what, Sent::State(_));
            assert!(
                u || !((6050..7000).contains(ms) || (state && (12_000..14_000).contains(ms))),
                "at {ms} ms"
            );
        }
        // Of a still body (the first three seconds) each passed on and the
        // one after it: well under half.
        let early = |i: &usize| sent[*i].0 < 3000;
        let went = (0..sent.len()).filter(|i| up[*i] && early(i)).count();
        let passed = now.iter().filter(|(i, _)| early(i)).count();
        let total = (0..sent.len()).filter(early).count();
        assert!(
            went <= 2 * passed && went * 2 < total,
            "{went} went, {passed} passed on, of {total}"
        );
    }

    #[test]
    fn stopping_keeps_full_rate_until_the_server_sees_it() {
        let start = Instant::now();
        for step in [16u32, 33, 45, 50, 100] {
            for lost in 0..=20 {
                let mut up = Uplink::default();
                let mut host = Idle::default();
                let mut receipts = Receipts::default();
                let mut first_stop = None;
                let mut saved = 0;
                for n in 0..160 {
                    let ms = n * step;
                    let at = start + Duration::from_millis(ms.into());
                    let v = if n < 10 { 10.0 } else { 0.0 };
                    let s = PlayerState {
                        seq: n,
                        speed: v,
                        velocity: [v, 0., 0.],
                        ..state(ms)
                    };
                    if !up.state(&s, at) {
                        saved += 1;
                        continue;
                    }
                    if (10..10 + lost).contains(&n) {
                        continue;
                    }
                    let go = host.state(&s, None, at);
                    if n >= 10 && go != Go::Hold {
                        first_stop.get_or_insert(n);
                    }
                    if let Some(seen) = receipts.observe(go, n, at) {
                        up.seen(false, seen);
                    }
                }
                assert_eq!(first_stop, Some(10 + lost), "step {step} lost {lost}");
                if step <= 50 {
                    assert!(saved > 0);
                }
            }
        }
    }

    #[test]
    fn receipts_must_follow_the_last_change_on_the_right_stream() {
        let start = Instant::now();
        let t = |n: u32| start + Duration::from_millis(50 * u64::from(n));
        let mut up = Uplink::default();
        for n in 0..24 {
            let seq = u32::MAX.wrapping_sub(2).wrapping_add(n);
            let s = PlayerState {
                seq,
                ..state(50 * n)
            };
            assert!(up.state(&s, t(n)));
            // An old receipt and one for bones must not unlock this stop.
            up.seen(false, u32::MAX - 3);
            up.seen(true, seq);
        }
        assert!((24..32).any(|n| {
            let sent = up.state(
                &PlayerState {
                    seq: n - 3,
                    ..state(50 * n)
                },
                t(n),
            );
            up.seen(false, n - 3);
            !sent
        }));
        for n in 32..48 {
            let s = PlayerState {
                seq: n - 3,
                health: 150,
                ..state(50 * n)
            };
            assert!(up.state(&s, t(n)));
            up.seen(false, 20);
        }
    }

    #[test]
    fn an_unconfirmed_pose_keeps_going_even_with_state_receipts() {
        let start = Instant::now();
        let mut up = Uplink::default();
        let mut saved = 0;
        for n in 0..80 {
            let ms = n * 45;
            let at = start + Duration::from_millis(ms.into());
            let p = pose(ms, n, &STILL, if n >= 50 { 50 } else { 0 }, None);
            up.seen(false, n);
            let sent = up.pose(&p, at);
            if n <= 20 || n >= 50 {
                assert!(sent, "pose {n}");
            } else if !sent {
                saved += 1;
            }
            if (20..50).contains(&n) {
                up.seen(true, n);
            }
            if n == 55 {
                up.seen(true, 20);
            }
        }
        assert!(saved > 0);
    }

    #[test]
    fn delayed_confirmations_do_not_shift_the_heartbeat_past_its_deadline() {
        let start = Instant::now();
        for step in [16u32, 33, 45, 50, 67, 100] {
            for delay in [0, 50, 150, 350, 750, 1600, 5000] {
                for lost in 0..=20 {
                    let mut up = Uplink::default();
                    let mut host = Idle::default();
                    let mut receipts = Receipts::default();
                    let mut pending = std::collections::VecDeque::new();
                    let mut previous = None;
                    for n in 0..180u32 {
                        let ms = n * step;
                        let at = start + Duration::from_millis(ms.into());
                        let seq = (u32::MAX - 20).wrapping_add(n);
                        let v = if n < 10 { 10.0 } else { 0.0 };
                        let s = PlayerState {
                            seq,
                            speed: v,
                            velocity: [v, 0., 0.],
                            ..state(ms)
                        };
                        while pending.front().is_some_and(|&(when, _)| when <= ms) {
                            up.seen(false, pending.pop_front().unwrap().1);
                        }
                        if !up.state(&s, at) || (10..10 + lost).contains(&n) {
                            continue;
                        }
                        let go = host.state(&s, None, at);
                        if go != Go::Hold && n >= 10 {
                            if let Some(last) = previous {
                                assert!(ms - last <= MOST_MS, "{step} {delay} {lost} at {ms}");
                            } else {
                                assert_eq!(n, 10 + lost);
                            }
                            previous = Some(ms);
                        }
                        if let Some(seen) = receipts.observe(go, seq, at) {
                            pending.push_back((ms + delay, seen));
                        }
                    }
                    assert!(179 * step - previous.unwrap() <= MOST_MS);
                }
            }
        }
    }

    #[test]
    fn one_lost_on_the_way_stretches_no_gap() {
        let sent = a_day();
        let up = sent_up(&sent);
        for lost in (0..sent.len()).filter(|&i| up[i]).step_by(3) {
            let before = gaps(&sent, &passed_on(&sent, |i| i != lost));
            let now = gaps(&sent, &passed_on(&sent, |i| up[i] && i != lost));
            assert!(
                now[0] <= before[0] && now[1] <= before[1],
                "{lost} at {} ms lost: {now:?}, before {before:?}",
                sent[lost].0
            );
        }
    }
}
