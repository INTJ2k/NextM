//! Car damage, the same in every game: body health, broken windows and
//! doors, and the owner's wreck state.
//!
//! Whoever sends a car's state (its driver, or the owner of a shared car)
//! puts the damage in [`PlayerState::aim`], which a car's state has no other
//! use for; every copy is brought to it. What our player does to a copy goes
//! to its owner as an impact.
//!
//! A copy is never set below [`replica_body`]'s floor, so when it becomes
//! our own car the last owner's body health is written on it once
//! ([`inherit`]): a handover does not mend the car. Only a body sent by the
//! owner just before us is written, and a write the game refuses is tried
//! again a few times.
//!
//! Not sent: dents (no way to read them), tyres (this game's native list has
//! no call to read or burst one), and engine health (what the game reads
//! back does not follow from what is set; checked live).

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, game, natives as n};
use larp_net::{PlayerState, flags};

use crate::world;

pub(crate) mod tools;
#[cfg(test)]
mod condition_tests;

pub(crate) fn alive(m: &Mod, car: Guid) -> bool {
    world::exists(m, car) && m.call(n::IS_ENTITY_DEAD, &Args::new().guid(car)).is_some_and(|r| !r.bool())
}

pub(crate) fn fixed(m: &Mod, car: Guid) -> bool {
    m.call(n::SET_VEHICLE_FIXED, &Args::new().guid(car)).is_some()
}

const WINDOWS: u8 = 8;
/// Broken doors carried on the wire in [`Damage::parts`] (bits `8..=13`,
/// keeping bit 14 free for [`EXPLODED`]).
pub(crate) const DAMAGE_DOORS: u8 = 6;
/// In [`Damage::parts`]: windows from bit 0, broken doors from bit 8.
const DOORS_AT: u32 = 8;
const EXPLODED: u32 = 1 << 14;
/// In a copy's [`Car::broken`] only, never sent: its owner sent a body below
/// [`WHOLE`], so the copy may have dents. Dents can't be read or sent, so
/// this is what lets a repair the owner makes reach a copy that has no broken
/// window or door (#1480).
const DENTED: u32 = 1 << 15;
/// Body health (0 to 1) that counts as whole.
const WHOLE: f32 = 0.99;
/// Always set, so a state with no damage in it is told from an undamaged car.
const SENT: u32 = 1 << 16;
/// Parts are asked for this often (a call each); health every send.
const PARTS_EVERY: Duration = Duration::from_millis(500);
/// A repaired body that has not read whole after this long was hit again: what
/// it still reads broken then is damage.
const MENDS_WITHIN: Duration = Duration::from_secs(2);
/// Body health (0 to 1) a copy must lose to our player for it to count.
const HURT: f32 = 0.01;
/// Impacts carry whole numbers: body health in thousandths.
const THOUSANDTHS: f32 = 1000.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Damage {
    /// As the game reads it, 0 to 1.
    body: f32,
    parts: u32,
}

impl Damage {
    fn pack(self) -> [f32; 3] {
        [self.body, 0.0, (self.parts | SENT) as f32]
    }

    fn unpack(s: &PlayerState) -> Option<Damage> {
        // Its own field in a drive-by's state, else `aim` while not aiming.
        let [body, _, parts] = larp_net::drive_by::car_payload(s)?;
        let whole = parts.fract() == 0.0 && (SENT as f32..(2 * SENT) as f32).contains(&parts);
        (whole && (0.0..=1.0).contains(&body)).then(|| Damage {
            body,
            parts: parts as u32 & !SENT,
        })
    }
}

#[derive(Default)]
struct Car {
    /// Our car: its parts as last asked.
    parts: Option<(Instant, u32)>,
    /// A copy: the health it was last brought to, as the game reads it back.
    body: Option<f32>,
    broken: u32,
    /// Our car: the windows it still reads broken straight after a repair, so
    /// ones it does not have. A fresh car of some models reads two (`tools`).
    unrepairable: u32,
    /// Our car: repaired then, and its body did not read whole yet. The game
    /// mends it a moment after the call, so `unrepairable` is read once it
    /// does, in [`of`].
    mending: Option<Instant>,
    direct: Option<u64>,
    whole: Option<Window>,
    incoming: Option<Frame>,
    repaired: Option<Instant>,
    wanted: Option<Damage>,
    /// When it was last brought back from what it took here.
    healed: Option<Instant>,
    /// A copy: the body its owner last sent, below the copy's floor too.
    /// Written on the car once, when it is ours ([`inherit`]).
    inherit: Option<Inherit>,
    /// A copy: the ownership period it is in, as `objects` last saw it
    /// ([`owned_by`]).
    epoch: Option<u32>,
}

/// A body owed to the car when it becomes ours.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Inherit {
    body: f32,
    /// The ownership period it was sent in: only the grant that follows that
    /// one may write it ([`takes_over`]).
    epoch: Option<u32>,
    /// Writes the game refused so far.
    tries: u8,
    /// Not written again before this.
    next: Option<Instant>,
}

/// An inherited body is written this many times at most, this far apart,
/// when the game refuses it: each write costs the title memory
/// ([`set_body`]).
const INHERIT_TRIES: u8 = 3;
const INHERIT_RETRY: Duration = Duration::from_millis(250);

/// A copy is brought back to its owner's health at most this often.
const HEAL_EVERY: Duration = Duration::from_secs(2);
static SETS: AtomicU64 = AtomicU64::new(0);

/// `mod sixm damage`: how often a car's health was written.
pub fn report() -> String {
    let (cars, behind) = with(|c| (c.len(), c.values().filter(|c| c.healed.is_some()).count()));
    format!("{} cars followed, {behind} ever brought back, health written {} times", cars, SETS.load(Ordering::Relaxed))
}

static CARS: Mutex<Option<HashMap<Guid, Car>>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut HashMap<Guid, Car>) -> R) -> R {
    f(CARS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new))
}

pub fn clear() {
    with(|c| c.clear());
}

fn float(m: &Mod, native: u64, car: Guid) -> Option<f32> {
    m.call(native, &Args::new().guid(car)).map(|r| r.float())
}

fn body(m: &Mod, car: Guid) -> Option<f32> {
    float(m, n::GET_VEHICLE_BODY_HEALTH, car)
}

/// Makes the car's body read `want`. The game reads back 0.2 + 0.8 of what
/// is set (checked live).
///
/// Each call makes the title keep a 6 KB record (title+0x1D68D90), for good
/// as far as seen: only for a real change, and never every tick. A copy that
/// did not heal was set again each tick and the title ran out of memory
/// (its stop at title+0x22106E0 under this call, 2026-12-12).
fn set_body(m: &Mod, car: Guid, want: f32) {
    if reads(m, car, want) {
        return;
    }
    SETS.fetch_add(1, Ordering::Relaxed);
    m.call(n::SET_VEHICLE_BODY_HEALTH, &Args::new().guid(car).float(((want - 0.2) / 0.8).clamp(0.0, 1.0)));
}

/// Whether the car's body reads `want`.
fn reads(m: &Mod, car: Guid, want: f32) -> bool {
    body(m, car).is_some_and(|now| (now - want).abs() < HURT / 2.0)
}

fn exploded(m: &Mod, car: Guid) -> bool {
    m.call(n::IS_ENTITY_DEAD, &Args::new().guid(car)).is_some_and(|r| r.bool())
}

fn parts(m: &Mod, car: Guid) -> u32 {
    let mut p = 0;
    for w in 0..WINDOWS {
        if m.call(n::IS_VEHICLE_WINDOW_INTACT, &Args::new().guid(car).int(w.into())).is_some_and(|r| !r.bool()) {
            p |= 1 << w;
        }
    }
    for d in 0..DAMAGE_DOORS {
        if m.call(n::_IS_VEHICLE_DOOR_BROKEN, &Args::new().guid(car).int(d.into())).is_some_and(|r| r.bool()) {
            p |= 1 << (DOORS_AT + u32::from(d));
        }
    }
    p
}

/// The body a copy that became ours takes from its last owner: theirs, as
/// they sent it, unless it was a wreck (a wreck stays a wreck by its parts).
fn inherited(owner: Damage) -> Option<f32> {
    (owner.parts & EXPLODED == 0).then_some(owner.body)
}

/// Our car's damage, for [`PlayerState::aim`] of its state.
pub fn of(m: &Mod, car: Guid) -> [f32; 3] {
    let Some(body) = body(m, car) else { return [0.0; 3] };
    let mending = with(|c| c.get(&car).and_then(|c| c.mending)).map(|at| at.elapsed());
    let mended = mending.is_some_and(|age| age <= MENDS_WITHIN) && body >= tools::WHOLE_BODY;
    // Just mended: parts asked before that are the damaged car's.
    let kept = with(|c| c.get(&car).and_then(|c| c.parts).filter(|(at, _)| at.elapsed() < PARTS_EVERY))
        .filter(|_| !mended);
    let mut p = kept.map_or_else(
        || {
            let p = parts(m, car);
            with(|c| c.entry(car).or_default().parts = Some((Instant::now(), p)));
            p
        },
        |(_, p)| p,
    );
    if exploded(m, car) {
        p |= EXPLODED;
    }
    // Ownership resumed. Discard the replica's baseline and confirmation,
    // not its cooldown or terminal bit. Remember local parts on handover.
    with(|cars| {
        let c = cars.entry(car).or_default();
        (c.whole, c.body, c.wanted) = (None, None, None);
        if mended {
            c.unrepairable = p & tools::WINDOW_BITS;
        }
        if mended || mending.is_some_and(|age| age > MENDS_WITHIN) {
            c.mending = None;
        }
        (p, c.unrepairable) = sent_parts(p, c.unrepairable);
        c.broken = p | (c.broken & EXPLODED);
        p = c.broken;
    });
    Damage { body, parts: p }.pack()
}

/// The parts our car sends, and the windows it still lacks: a window that
/// read broken straight after our own repair is one the car doesn't have
/// (`tools`), so it isn't sent, or a copy of the car would never count as
/// repaired (#1480). Once it reads intact it leaves the mask, so breaking it
/// later is sent as damage.
fn sent_parts(parts: u32, lacks: u32) -> (u32, u32) {
    let lacks = lacks & parts;
    (parts & !lacks, lacks)
}

/// `objects`, each tick for a copy: the ownership period it is in, so a
/// body sent in an older one is not written on a later grant.
pub(crate) fn owned_by(car: Guid, epoch: u32) {
    with(|c| c.entry(car).or_default().epoch = Some(epoch));
}

/// Whether the grant in period `granted` follows the period `sent` a body
/// came from. Older servers send no period (0 throughout): taken as is.
fn takes_over(sent: Option<u32>, granted: u32) -> bool {
    if granted == 0 {
        return sent.is_none_or(|e| e == 0);
    }
    sent.is_some_and(|e| e.wrapping_add(1) == granted)
}

/// A copy just became our own car (`objects`, on its grant in ownership
/// period `epoch`): it takes its last owner's real body, once. A copy is
/// kept at 0.35 or more, so reading it would mend the car. A body sent
/// before another handover in between is dropped; a write the game refuses
/// is tried again a few times.
pub(crate) fn inherit(m: &Mod, car: Guid, epoch: u32) {
    let now = Instant::now();
    let Some(want) = with(|c| {
        let c = c.get_mut(&car)?;
        let want = c.inherit.take()?;
        if !takes_over(want.epoch, epoch) {
            return None;
        }
        if want.next.is_some_and(|next| now < next) {
            c.inherit = Some(want);
            return None;
        }
        Some(want)
    }) else { return };
    set_body(m, car, want.body);
    // The game can refuse the write.
    if !reads(m, car, want.body) && want.tries + 1 < INHERIT_TRIES {
        let again = Inherit { tries: want.tries + 1, next: Some(now + INHERIT_RETRY), ..want };
        with(|c| {
            // Unless a new body came meanwhile.
            let c = c.entry(car).or_default();
            if c.inherit.is_none() { c.inherit = Some(again); }
        });
    }
}

pub fn wrecked(s: &PlayerState) -> bool {
    Damage::unpack(s).is_some_and(|d| d.parts & EXPLODED != 0)
}

fn replica_body(d: Damage) -> f32 {
    // Do not propagate a lethal body value onto a local physics replica.
    if d.parts & EXPLODED != 0 { 0.35 } else { d.body.max(0.35) }
}

#[derive(Debug, Clone, Copy)]
struct Frame {
    source: (larp_net::EntityRef, u32, u32, u64, u32),
    driver: bool,
    gap_ms: u32,
    seq: u32,
    time: u32,
    at: Instant,
}

// Use receipt times of actual owner states, never the interpolator's ticks.
fn frame(view: &larp_net::View, entity: larp_net::EntityRef,
    latest: Option<&(PlayerState, Instant)>) -> Option<Frame> {
    let (s, at) = latest?;
    let (owner, epoch, gap_ms, driver) = match entity {
        larp_net::EntityRef::Player(id) => (id, 0, 500, true),
        larp_net::EntityRef::Object(id) => {
            if view.object_handoff.get(&id).is_some_and(|t| at.saturating_duration_since(*t) < PARTS_EVERY) {
                return None;
            }
            let o = view.objects.get(&id)?;
            // A stationary parked car publishes only once per second.
            let parked = o.kind == larp_net::ObjectKind::Vehicle && o.tag & larp_net::PARKED_TAG != 0;
            (o.owner, o.owner_epoch, if parked { 1500 } else { 500 }, o.kind == larp_net::ObjectKind::Ped)
        }
    };
    if owner == view.id? || !view.players.contains_key(&owner) { return None; }
    (owner != 0 && s.vehicle != 0 && whole_driver(s, driver)
        && at.elapsed() <= Duration::from_millis(if gap_ms == 1500 { 1500 } else { 250 }))
        .then_some(Frame { source: (entity, owner, epoch, s.vehicle, s.seat_parent), driver, gap_ms, seq: s.seq, time: s.time, at: *at })
}

fn whole_driver(s: &PlayerState, driver: bool) -> bool {
    let riding = flags::DRIVER | flags::IN_VEHICLE;
    (!driver || (s.seat == -1 && s.flags & (riding | flags::DEAD) == riding && s.seat_parent != larp_net::UNRESOLVED_SEAT_PARENT))
        && Damage::unpack(s).is_some_and(|d| d.parts == 0 && d.body >= WHOLE)
}

// Only the exact direct creation result, never a nearby candidate.
pub(crate) fn direct(g: Guid, model: u64) {
    with(|cars| cars.entry(g).or_default().direct = Some(model));
}

fn eligible(mission: Option<bool>, direct: bool, ours: impl FnOnce() -> Option<bool>) -> bool {
    mission == Some(false) || (mission == Some(true) && direct && ours() == Some(true))
}

// A seat change or rejected steering step must not leave proof for the next one.
pub(crate) struct Observation(Guid);

impl Drop for Observation {
    fn drop(&mut self) {
        with(|cars| if let Some(c) = cars.get_mut(&self.0) && c.incoming.take().is_some() { c.whole = None; });
    }
}

pub(crate) fn observe(car: Option<Guid>, view: &larp_net::View, entity: larp_net::EntityRef,
    history: &std::collections::VecDeque<(PlayerState, Instant)>) -> Option<Observation> {
    let car = car?;
    with(|cars| {
        let c = cars.get_mut(&car)?;
        if c.broken == 0 || c.broken & EXPLODED != 0 { return None; }
        // If even one intervening report contradicts the run or its start
        // has fallen out of history, start afresh at the newest sample.
        if let Some(w) = &c.whole {
            let last = w.last;
            let previous = history.iter().rposition(|(s, at)| *at == last.at && s.seq == last.seq && s.time == last.time);
            if previous.is_none_or(|i| history.iter().skip(i + 1).any(|(s, _)|
                (s.vehicle, s.seat_parent) != (last.source.3, last.source.4) || !whole_driver(s, last.driver))) {
                c.whole = None;
            }
        }
        c.incoming = frame(view, entity, history.back());
        if c.incoming.is_none() { c.whole = None; return None; }
        Some(Observation(car))
    })
}

struct Window { first: Frame, last: Frame }

impl Car {
    fn due(&mut self, damage: Option<Damage>, frame: Option<Frame>, now: Instant) -> bool {
        let old = self.whole.take();
        let Some(f) = frame else { return false };
        if self.broken == 0 || self.broken & EXPLODED != 0
            || !damage.is_some_and(|d| d.body >= WHOLE && d.parts == 0) { return false; }
        let first = if let Some(w) = old && f.source == w.last.source {
            if f.seq == w.last.seq && f.time == w.last.time { self.whole = Some(w); return false; }
            if f.seq > w.last.seq && f.time > w.last.time && f.time - w.last.time <= f.gap_ms
                && f.at > w.last.at && f.at.duration_since(w.last.at) <= Duration::from_millis(f.gap_ms.into()) {
                w.first
            } else { f }
        } else { f };
        self.whole = Some(Window { first, last: f });
        f.time - first.time >= 500 && f.at.duration_since(first.at) >= PARTS_EVERY
            && self.repaired.is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_secs(5))
    }
}

/// What a copy counts as broken after following `d`: its parts, and
/// [`DENTED`] once the owner's body has been below whole, until a repair.
fn copy_broken(broken: u32, d: Damage) -> u32 {
    broken | d.parts | if d.body < WHOLE { DENTED } else { 0 }
}

/// Brings our copy `car` to the damage in its sender's state `s`.
pub(crate) fn follow(m: &Mod, car: Guid, s: &PlayerState) {
    let damage = Damage::unpack(s);
    let now = Instant::now();
    let (was, mut broken, direct, due) = with(|cars| {
        let c = cars.entry(car).or_default();
        c.parts = None;
        let frame = c.incoming.take().filter(|f| (f.source.3, f.source.4) == (s.vehicle, s.seat_parent)
            && whole_driver(s, f.driver));
        (c.wanted, c.broken, c.direct == Some(s.vehicle), c.due(damage, frame, now))
    });
    let Some(d) = damage else { return };
    if broken & EXPLODED != 0 { return; }
    if due && !crate::story::must_switch(m, false) && crate::puppets::car_is_clear(m, car)
        && alive(m, car) && world::model_of(m, car) == Some(s.vehicle)
        && eligible(m.call(n::IS_ENTITY_A_MISSION_ENTITY, &Args::new().guid(car)).map(|r| r.bool()), direct,
            || m.call(n::DOES_ENTITY_BELONG_TO_THIS_SCRIPT, &Args::new().guid(car).bool(false)).map(|r| r.bool())) {
        with(|cars| cars.entry(car).or_default().repaired = Some(now));
        if fixed(m, car) {
            broken = 0;
            with(|cars| cars.entry(car).or_default().whole = None);
        }
    }
    if was == Some(d) && !(due && broken == 0) { return; }
    let new = d.parts & !broken;
    for w in 0..WINDOWS {
        if new & 1 << w != 0 && m.call(n::IS_VEHICLE_WINDOW_INTACT, &Args::new().guid(car).int(w.into())).is_some_and(|r| r.bool()) {
            m.call(n::REMOVE_VEHICLE_WINDOW, &Args::new().guid(car).int(w.into()));
        }
    }
    if new >> DOORS_AT & ((1 << DAMAGE_DOORS) - 1) != 0 {
        // A copy is kept from breaking; its doors come off only for this.
        m.call(n::SET_VEHICLE_CAN_BREAK, &Args::new().guid(car).bool(true));
        for door in 0..DAMAGE_DOORS {
            if new & 1 << (DOORS_AT + u32::from(door)) != 0 {
                m.call(n::SET_VEHICLE_DOOR_BROKEN, &Args::new().guid(car).int(door.into()).bool(false));
            }
        }
        m.call(n::SET_VEHICLE_CAN_BREAK, &Args::new().guid(car).bool(false));
    }
    // Show the damaged wreck without generating a second physics blast on
    // this client. Replica replacements can see the same terminal snapshot.
    set_body(m, car, replica_body(d));
    if d.parts & EXPLODED != 0 && broken & EXPLODED == 0 {
        crate::stats::event("ev=replica_wreck_no_blast".to_owned());
    }
    let read = body(m, car);
    with(|c| {
        let c = c.entry(car).or_default();
        let inherit = inherited(d).map(|body| Inherit { body, epoch: c.epoch, tries: 0, next: None });
        (c.wanted, c.body, c.broken, c.inherit) = (Some(d), read, copy_broken(broken, d), inherit);
    });
}

/// Health our player took off the copy `car` since last asked, to send its
/// owner; the copy is put back to the owner's.
pub fn taken(m: &Mod, car: Guid) -> Option<i32> {
    let (was, wanted) = with(|c| c.get(&car).map(|c| (c.body, c.wanted)))?;
    let (was, wanted) = (was?, wanted?);
    if wanted.parts & EXPLODED != 0 {
        return None;
    }
    let now = body(m, car)?;
    let lost = was - now;
    if lost < HURT {
        return None;
    }
    // Knocks the copy takes from being pushed along are not ours.
    let me = game::player_ped(m)?;
    let ours = world::damaged_by(m, car, me) || world::vehicle_of(m, me).is_some_and(|v| world::damaged_by(m, car, v));
    world::clear_damage(m, car);
    // From here on, only what it loses next counts, whether it heals or not.
    let heal = with(|c| {
        let c = c.get_mut(&car)?;
        c.body = Some(now);
        let due = c.healed.is_none_or(|at| at.elapsed() >= HEAL_EVERY);
        if due { c.healed = Some(Instant::now()) }
        Some(due)
    });
    if heal == Some(true) {
        set_body(m, car, replica_body(wanted));
        let read = body(m, car);
        with(|c| if let Some(c) = c.get_mut(&car) { c.body = read });
    }
    ours.then(|| (lost * THOUSANDTHS).round() as i32)
}

/// Another player took `damage` (thousandths) off our car's body.
pub fn hurt(m: &Mod, car: Guid, damage: i32) {
    if let Some(h) = body(m, car) {
        set_body(m, car, h - damage as f32 / THOUSANDTHS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_replica_snapshots_never_write_lethal_body_health() {
        let d = Damage { body: 0.0, parts: EXPLODED };
        assert_eq!(replica_body(d), 0.35);
        assert_eq!(replica_body(Damage { parts: 0, ..d }), 0.35);
        assert_eq!(replica_body(Damage { body: 0.7, parts: 0 }), 0.7);
        let state = PlayerState { aim: d.pack(), ..PlayerState::default() };
        assert!(wrecked(&state));
        assert!(!wrecked(&PlayerState::default()));
    }

    #[test]
    fn a_dented_copy_waits_for_a_repair_and_phantom_windows_are_not_sent() {
        // Only dented: nothing broken, but the body went down.
        assert_eq!(copy_broken(0, Damage { body: 0.6, parts: 0 }), DENTED);
        // Still known dented when the owner's body comes back up a little.
        assert_eq!(copy_broken(DENTED, Damage { body: 0.995, parts: 0 }), DENTED);
        assert_eq!(copy_broken(0, Damage { body: 1.0, parts: 0 }), 0);
        assert_eq!(copy_broken(0, Damage { body: 0.8, parts: 0b1 }), 0b1 | DENTED);
        // DENTED is never on the wire.
        assert_eq!(DENTED & (SENT | EXPLODED | ((1 << (DOORS_AT + u32::from(DAMAGE_DOORS))) - 1)), 0);
        // Windows 4 and 5 lacked after a repair: not sent while they read broken.
        assert_eq!(sent_parts(0b11_0000, 0b11_0000), (0, 0b11_0000));
        // A real broken window still goes out.
        assert_eq!(sent_parts(0b11_0001, 0b11_0000), (0b1, 0b11_0000));
        // Window 4 read intact: it leaves the mask, and breaking it is damage.
        assert_eq!(sent_parts(0b10_0000, 0b11_0000), (0, 0b10_0000));
        assert_eq!(sent_parts(0b11_0000, 0b10_0000), (0b1_0000, 0b10_0000));
        assert_eq!(sent_parts(0b1, 0), (0b1, 0));
    }

    #[test]
    fn damage_rides_in_a_cars_state() {
        let d = Damage { body: 0.625, parts: 0b101 | EXPLODED };
        let s = PlayerState { aim: d.pack(), ..PlayerState::default() };
        assert_eq!(Damage::unpack(&s), Some(d));
        // No damage sent, or a place aimed at, is not damage.
        assert_eq!(Damage::unpack(&PlayerState::default()), None);
        assert_eq!(Damage::unpack(&PlayerState { flags: flags::AIMING, ..s }), None);
        // A drive-by: the damage in its own field, read while the driver aims.
        let firing = PlayerState {
            aim: [9.0, 8.0, 7.0],
            vehicle_damage: Some(d.pack()),
            flags: flags::AIMING | flags::SHOOTING,
            ..s
        };
        assert_eq!(Damage::unpack(&firing), Some(d));
    }
}

#[test]
fn copy_requires_new_whole_states_from_one_owner_and_never_revives_a_wreck() {
    let t = Instant::now();
    let at = |ms| t + Duration::from_millis(ms);
    let f = |ms: u32, epoch| Some(Frame { source: (larp_net::EntityRef::Object(1), 2, epoch, 3, 0), driver: false,
        gap_ms: 500, time: ms, seq: ms, at: at(ms.into()) });
    let whole = Some(Damage { body: 0.99, parts: 0 });
    let mut c = Car { broken: 1, ..Default::default() };
    assert!(!c.due(whole, f(0, 1), t));
    assert!(!c.due(whole, f(0, 1), at(500)));
    assert!(!c.due(whole, f(500, 2), at(500)));
    assert!(!c.due(Some(Damage { body: 0.98, parts: 0 }), f(1000, 2), at(1000)));
    assert!(!c.due(whole, f(1100, 2), at(1100)));
    assert!(!c.due(whole, None, at(1500)));
    assert!(!c.due(whole, f(1600, 2), at(1600)));
    assert!(c.due(whole, f(2100, 2), at(2100)));
    c.repaired = Some(at(2100));
    c.broken = 0;
    assert!(!c.due(whole, f(2600, 2), at(2600)));
    c.broken = 1;
    assert!(!c.due(Some(Damage { body: 1., parts: 1 }), f(100, 2), at(2700)));
    assert!(!c.due(whole, f(2800, 2), at(2800)));
    assert!(!c.due(whole, f(3300, 2), at(3300)));
    assert!(!c.due(whole, f(6600, 2), at(6600)));
    assert!(c.due(whole, f(7100, 2), at(7100)));
    let parked = |ms| f(ms, 3).map(|f| Frame { gap_ms: 1500, ..f });
    assert!(!c.due(whole, parked(7200), at(7200)));
    assert!(!c.due(whole, parked(7200), at(8000)));
    assert!(c.due(whole, parked(8220), at(8220)));
    c.broken |= EXPLODED;
    assert!(!c.due(whole, parked(9240), at(9240)));
}

#[test]
fn retained_replica_needs_direct_proof_and_current_script_ownership() {
    for mission in [None, Some(false), Some(true)] {
        for direct in [false, true] {
            for ours in [None, Some(false), Some(true)] {
                assert_eq!(eligible(mission, direct, || ours), matches!((mission, direct, ours),
                    (Some(false), _, _) | (Some(true), true, Some(true))));
            }
        }
    }
    let mut s = PlayerState { seat: -1, aim: Damage { body: 1., parts: 0 }.pack(), ..Default::default() };
    assert!(whole_driver(&s, false) && !whole_driver(&s, true));
    s.flags = flags::DRIVER | flags::IN_VEHICLE;
    assert!(whole_driver(&s, true));
    s.seat = 0;
    assert!(!whole_driver(&s, true));
}
