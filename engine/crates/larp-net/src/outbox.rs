//! The way out for places and body poses: only the newest of each thing
//! waits, and what they take leaves room for everything else.
//!
//! QUIC sends datagrams before its reliable messages, oldest first, and
//! keeps up to a megabyte of them waiting. On a line that can't take it all,
//! players saw each other 10 s late and chat, hits, spawns and pings came
//! after ~20 s, behind all that (2026-12-12). So little is handed to it at a time, and
//! what waits here is replaced when something newer comes.
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bytes::Bytes;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Accepted application datagrams, not retransmits, streams or transport overhead.
#[derive(Clone, Copy)]
pub(crate) enum Lane { Player, Object, Pose, NpcPose, Voice, Radio, Thing, Echo }
pub(crate) const LANES: usize = Lane::Echo as usize + 1;

#[derive(Default)]
struct Traffic {
    bytes: [AtomicU64; LANES],
    previous: [AtomicU64; LANES],
    udp: AtomicU64,
}
impl Traffic {
    fn add(&self, lane: Lane, bytes: usize) {
        self.bytes[lane as usize].fetch_add(bytes as u64, Ordering::Relaxed);
    }
    fn snapshot(&self) -> [u64; LANES] {
        std::array::from_fn(|i| self.bytes[i].load(Ordering::Relaxed))
    }
    fn interval(&self, udp: u64) -> (u64, [u64; LANES]) {
        let now = self.snapshot();
        (udp.wrapping_sub(self.udp.swap(udp, Ordering::Relaxed)),
         std::array::from_fn(|i| now[i].wrapping_sub(self.previous[i].swap(now[i], Ordering::Relaxed))))
    }
}

#[test]
fn traffic_intervals_do_not_double_count() {
    let t = Traffic::default();
    t.add(Lane::Voice, 231);
    t.add(Lane::Voice, 70);
    t.add(Lane::NpcPose, 594);
    assert_eq!(t.interval(960), (960, [0,0,0,594,301,0,0,0]));
    assert_eq!(t.interval(973), (13, [0; LANES]));
}

use tokio::sync::Notify;

use crate::feed::Thing;

/// What QUIC may hold of datagrams waiting: voice and the clock go straight
/// there, so a little more than [`Drain`] ever leaves in it.
pub(crate) const QUIC_HOLDS: usize = 32 * 1024;

/// How long the server's wait for others to the same player: each is small,
/// and a packet of its own costs about as much again.
pub(crate) const GATHER: Duration = Duration::from_millis(5);
/// At this many queued updates a burst is already worth sending.
/// A smaller batch still waits at most GATHER, never a fresh timer per item.
const BATCH: usize = 16;
const TURN: Duration = Duration::from_millis(5);
/// The part of a line's speed that places and poses may take.
const SHARE: f64 = 0.75;
/// Handed over ahead, in time and at least (two packets).
const AHEAD: f64 = 0.03;
const LEAST: f64 = 2400.0;
/// More things than this wait only on a line that is as good as dead.
const MOST: usize = 2048;

/// What a state says besides the place ([`said`]).
// One per queued state and per feed. Store presence separately from the
// payload so the sit and boarding fields share the struct's padding.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Said {
    pub(crate) health: i16,
    pub(crate) flags: u16,
    weapon: u64,
    pub(crate) vehicle: u64,
    pub(crate) seat: i8,
    doors: u8,
    seat_parent: u32,
    lights: Option<crate::proto::VehicleLights>,
    posture: u8,
    sit_hash: u32,
    phase: Option<crate::boarding::Phase>,
    car: u32,
    boarding_seat: i8,
}

pub(crate) fn said(s: &crate::proto::PlayerState) -> Said {
    Said {
        health: s.health,
        flags: s.flags,
        weapon: s.weapon,
        vehicle: s.vehicle,
        seat: s.seat,
        doors: s.doors,
        seat_parent: s.seat_parent,
        lights: s.lights.map(crate::proto::VehicleLights::sanitized),
        // A zero hash still means seated. Keep down and seated independent in
        // one byte so the local queue entry stays within 48 bytes.
        posture: u8::from(s.down) | (u8::from(s.sit.is_some()) << 1),
        sit_hash: s.sit.map_or(0, |t| t.hash),
        // Start time changes alone never interrupt the same action.
        phase: s.boarding.map(|b| b.phase),
        car: s.boarding.map_or(0, |b| b.car),
        boarding_seat: s.boarding.map_or(0, |b| b.seat),
    }
}

/// Whose and what: a state (and what it says), or a pose.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Kind {
    State(Thing, Said),
    Pose(Thing),
}

impl Kind {
    fn slot(self) -> (Thing, bool) {
        match self {
            Kind::State(t, _) => (t, false),
            Kind::Pose(t) => (t, true),
        }
    }
}

#[derive(Default)]
struct Waiting {
    items: VecDeque<(Kind, Bytes)>,
    /// The count of the first item, and of the newest of each thing.
    first: u64,
    newest: HashMap<(Thing, bool), u64>,
}

impl Waiting {
    /// In the place of the one that waits, unless that says something this
    /// doesn't (a shot, a seat, a hit): then both go, in order.
    fn put(&mut self, kind: Kind, bytes: Bytes) {
        if let Some(n) = self.newest.get(&kind.slot()) {
            let at = &mut self.items[(n - self.first) as usize];
            if at.0 == kind {
                at.1 = bytes;
                return;
            }
        }
        if self.items.len() >= MOST {
            self.take();
        }
        self.newest.insert(kind.slot(), self.first + self.items.len() as u64);
        self.items.push_back((kind, bytes));
    }

    fn take(&mut self) -> Option<(Kind, Bytes)> {
        let (kind, bytes) = self.items.pop_front()?;
        if self.newest.get(&kind.slot()) == Some(&self.first) {
            self.newest.remove(&kind.slot());
        }
        self.first += 1;
        Some((kind, bytes))
    }
}

// Quinn coalesces DATAGRAM frames that fit in one packet. Leave room
// for a length and tag per frame and charge a header per packet.
fn wire_cost(room: &mut usize, payload: usize) -> usize {
    let frame = payload + 3;
    let header = if frame > *room {
        *room = 1200 - 32;
        32
    } else { 0 };
    *room = room.saturating_sub(frame);
    frame + header
}

/// How much may be handed over now.
struct Allowed {
    at: Instant,
    bytes: f64,
}

impl Allowed {
    /// For a line at `speed` (bytes a second).
    fn refill(&mut self, now: Instant, speed: f64) {
        let most = (speed * SHARE * AHEAD).max(LEAST);
        let more = now.saturating_duration_since(self.at).as_secs_f64() * speed * SHARE;
        (self.at, self.bytes) = (now, (self.bytes + more).min(most));
    }
}

// A busy crowd can fill several packets in a single scheduler turn. On
// longer paths the extra gather timer can push the last states past the
// next playback tick. Shorten that timer only on a sustained, uncongested
// player feed. Leave room for packet headers and the reliable streams.
struct Crowd {
    since: Instant,
    players: usize,
    busy: bool,
}

impl Crowd {
    const WINDOW: Duration = Duration::from_millis(250);

    fn new(now: Instant) -> Self {
        Self { since: now, players: 0, busy: false }
    }

    fn update(&mut self, now: Instant, rtt: Duration, speed: f64, blocked: bool) {
        let elapsed = now.saturating_duration_since(self.since);
        if blocked || rtt < Duration::from_millis(100) || speed * SHARE < 150_000.0 {
            *self = Self::new(now);
        } else if elapsed >= Self::WINDOW {
            // About 130 nearby players at the usual half rate.
            self.busy = self.players as f64 >= 1500.0 * elapsed.as_secs_f64();
            self.since = now;
            self.players = 0;
        }
    }

    fn interval(&self, now: Instant, normal: Duration) -> Duration {
        if self.busy && now.saturating_duration_since(self.since) < Self::WINDOW {
            normal.min(Duration::from_millis(1))
        } else {
            normal
        }
    }
}

/// Ends when the last of its clones goes.
#[derive(Clone)]
pub(crate) struct Outbox(Arc<Shared>);

#[derive(Default)]
struct Shared {
    group_players: std::sync::atomic::AtomicBool,
    traffic: Traffic,
    dense: std::sync::atomic::AtomicBool,
    waiting: Mutex<Queues>,
    wake: Notify,
    /// Its game said it takes drive-bys ([`crate::drive_by::READY`]).
    drive_by: AtomicBool,
    boarding: AtomicBool,
    street_traffic: AtomicBool,
    batch: Notify,
}

// Avoid putting occupied cars and shared world motion behind several
// hundred ordinary player positions when an observer falls behind.
// Never move a slot across queues with an older transition still pending.
#[derive(Default)]
struct Queues {
    normal: Waiting,
    objects: Waiting,
    turn: u8,
    motion: MotionBudget,
}

// Only accelerate after actual savings on the queued mix. Count single
// frames too, so sparse batches and large, unusual states cannot qualify
// merely because an occasional packet compressed well.
#[derive(Default)]
struct MotionBudget {
    original: u64,
    packed: u64,
}

impl MotionBudget {
    fn enough(&self) -> bool {
        self.original >= 1024 && self.packed * 10 <= self.original * 7
    }
}
impl Queues {
    fn len(&self) -> usize {
        self.normal.items.len() + self.objects.items.len()
    }

    fn put(&mut self, kind: Kind, bytes: Bytes) {
        let priority = matches!(kind, Kind::State(Thing::Object(_), _))
            && (self.objects.newest.contains_key(&kind.slot())
                || (self.normal.items.len() >= 256
                    && self.objects.items.len() < 256
                    && !self.normal.newest.contains_key(&kind.slot())));
        let (dest, other) = if priority {
            (&mut self.objects, &mut self.normal)
        } else {
            (&mut self.normal, &mut self.objects)
        };
        dest.put(kind, bytes);
        if dest.items.len() + other.items.len() > MOST {
            dest.take();
        }
    }
    // Group adjacent states only. Keep every object turn, pose and hit
    // in its existing position. Don't spend more than the current budget.
    fn packet(&mut self, group: bool, limit: usize) -> Option<(Kind, Bytes, usize)> {
        let (kind, first) = self.take()?;
        if !group || !matches!(kind, Kind::State(Thing::Player(_), _)) {
            return Some((kind, first, 1));
        }
        self.motion.original += first.len() as u64;
        self.motion.packed += first.len() as u64;
        let available =
            if self.objects.items.is_empty() { self.normal.items.len() } else { usize::from(self.turn) };
        let mut packet = crate::compact_state::Group::default();
        if available == 0 || !packet.push(&first, limit) {
            return Some((kind, first, 1));
        }
        let mut n = 1;
        let mut original = first.len();
        for (k, next) in self.normal.items.iter().take(available) {
            if !matches!(k, Kind::State(Thing::Player(_), _)) || !packet.push(next, limit) {
                break;
            }
            n += 1;
            original += next.len();
        }
        let encoded = packet.finish();
        if n == 1 || encoded.len() >= original {
            return Some((kind, first, 1));
        }
        for _ in 1..n {
            self.take();
        }
        self.motion.original += (original - first.len()) as u64;
        self.motion.packed += encoded.len() as u64;
        self.motion.packed -= first.len() as u64;
        Some((kind, encoded, n))
    }

    fn take(&mut self) -> Option<(Kind, Bytes)> {
        if self.objects.items.is_empty() {
            self.turn = 0;
        } else if self.turn == 0 || self.normal.items.is_empty() {
            self.turn = 7;
            return self.objects.take();
        } else {
            self.turn -= 1;
        }
        self.normal.take()
    }
}

impl Shared {
    // At 1,000+ small states per second, a 5 ms turn carries only a
    // handful per packet. Give QUIC a chance to fill a datagram, but
    // release the tail of a burst sooner than a full 60 Hz frame.
    // The next movement tick may be another 50 ms away.
    fn batch_size(&self) -> usize {
        if self.dense.load(Ordering::Relaxed) { 30 } else { BATCH }
    }

    fn enqueue(&self, kind: Kind, bytes: Bytes) {
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        let before = waiting.len();
        waiting.put(kind, bytes);
        let batch = self.batch_size();
        let ready = before < batch && waiting.len() >= batch;
        drop(waiting);
        if before == 0 { self.wake.notify_one(); }
        if ready { self.batch.notify_waiters(); }
    }

    async fn gather(&self, interval: Duration) {
        // Subscribe before checking the queue. notify_waiters never stores a
        // permit for the next burst when this one is already draining.
        let full = self.batch.notified();
        let count = self.waiting.lock().unwrap_or_else(PoisonError::into_inner).len();
        let batch = self.batch_size();
        if (1..batch).contains(&count) {
            let interval = if batch > BATCH { Duration::from_millis(9) } else { interval };
            let _ = tokio::time::timeout(interval, full).await;
        }
    }
}

impl Outbox {
    pub(crate) fn motion_savings(&self) -> bool {
        let mut q = self.0.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut q.motion).enough()
    }

    pub(crate) fn group_players(&self, enabled: bool) {
        self.0.group_players.store(enabled, Ordering::Relaxed);
    }

    pub(crate) fn dense(&self, enabled: bool) {
        self.0.dense.store(enabled, Ordering::Relaxed);
    }

    pub(crate) fn interval(&self, udp: u64) -> (u64, [u64; LANES]) {
        self.0.traffic.interval(udp)
    }
    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> [u64; LANES] { self.0.traffic.snapshot() }

    pub(crate) fn direct(&self, conn: &quinn::Connection, lane: Lane, b: Bytes) {
        let size = b.len();
        if conn.send_datagram(b).is_ok() { self.0.traffic.add(lane, size); }
    }

    /// `gather`: how long the first of some waits for others.
    pub(crate) fn new(conn: quinn::Connection, gather: Duration) -> Self {
        let shared = Arc::new(Shared::default());
        let weak = Arc::downgrade(&shared);
        tokio::spawn(async move {
            let empty = conn.datagram_send_buffer_space();
            let mut allowed = Allowed { at: Instant::now(), bytes: LEAST };
            let mut crowd = Crowd::new(allowed.at);
            loop {
                // Held only for a moment, so it ends with the connection or its peer.
                let Some(s) = weak.upgrade() else { return };
                let _ = tokio::time::timeout(Duration::from_secs(1), s.wake.notified()).await;
                if conn.close_reason().is_some() {
                    return;
                }
                // Client uploads have no gathering interval. Even a zero
                // timer can wait a whole clock tick on Windows. Let sibling
                // tasks enqueue this frame's other messages without a timer.
                if gather.is_zero() {
                    tokio::task::yield_now().await;
                } else {
                    s.gather(crowd.interval(Instant::now(), gather)).await;
                }
                loop {
                    let path = conn.stats().path;
                    let speed = path.cwnd as f64 / path.rtt.as_secs_f64().max(0.001);
                    allowed.refill(Instant::now(), speed);
                    let mut held = empty.saturating_sub(conn.datagram_send_buffer_space());
                    let mut left = false;
                    let mut room = 0;
                    while allowed.bytes > 0.0 {
                        // Not moving: what waits here can still be replaced.
                        if held >= QUIC_HOLDS / 2 {
                            left = true;
                            break;
                        }
                        let group = s.group_players.load(Ordering::Relaxed);
                        let cap = (allowed.bytes as usize).min(QUIC_HOLDS / 2 - held);
                        let Some((kind, next, count)) = s.waiting.lock().unwrap_or_else(PoisonError::into_inner).packet(group,cap) else { break };
                        allowed.bytes -= wire_cost(&mut room, next.len()) as f64;
                        held += next.len() + 32;
                        #[cfg(test)]
                        if gather == GATHER { crate::server::crowd_meter::note(None, &next); }
                        let size = next.len();
                        if conn.send_datagram(next).is_ok() {
                            let lane = match kind {
                                Kind::State(Thing::Player(_), _) => {
                                    if !gather.is_zero() { crowd.players += count; }
                                    Lane::Player
                                }
                                Kind::State(Thing::Object(_), _) => Lane::Object,
                                Kind::Pose(Thing::Player(_)) => Lane::Pose,
                                Kind::Pose(Thing::Object(_)) => Lane::NpcPose,
                            };
                            s.traffic.add(lane, size);
                        }
                    }
                    left |= allowed.bytes <= 0.0 && s.waiting.lock().unwrap_or_else(PoisonError::into_inner).len() != 0;
                    if !gather.is_zero() {
                        crowd.update(allowed.at, path.rtt, speed, left || allowed.bytes <= 0.0);
                    }
                    if !left || conn.close_reason().is_some() {
                        break;
                    }
                    tokio::time::sleep(TURN).await;
                }
            }
        });
        Outbox(shared)
    }

    pub(crate) fn take_boarding(&self) {
        self.0.boarding.store(true, Ordering::Relaxed);
    }

    /// Its game knows driven street cars ([`crate::world::TRAFFIC_READY`]).
    pub(crate) fn take_traffic(&self) {
        self.0.street_traffic.store(true, Ordering::Relaxed);
    }

    pub(crate) fn takes_traffic(&self) -> bool {
        self.0.street_traffic.load(Ordering::Relaxed)
    }

    pub(crate) fn takes_boarding(&self) -> bool {
        self.0.boarding.load(Ordering::Relaxed)
    }

    /// Its game takes states in the drive-by form from now on ([`crate::drive_by`]).
    pub(crate) fn take_drive_by(&self) {
        self.0.drive_by.store(true, Ordering::Relaxed);
    }

    pub(crate) fn takes_drive_by(&self) -> bool {
        self.0.drive_by.load(Ordering::Relaxed)
    }

    pub(crate) fn send(&self, kind: Kind, datagram: Bytes) {
        self.0.enqueue(kind, datagram);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::PlayerState;

    fn state(id: u32, health: i16) -> Kind {
        Kind::State(Thing::Player(id), said(&PlayerState { health, ..Default::default() }))
    }

    fn moving(id: u32, health: i16) -> (Kind, Bytes) {
        use crate::compact_state::{brief, short};
        use crate::proto::Datagram;
        let s = PlayerState {
            health,
            seq: id,
            time: 3500,
            model: 0x1234567890abcdef,
            speed: 6.,
            pos: [-1404.5 + id as f32, 30., 1.],
            velocity: [3., 0., -1.],
            ..Default::default()
        };
        let b = short(&brief(&Datagram::State { from: id, state: s }.encode()).unwrap()).unwrap();
        (Kind::State(Thing::Player(id), said(&s)), b.into())
    }

    #[test]
    fn groups_keep_older_receivers_and_object_turns_and_hits_in_order() {
        use crate::compact_state::read_group;
        let mut q = Queues::default();
        for i in 1..=300 {
            let (kind, b) = moving(i, 100);
            q.put(kind, b);
        }
        let (kind, b) = moving(8, 25);
        q.put(kind, b);
        let original = moving(1, 100);
        assert_eq!(q.packet(false, 1080), Some((original.0, original.1, 1)));
        assert_eq!(q.packet(true, 8).unwrap().1, moving(2, 100).1);
        let obj = |i| Kind::State(Thing::Object(i), said(&PlayerState::default()));
        for i in 1..=2 {
            q.put(obj(i), Bytes::new());
        }
        assert_eq!(q.packet(true, 1080).unwrap().0, obj(1));
        let (_, bytes, n) = q.packet(true, 1080).unwrap();
        assert_eq!(n, 7);
        let values = read_group(&bytes).unwrap();
        assert_eq!(values.iter().map(|v| v.0).collect::<Vec<_>>(), (3..=9).collect::<Vec<_>>());
        assert_eq!(values[5].1.health, 100);
        assert_eq!(q.packet(true, 1080).unwrap().0, obj(2));
        let mut remaining = q.len();
        while remaining > 0 {
            let (_, bytes, n) = q.packet(true, 1080).unwrap();
            assert!(bytes.len() <= 1080);
            remaining -= n;
            if remaining == 0 {
                if n > 1 {
                    let got = read_group(&bytes).unwrap();
                    let (id, s) = got.last().unwrap();
                    assert_eq!((*id, s.health), (8, 25));
                } else {
                    assert_eq!(bytes, moving(8, 25).1);
                }
            }
        }
        assert!(q.motion.enough());
        assert_eq!(q.len(), 0);
    }

    #[test]
    fn acceleration_requires_a_real_and_recent_byte_saving() {
        let budget = |original, packed| MotionBudget { original, packed }.enough();
        assert!(!budget(0, 0));
        assert!(!budget(1000, 450));
        assert!(!budget(2000, 1401));
        assert!(budget(2000, 1400));
    }

    #[test]
    fn delayed_world_motion_gets_a_turn_but_preserves_hits_and_player_bandwidth() {
        let mut q = Queues::default();
        let object =
            |id, h| Kind::State(Thing::Object(id), said(&PlayerState { health: h, ..Default::default() }));
        q.put(object(1, 100), Bytes::from_static(b"earlier"));
        for i in 0..300 {
            q.put(state(i, 100), Bytes::new());
        }
        // The earlier state and its hit must stay in the same queue.
        q.put(object(1, 20), Bytes::from_static(b"hit"));
        q.put(object(2, 100), Bytes::from_static(b"old"));
        q.put(object(2, 100), Bytes::from_static(b"new"));
        q.put(object(3, 100), Bytes::from_static(b"next"));
        assert_eq!(q.take().unwrap().1, "new");
        assert_eq!(q.take().unwrap().1, "earlier");
        for i in 0..6 {
            assert_eq!(q.take().unwrap().0, state(i, 100));
        }
        assert_eq!(q.take().unwrap().1, "next");
        for i in 6..300 {
            assert_eq!(q.take().unwrap().0, state(i, 100));
        }
        assert_eq!(q.take().unwrap().1, "hit");
        assert_eq!(q.len(), 0);
        assert!(q.normal.newest.is_empty() && q.objects.newest.is_empty());
    }

    #[test]
    fn shared_queue_budget_and_small_burst_order_are_unchanged() {
        let mut q = Queues::default();
        for i in 0..200 {
            q.put(state(i, 100), Bytes::new());
        }
        let obj = |i| Kind::State(Thing::Object(i), said(&PlayerState::default()));
        q.put(obj(1), Bytes::new());
        for i in 0..200 {
            assert_eq!(q.take().unwrap().0, state(i, 100));
        }
        assert_eq!(q.take().unwrap().0, obj(1));
        for i in 0..MOST as u32 * 2 {
            q.put(state(i, 100), Bytes::new());
            q.put(obj(i), Bytes::new());
            assert!(q.len() <= MOST);
        }
        let n = q.len();
        for _ in 0..n {
            assert!(q.take().is_some());
        }
        assert_eq!(q.len(), 0);
    }

    #[test]
    fn the_newest_place_goes_in_the_turn_of_the_old_one() {
        let mut w = Waiting::default();
        w.put(state(1, 100), Bytes::from_static(b"a"));
        w.put(state(2, 100), Bytes::from_static(b"b"));
        w.put(Kind::Pose(Thing::Player(1)), Bytes::from_static(b"p"));
        w.put(state(1, 100), Bytes::from_static(b"c"));
        assert_eq!(w.take().unwrap().1, "c");
        w.put(state(1, 100), Bytes::from_static(b"d"));
        for want in ["b", "p", "d"] {
            assert_eq!(w.take().unwrap().1, want);
        }
        assert!(w.take().is_none() && w.newest.is_empty());
    }

    #[test]
    fn going_down_and_getting_up_are_not_replaced_by_movement() {
        let mut w = Waiting::default();
        for (seq, down) in [(1, false), (2, true), (3, true), (4, false)] {
            let s = PlayerState {
                seq,
                down,
                pos: [seq as f32, 0., 0.],
                ..Default::default()
            };
            let kind = Kind::State(Thing::Player(1), said(&s));
            w.put(kind, Bytes::copy_from_slice(&[seq as u8]));
        }
        // Only the two updates while down can replace one another.
        for want in [1, 3, 4] {
            assert_eq!(w.take().unwrap().1[0], want);
        }
        assert!(w.take().is_none());
    }

    #[test]
    fn a_hit_is_never_replaced() {
        let mut w = Waiting::default();
        for (health, what) in [(100, "a"), (60, "b"), (60, "c"), (100, "d")] {
            w.put(state(1, health), Bytes::copy_from_slice(what.as_bytes()));
        }
        for want in ["a", "c", "d"] {
            assert_eq!(w.take().unwrap().1, want);
        }
    }

    #[test]
    fn takeoff_flag_changes_are_never_coalesced_away() {
        use crate::proto::flags;
        let mut w = Waiting::default();
        let grounded = Kind::State(Thing::Player(1), said(&PlayerState { flags: flags::RUNNING, ..Default::default() }));
        let climb = Kind::State(Thing::Player(1), said(&PlayerState { flags: flags::CLIMBING, ..Default::default() }));
        let vault = Kind::State(Thing::Player(1), said(&PlayerState { flags: flags::VAULTING, ..Default::default() }));
        let air = Kind::State(Thing::Player(1), said(&PlayerState { flags: flags::IN_AIR, ..Default::default() }));
        w.put(grounded, Bytes::from_static(b"run"));
        w.put(climb, Bytes::from_static(b"climb"));
        w.put(vault, Bytes::from_static(b"vault"));
        w.put(air, Bytes::from_static(b"air"));
        w.put(grounded, Bytes::from_static(b"land"));
        for want in ["run", "climb", "vault", "air", "land"] {
            assert_eq!(w.take().unwrap().1, want);
        }
    }

    #[tokio::test]
    async fn dense_batches_return_to_normal_and_never_wait_for_a_full_packet() {
        let out = Outbox(Arc::new(Shared::default()));
        let queue = &out.0;
        assert_eq!(queue.batch_size(), BATCH);
        out.dense(true);
        assert_eq!(queue.batch_size(), 30);
        queue.enqueue(state(1, 200), Bytes::from_static(b"one"));
        // Even a lone update must drain without another enqueue.
        tokio::time::timeout(Duration::from_secs(1), queue.gather(Duration::from_secs(30))).await.unwrap();
        out.dense(false);
        assert_eq!(queue.batch_size(), BATCH);
    }

    #[tokio::test]
    async fn a_full_burst_wakes_the_sender_without_leaking_into_the_next_one() {
        let queue = Shared::default();
        let push = |id| queue.enqueue(state(id, 200), Bytes::from_static(b"s"));
        push(0);
        let ready = queue.gather(Duration::from_secs(30));
        tokio::pin!(ready);
        assert!(tokio::time::timeout(TURN, &mut ready).await.is_err());
        for i in 1..BATCH { push(i as u32); }
        tokio::time::timeout(Duration::from_secs(1), ready).await.unwrap();
        // A batch already present at subscription also goes immediately.
        tokio::time::timeout(Duration::from_secs(1), queue.gather(Duration::from_secs(30))).await.unwrap();
        *queue.waiting.lock().unwrap() = Queues::default();
        for _ in 0..BATCH { push(0); }
        assert!(tokio::time::timeout(TURN, queue.gather(Duration::from_secs(30))).await.is_err());
        tokio::time::timeout(Duration::from_secs(1), queue.gather(TURN)).await.unwrap();
    }

    #[test]
    fn datagrams_share_only_the_header_that_fits_in_this_turn() {
        let mut room = 0;
        assert_eq!(wire_cost(&mut room, 47), 82);
        assert_eq!(wire_cost(&mut room, 47), 50);
        assert_eq!(wire_cost(&mut room, 1065), 1068);
        assert_eq!(room, 0);
        assert_eq!(wire_cost(&mut room, 47), 82);
        assert_eq!(wire_cost(&mut room, 1300), 1335);
        assert_eq!(room, 0);
    }

    #[test]
    fn only_busy_long_paths_with_headroom_shorten_the_gather_timer() {
        let start = Instant::now();
        let rtt = Duration::from_millis(155);
        let fast = 280_000.0;
        for (delay, speed, blocked) in [(rtt, fast, true), (rtt, 120_000.0, false), (TURN, fast, false)] {
            let mut c = Crowd::new(start);
            c.players = 500;
            c.update(start + TURN, rtt, fast, false);
            assert_eq!(c.interval(start + TURN, GATHER), GATHER);
            let now = start + Crowd::WINDOW;
            c.update(now, rtt, fast, false);
            assert_eq!(c.interval(now, GATHER), Duration::from_millis(1));
            assert_eq!(c.interval(now, Duration::ZERO), Duration::ZERO);
            assert_eq!(c.interval(now + Crowd::WINDOW, GATHER), GATHER);
            c.update(now + TURN, delay, speed, blocked);
            assert_eq!(c.interval(now + TURN, GATHER), GATHER);
            c.players = 200;
            c.update(now + TURN + Crowd::WINDOW, rtt, fast, false);
            assert_eq!(c.interval(now + TURN + Crowd::WINDOW, GATHER), GATHER);
        }
    }

    #[test]
    fn it_takes_its_share_and_no_more() {
        let now = Instant::now();
        let mut a = Allowed { at: now, bytes: 0.0 };
        let mut sent = 0.0;
        for turn in 1..=200 {
            a.refill(now + TURN * turn, 1_000_000.0);
            sent += std::mem::take(&mut a.bytes);
        }
        assert!((740_000.0..=760_000.0).contains(&sent), "{sent}");
        a.refill(now + Duration::from_secs(60), 1_000_000.0);
        assert!(a.bytes <= 22_500.0, "a quiet time is not saved up");
    }

    #[test]
    fn change_key_keeps_seat_and_boarding_transitions_without_widening_the_queue() {
        use crate::boarding::{Boarding, Phase};
        use crate::proto::{PlayerState, Sit};
        let mut state = PlayerState::default();
        let standing = said(&state);
        state.sit = Some(Sit { hash: 0, at: [0.0; 3], heading: 0.0 });
        let seated = said(&state);
        state.down = true;
        let both = said(&state);
        state.sit = None;
        let down = said(&state);
        let distinct = std::collections::HashSet::from([standing, seated, both, down]);
        assert_eq!(distinct.len(), 4);
        state.down = false;
        let way = Boarding { phase: Phase::Enter, seat: -1, car: 73, start: 7 };
        state.boarding = Some(way);
        let entering = said(&state);
        assert_ne!(standing, entering);
        state.boarding = Some(Boarding { start: 99, ..way });
        assert_eq!(entering, said(&state));
        for next in [Boarding { car: 74, ..way }, Boarding { seat: 0, ..way },
                     Boarding { phase: Phase::Leave, ..way }] {
            state.boarding = Some(next);
            assert_ne!(entering, said(&state));
        }
        assert!(std::mem::size_of::<Kind>() <= 48);
    }

    #[test]
    fn said_distinguishes_absent_all_off_and_active_lights() {
        use crate::proto::{VehicleLights, light_flags};
        let absent = PlayerState { vehicle: 1, ..Default::default() };
        let all_off = PlayerState { lights: Some(VehicleLights::default()), ..absent };
        let on = PlayerState {
            lights: Some(VehicleLights { flags: light_flags::HEADLIGHTS, siren: 0 }),
            ..absent
        };
        assert_ne!(said(&absent), said(&all_off));
        assert_ne!(said(&all_off), said(&on));
    }
}
