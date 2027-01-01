//! `health.down(on, opts?)`: our own player kept down by a script, on this
//! screen and on everyone else's. Asked per resource, or by the server's
//! `down` (the props' event, kind `("down", on, ragdoll)`), and let go when
//! the resource stops or fails to start, the connection ends, or FasterMP
//! unloads. A new character (a revive may give one) is kept down too.
//!
//! While down:
//! - **The others' screens.** Our state carries the `"DN01"` tag
//!   ([`larp_net::PlayerState::down`]). A game that reads it keeps its copy
//!   of us as if `flags::DEAD` were still set (not in a vehicle): the copy
//!   that fell stays down, and one of a player who was standing dies there
//!   and falls. Moved while down, the copy lying down follows (`down_copy`).
//!   When we are let up, the copy is made again where we are, as after a
//!   respawn.
//! - **The game's own respawn.** Nothing found pauses it: it brings a dead
//!   player back by itself about 6 to 8 s after the death, somewhere else
//!   (issue 356). So a death while down is taken back in place after
//!   [`REVIVE_AFTER`] (`health.revive`'s way), and asked again every
//!   [`REVIVE_AGAIN`] until it takes. Our own 5 s respawn waits as for a hold.
//!   The server hears the death and the return as always; our client scripts
//!   hear `own_died`, and `own_respawned` only once we are let up (FiveM's
//!   `playerSpawned` follows it, which death scripts take as the end).
//! - **The pose here.** With `ragdoll` (the default) our player is knocked
//!   over with the fight's fall for [`FALL_MS`] ([`crate::ragdoll`]'s rules:
//!   not in a car, not while a teleport runs). The next fall is asked for
//!   [`CHAIN_BEFORE`] before the last runs out, so there is no moment
//!   standing between two, and a fall the game refused is asked again after
//!   [`FALL_RETRY`]. After a death taken back, the first fall waits
//!   [`SETTLE`] and starts from no speed: the body is brought back standing
//!   on the ground under where it lay ([`stand_spot`]), not inside it (a fall
//!   started inside the ground threw the player up about 2.4 m). Without
//!   `ragdoll` the resource keeps its own pose (a lying clip with
//!   `anim.play`).
//! - **In a car.** Seated, there is no fall: the player stays in the seat
//!   with the controls kept (driving and getting out too), and the others'
//!   copies show the body dead in the seat. A death in a seat is taken back
//!   in that seat: the revive moves the player out of the car, so they are
//!   brought back standing on the ground beside it and put back in the same
//!   seat of the same car ([`RESEAT_FOR`], tried every [`RESEAT_RETRY`]).
//!   With the car gone, wrecked or the seat taken, they stay down beside it.
//!   (The revive used to stand them on the first surface under the seat: the
//!   car's roof.)
//! - **Let up.** Our own fall ends at once: the player stands on the ground
//!   under where they lay (a clear of the tasks and a move, as a teleport
//!   does to our own limp player; another's limp body is never ended, see
//!   `limp_guard`). The others' games make the copy again as soon as our
//!   state says we stand.
//! - **The controls.** Walking, sprinting, jumping, cover, the attacks,
//!   aiming, the weapon wheel, getting into cars and the use button are kept
//!   from the game each frame; in a car, driving and getting out.
//!
//! Only call on the game thread.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use larp_mod_api::{Guid, Mod, game};

/// The server's `down`, among the resources that ask.
pub(crate) const SERVER: &str = "sixm:server";
/// A death while down is taken back this long after it: the game's own
/// respawn came 6 to 8 s after a death in every run measured, and a revive
/// at 1.2 s held the player where they fell (issue 356).
pub(crate) const REVIVE_AFTER: Duration = Duration::from_secs(1);
/// A revive that did not take is tried again after this.
pub(crate) const REVIVE_AGAIN: Duration = Duration::from_millis(500);
/// How long each fall asks for: the longest `ped.ragdoll` allows.
pub(crate) const FALL_MS: i32 = 10_000;
/// How long one fall lasts.
pub(crate) const FALL_FOR: Duration = Duration::from_millis(FALL_MS as u64);
/// The next fall is asked for this long before the last runs out, while we
/// still lie: the game got the player up for 70 to 700 ms between two falls
/// asked only once the last had ended.
pub(crate) const CHAIN_BEFORE: Duration = Duration::from_millis(1_500);
/// A fall that did not start is asked for again after this (the fall's own
/// gate is half a second after one that did, shared with the scripts).
pub(crate) const FALL_RETRY: Duration = Duration::from_millis(200);
/// After a death taken back, the body is left this long before it falls.
pub(crate) const SETTLE: Duration = Duration::from_millis(400);
/// A body standing has its middle this high (m) over the ground; one lying
/// dead has it about this much lower.
const STAND: f32 = 1.0;
const LYING: f32 = 0.8;
/// The ground is looked for from this far above where the body lies, and
/// taken down to this far below it.
const LOOK_ABOVE: f32 = 1.5;
const LOOK_BELOW: f32 = 3.0;
/// After a death in a seat, putting the player back in it is tried this long...
pub(crate) const RESEAT_FOR: Duration = Duration::from_secs(3);
/// ...this often (seating is refused while the revived body still falls).
pub(crate) const RESEAT_RETRY: Duration = Duration::from_millis(250);
/// A dead body this far (m) from the car it sat in was thrown out of it: it
/// is taken back where it lies, not in the seat.
const SEAT_REACH: f32 = 5.0;
/// Beside a car: this far (m) out from its middle, on the seat's side.
const BESIDE: f32 = 2.2;

/// Kept from the game while down on foot.
pub(crate) const ON_FOOT: &[&str] = &[
    "input_move_ud",
    "input_move_lr",
    "input_move_up_only",
    "input_sprint",
    "jump",
    "input_cover",
    "attack",
    "aim",
    "punch",
    "grapple",
    "wheel",
    "enter",
    "input_context_a",
];
/// Kept from the game while down in a car.
pub(crate) const IN_CAR: &[&str] = &[
    "input_veh_accelerate",
    "input_veh_brake",
    "input_veh_move_lr",
    "input_veh_handbrake",
    "input_veh_exit",
    "enter",
    "attack",
    "aim",
];

/// What the game says this tick, for [`State::step`].
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Seen {
    /// Our character (none: loading).
    pub me: Option<Guid>,
    /// Dead this long (none: alive, or not read).
    pub dead_for: Option<Duration>,
    /// Falling or lying in a ragdoll now.
    pub ragdolled: bool,
    pub in_car: bool,
    /// Hung on someone (carried): no fall, it would fight the hold.
    pub held: bool,
    /// The car and seat (-1 the driver's) we sit in, when it can be read.
    pub seat: Option<Seat>,
}

/// A car and one of its seats (-1 the driver's).
pub(crate) type Seat = (Guid, i32);

/// A native call, an event or a log line [`State::step`] decides on; `tick` makes it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Act {
    /// Take the death back where we lie, or in the seat we died in.
    Revive { seat: Option<Seat> },
    /// Put our player back in the seat they died in.
    Reseat(Seat),
    /// Knock our player over for [`FALL_MS`]: from standing (`fresh`), or
    /// the next fall asked while the last still runs.
    Fall { fresh: bool },
    /// Let up while our fall runs: stand up on the ground now.
    GetUp,
    /// The controls kept from the game this frame.
    Keep(&'static [&'static str]),
    /// Our client scripts hear `own_down(on)`.
    Told(bool),
    /// Let up after a death taken back while down: our client scripts hear
    /// `own_respawned` now, as they did not when it was taken back.
    Back,
    Note(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Applied {
    ped: Guid,
    revived_at: Option<Instant>,
    /// When the last fall that started did.
    fell_at: Option<Instant>,
    /// When a fall was last asked for.
    tried_at: Option<Instant>,
    /// We were dead while down.
    died: bool,
    /// When we were first seen back after the last death taken back.
    back_at: Option<Instant>,
    /// The seat we were last seen in while down.
    seat: Option<Seat>,
    /// After a death taken back in a seat: that seat, since when it is
    /// asked for, and when it was last tried.
    reseat: Option<(Seat, Instant, Option<Instant>)>,
}

impl Applied {
    fn new(ped: Guid, died: bool) -> Self {
        Applied { ped, revived_at: None, fell_at: None, tried_at: None, died, back_at: None, seat: None, reseat: None }
    }
}

/// Who asks, each with whether they want the fall, and what is applied.
#[derive(Default)]
pub(crate) struct State {
    asked: BTreeMap<String, bool>,
    on: Option<Applied>,
    /// Why the last fall was refused, said once.
    refused: Option<&'static str>,
}

impl State {
    pub(crate) fn ask(&mut self, owner: &str, on: bool, ragdoll: bool) {
        if on {
            self.asked.insert(owner.to_owned(), ragdoll);
        } else {
            self.asked.remove(owner);
        }
    }

    /// Whether anyone keeps us down: what our state says.
    pub(crate) fn asked(&self) -> bool {
        !self.asked.is_empty()
    }

    /// The fall keeps us down unless one who asks keeps their own pose.
    fn ragdoll(&self) -> bool {
        self.asked.values().all(|r| *r)
    }

    pub(crate) fn idle(&self) -> bool {
        self.asked.is_empty() && self.on.is_none()
    }

    /// One tick, without the game.
    pub(crate) fn step(&mut self, seen: &Seen, now: Instant) -> Vec<Act> {
        let mut acts = Vec::new();
        if !self.asked()
            && let Some(a) = self.on.take()
        {
            acts.push(Act::Note("down: off".into()));
            acts.push(Act::Told(false));
            // Our own fall runs on: ended, standing on the ground.
            if a.fell_at.is_some() && seen.ragdolled && !seen.in_car && !seen.held && seen.dead_for.is_none() && seen.me == Some(a.ped) {
                acts.push(Act::GetUp);
            }
            // Still dead: the respawn to come is told as usual.
            if a.died && seen.dead_for.is_none() {
                acts.push(Act::Back);
            }
        }
        // Loading (no character): kept as it is until there is one.
        let Some(me) = seen.me.filter(|_| self.asked()) else {
            return acts;
        };
        let ragdoll = self.ragdoll();
        let a = match &mut self.on {
            // A new character (a revive may give one): still down, from now.
            Some(a) if a.ped != me => {
                acts.push(Act::Note("down: a new character, kept down".into()));
                *a = Applied::new(me, a.died);
                a
            }
            Some(a) => a,
            None => {
                acts.push(Act::Note(format!(
                    "down: on, {}",
                    if ragdoll {
                        "the fall keeps us down"
                    } else {
                        "the script's own pose"
                    }
                )));
                acts.push(Act::Told(true));
                self.on.insert(Applied::new(me, false))
            }
        };
        let since = |t: Option<Instant>, gap: Duration| {
            t.is_none_or(|t| now.saturating_duration_since(t) >= gap)
        };
        if seen.seat.is_some() {
            a.seat = seen.seat;
        }
        if let Some(dead_for) = seen.dead_for {
            a.died = true;
            a.back_at = None;
            a.fell_at = None;
            a.reseat = None;
            if dead_for >= REVIVE_AFTER && since(a.revived_at, REVIVE_AGAIN) {
                a.revived_at = Some(now);
                acts.push(Act::Revive { seat: a.seat });
            }
            return acts;
        }
        if a.died && a.back_at.is_none() {
            a.back_at = Some(now);
            // Taken back from a seat: put back in it.
            a.reseat = a.seat.map(|seat| (seat, now, None));
        }
        if seen.in_car {
            if a.reseat.take().is_some() {
                acts.push(Act::Note("down: back in the seat".into()));
            }
        } else if seen.held && a.reseat.is_some() {
            // Carried off before the seat was had: the carry decides now.
            a.reseat = None;
            a.seat = None;
            acts.push(Act::Note("down: carried before back in the seat; the seat is let go".into()));
        } else if let Some((seat, from, tried)) = a.reseat {
            // Out of the car, waiting for the seat: no fall meanwhile.
            if now.saturating_duration_since(from) >= RESEAT_FOR {
                a.reseat = None;
                a.seat = None;
                // Lying beside the car from now: it settles first.
                a.back_at = Some(now);
                acts.push(Act::Note("down: the seat could not be taken back; kept down beside the car".into()));
            } else {
                acts.push(Act::Keep(ON_FOOT));
                if since(tried, RESEAT_RETRY) {
                    a.reseat = Some((seat, from, Some(now)));
                    acts.push(Act::Reseat(seat));
                }
                return acts;
            }
        } else {
            // Up and out of the car (got out, pulled out): not seated now.
            a.seat = None;
        }
        acts.push(Act::Keep(if seen.in_car { IN_CAR } else { ON_FOOT }));
        if !ragdoll || seen.in_car || seen.held || !since(a.tried_at, FALL_RETRY) {
            return acts;
        }
        let settled = since(a.back_at, SETTLE);
        // The next fall while this one still runs; a new one once standing.
        let fall = if seen.ragdolled {
            a.fell_at
                .is_some_and(|t| now.saturating_duration_since(t) + CHAIN_BEFORE >= FALL_FOR)
                .then_some(Act::Fall { fresh: false })
        } else {
            settled.then_some(Act::Fall { fresh: true })
        };
        if let Some(fall) = fall {
            a.tried_at = Some(now);
            acts.push(fall);
        }
        acts
    }

    /// The seat asked for can't be had (the car gone or wrecked, the seat
    /// taken): kept down where we are, from `now`.
    pub(crate) fn seat_lost(&mut self, now: Instant) {
        if let Some(a) = &mut self.on {
            a.seat = None;
            // Already back and waiting for it: settled from now.
            if a.reseat.take().is_some() {
                a.back_at = Some(now);
            }
        }
    }

    /// Taken back out of the car (it was gone, or the body was thrown out):
    /// no seat to go back to.
    pub(crate) fn forget_seat(&mut self) {
        if let Some(a) = &mut self.on {
            a.seat = None;
        }
    }

    /// The fall asked for at `now` started.
    pub(crate) fn fell(&mut self, now: Instant) {
        self.refused = None;
        if let Some(a) = &mut self.on {
            a.fell_at = Some(now);
        }
    }
}

static STATE: Mutex<State> = Mutex::new(State {
    asked: BTreeMap::new(),
    on: None,
    refused: None,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `health.down(on, {ragdoll})` from `owner`'s script.
pub(crate) fn ask(owner: &str, on: bool, ragdoll: bool) {
    state().ask(owner, on, ragdoll);
}

/// `owner` stopped, or failed to start.
pub(crate) fn release(owner: &str) {
    ask(owner, false, true);
}

/// Whether `owner` keeps us down now.
#[cfg(test)]
pub(crate) fn asking(owner: &str) -> bool {
    state().asked.contains_key(owner)
}

/// Whether anyone keeps us down now (`health.is_down()`, and our state's `"DN01"`).
pub(crate) fn on() -> bool {
    state().asked()
}

/// One of the props' events: the server's `down`. Whether it was ours.
pub(crate) fn apply(args: &[serde_json::Value]) -> bool {
    match read(args) {
        None => false,
        Some(ask_for) => {
            if let Some((on, ragdoll)) = ask_for {
                ask(SERVER, on, ragdoll);
            }
            true
        }
    }
}

/// The props' event's arguments: not ours (None), or ours with what it asks
/// (none when it can't be read). The fall unless it says otherwise.
fn read(args: &[serde_json::Value]) -> Option<Option<(bool, bool)>> {
    if args.first().and_then(|v| v.as_str()) != Some("down") {
        return None;
    }
    Some(
        args.get(1)
            .and_then(|v| v.as_bool())
            .map(|on| (on, args.get(2).and_then(|v| v.as_bool()).unwrap_or(true))),
    )
}

/// The connection ended: the server's down state goes.
pub(crate) fn clear() {
    release(SERVER);
}

/// Once a frame.
pub(crate) fn tick(m: &Mod) {
    if state().idle() {
        return;
    }
    let me = game::player_ped(m);
    let in_car = me.is_some_and(|g| game::in_any_vehicle(m, g) == Some(true));
    let seat = me.filter(|_| in_car).and_then(|g| {
        let car = crate::world::vehicle_of(m, g)?;
        Some((car, i32::from(crate::world::seat_of(m, g, car)?)))
    });
    let seen = Seen {
        me,
        dead_for: crate::combat::dead_for(),
        ragdolled: me.is_some_and(|g| crate::world::is_ragdoll(m, g)),
        in_car,
        held: crate::player_attach::me_held(),
        seat,
    };
    let acts = state().step(&seen, Instant::now());
    for act in acts {
        match act {
            Act::Revive { seat } => {
                // In a seat: standing beside the car, then put back in it
                // (the ground under a seat is the roof). Thrown out of the
                // car, or none: on the ground where we lie, not inside it.
                let near = |car: Guid| {
                    let (body, at) = (me.and_then(|g| game::coords(m, g)), game::coords(m, car));
                    body.zip(at).is_some_and(|(b, c)| {
                        let (x, y, z) = (b.x - c.x, b.y - c.y, b.z - c.z);
                        (x * x + y * y + z * z).sqrt() <= SEAT_REACH
                    })
                };
                let seat = seat.filter(|(car, _)| crate::world::exists(m, *car) && near(*car));
                let at = match seat {
                    Some((car, index)) => beside(m, car, index),
                    None => me.and_then(|g| stand_spot(m, g)),
                };
                if !crate::combat::revive(m, at) {
                    m.log("down: the revive in place did not take; tried again");
                } else if let Some(seat) = seat {
                    m.log(&format!("down: died in seat {} of a car; taken back beside it, to be put back in", seat.1));
                    reseat(m, seat);
                } else {
                    state().forget_seat();
                }
            }
            Act::Reseat(seat) => reseat(m, seat),
            Act::Fall { fresh } => {
                let Some(ped) = me else { continue };
                let took = if fresh {
                    // From no speed: what is left of the revive's push would
                    // throw the body.
                    crate::world::set_velocity(m, ped, larp_mod_api::Vector3::new(0.0, 0.0, 0.0));
                    let req = crate::ragdoll::Request { ms: FALL_MS, push: None };
                    crate::ragdoll::call_game(m, &req)
                } else if crate::tp::pending() {
                    Err("moving")
                } else if crate::world::trigger_nm_ragdoll(m, ped, FALL_MS, FALL_MS) {
                    Ok(())
                } else {
                    Err("no native")
                };
                match took {
                    Ok(()) => state().fell(Instant::now()),
                    Err(why) => {
                        let mut s = state();
                        if why != "busy" && s.refused != Some(why) {
                            m.log(&format!("down: the fall was refused: {why}"));
                        }
                        s.refused = Some(why);
                    }
                }
            }
            Act::GetUp => {
                if let Some(ped) = me {
                    get_up(m, ped);
                }
            }
            Act::Keep(names) => crate::control_actions::keep(m, names),
            Act::Told(on) => crate::resources::own_down(on),
            Act::Back => crate::resources::own_respawned(),
            Act::Note(line) => m.log(&line),
        }
    }
}

/// Our player back in `seat`, if it can be had; otherwise kept down where
/// they stand (the car gone or wrecked, the seat taken by another).
fn reseat(m: &Mod, (car, index): Seat) {
    let Some(ped) = game::player_ped(m) else { return };
    let usable = crate::world::exists(m, car)
        && m.call(larp_mod_api::natives::IS_ENTITY_DEAD, &larp_mod_api::Args::new().guid(car)).is_some_and(|r| !r.bool());
    let taken = crate::world::seat_occupant(m, car, index).is_some_and(|who| who.is_some_and(|g| g != ped));
    if !usable || taken {
        state().seat_lost(Instant::now());
        m.log(&format!(
            "down: seat {index} can't be taken back ({}); kept down beside the car",
            if usable { "taken" } else { "the car is gone or wrecked" }
        ));
        return;
    }
    // Refused while the revived body still falls: tried again (RESEAT_RETRY).
    let _ = crate::world::put_in(m, ped, car, index);
}

/// Where we stand beside `car`, out from `seat`'s side (the driver's and
/// the second row's left on the left), on the ground there.
fn beside(m: &Mod, car: Guid, seat: i32) -> Option<larp_mod_api::Vector3> {
    let side = if seat_on_left(seat) { -BESIDE } else { BESIDE };
    let at = m
        .call(
            larp_mod_api::natives::GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS,
            &larp_mod_api::Args::new().guid(car).vector(larp_mod_api::Vector3::new(side, 0.0, 0.0)),
        )?
        .vector();
    Some(stand_spot_at(m, at))
}

/// Seats -1 (the driver's), 1, 3...: on the car's left.
pub(crate) fn seat_on_left(seat: i32) -> bool {
    seat % 2 != 0
}

/// Where our body stands up from lying at `ped`'s place: on the ground under
/// it ([`stand_z`]).
fn stand_spot(m: &Mod, ped: Guid) -> Option<larp_mod_api::Vector3> {
    Some(stand_spot_at(m, game::coords(m, ped)?))
}

fn stand_spot_at(m: &Mod, here: larp_mod_api::Vector3) -> larp_mod_api::Vector3 {
    let mut z = [f32::NAN; 8];
    let mut normal = larp_mod_api::Aligned16([0.0f32; 8]);
    let from = larp_mod_api::Vector3::new(here.x, here.y, here.z + LOOK_ABOVE);
    let found = m
        .call(
            larp_mod_api::natives::GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD,
            &larp_mod_api::Args::new().vector(from).ptr(z.as_mut_ptr()).ptr(normal.as_mut_ptr()),
        )
        .is_some_and(|r| r.bool());
    larp_mod_api::Vector3::new(here.x, here.y, stand_z(here.z, found.then_some(z[0])))
}

/// The height a body lying with its middle at `z` stands at: [`STAND`] over
/// the ground found under it, or, with none found near (nothing loaded, the
/// body already inside it), [`LYING`] over where it lies.
pub(crate) fn stand_z(z: f32, ground: Option<f32>) -> f32 {
    match ground.filter(|g| g.is_finite() && *g <= z + LOOK_ABOVE && *g >= z - LOOK_BELOW && g.abs() >= 0.1) {
        Some(g) => g + STAND,
        None => z + LYING,
    }
}

/// Our own fall ends now, standing on the ground under us. Our own player
/// only: `limp_guard` leaves our own limp body to us, as a teleport must.
fn get_up(m: &Mod, ped: Guid) {
    let at = stand_spot(m, ped);
    crate::world::stop(m, ped);
    if let Some(at) = at {
        let _ = crate::world::set_coords_no_offset(m, ped, at);
    }
    m.log(&format!("down: let up, the fall ended; standing at {}", at.map_or("our place".into(), |a| a.to_string())));
}

/// FasterMP unloading: nothing is kept in the game (a fall ends by itself).
pub(crate) fn unload() {
    let mut s = state();
    s.asked.clear();
    s.on = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: Guid = Guid { low: 1, high: 1 };
    const OTHER: Guid = Guid { low: 2, high: 1 };

    /// Carried (an attach, the game's own carry): no fall at all, nor one
    /// ended when let up; it would fight the hold.
    #[test]
    fn a_player_carried_while_down_is_never_knocked_over() {
        let (mut s, t) = (State::default(), Instant::now());
        s.ask("res", true, true);
        assert!(has(&s.step(&alive(), t), &FRESH));
        s.fell(t);
        let held = Seen { held: true, ..lying() };
        for tick in 1..400u64 {
            let acts = s.step(&held, t + ms(50 * tick));
            assert!(!has(&acts, &FRESH) && !has(&acts, &NEXT), "{acts:?}");
        }
        s.ask("res", false, true);
        assert!(!has(&s.step(&held, t + Duration::from_secs(21)), &Act::GetUp));
    }

    fn alive() -> Seen {
        Seen {
            me: Some(ME),
            ..Seen::default()
        }
    }

    fn dead(for_ms: u64) -> Seen {
        Seen {
            dead_for: Some(Duration::from_millis(for_ms)),
            ..alive()
        }
    }

    fn has(acts: &[Act], want: &Act) -> bool {
        acts.contains(want)
    }

    fn told(acts: &[Act]) -> Vec<bool> {
        acts.iter()
            .filter_map(|a| {
                if let Act::Told(on) = a {
                    Some(*on)
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn nothing_happens_until_someone_asks() {
        let mut s = State::default();
        assert!(s.idle() && !s.asked());
        assert!(
            s.step(&dead(5_000), Instant::now()).is_empty(),
            "the usual respawn is left alone"
        );
    }

    const FRESH: Act = Act::Fall { fresh: true };
    const NEXT: Act = Act::Fall { fresh: false };

    fn lying() -> Seen {
        Seen {
            ragdolled: true,
            ..alive()
        }
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_standing_player_is_knocked_over_and_kept_lying() {
        let (mut s, t) = (State::default(), Instant::now());
        s.ask("res", true, true);
        assert!(s.asked());
        let acts = s.step(&alive(), t);
        assert_eq!(told(&acts), [true]);
        assert!(has(&acts, &FRESH) && has(&acts, &Act::Keep(ON_FOOT)));
        s.fell(t);
        // Falling: nothing more is asked, the controls are still kept.
        let acts = s.step(&lying(), t + Duration::from_secs(2));
        assert_eq!(acts, [Act::Keep(ON_FOOT)]);
        // In a car: the car's controls, and no fall.
        let in_car = Seen {
            in_car: true,
            ..alive()
        };
        assert_eq!(
            s.step(&in_car, t + Duration::from_secs(3)),
            [Act::Keep(IN_CAR)]
        );
    }

    /// The player was seen standing for 70 to 700 ms between two falls:
    /// the next was only asked once the last had ended. Now it is asked
    /// while still lying, and the player never stands in between.
    #[test]
    fn falls_follow_one_another_with_no_moment_standing() {
        let (mut s, t) = (State::default(), Instant::now());
        s.ask("res", true, true);
        assert!(has(&s.step(&alive(), t), &FRESH));
        s.fell(t);
        let mut last = t;
        // A minute lying, a tick each 50 ms: the player is never standing,
        // and the next fall comes before each one runs out.
        for tick in 1..1_200u64 {
            let now = t + ms(50 * tick);
            let acts = s.step(&lying(), now);
            assert!(!has(&acts, &FRESH), "lying: no fall from standing");
            if has(&acts, &NEXT) {
                let since = now - last;
                assert!(since + CHAIN_BEFORE >= FALL_FOR, "not too early: {since:?}");
                assert!(since < FALL_FOR, "before the last ran out: {since:?}");
                s.fell(now);
                last = now;
            }
        }
        assert!(last > t + Duration::from_secs(50), "falls went on all along");
    }

    #[test]
    fn a_fall_that_did_not_start_is_asked_for_again_soon() {
        let (mut s, t) = (State::default(), Instant::now());
        s.ask("res", true, true);
        assert!(has(&s.step(&alive(), t), &FRESH));
        // Refused (not told `fell`): again after FALL_RETRY, not each frame.
        assert!(!has(&s.step(&alive(), t + ms(16)), &FRESH));
        assert!(has(&s.step(&alive(), t + FALL_RETRY), &FRESH));
        // The next one while lying, refused too: asked again while lying.
        s.fell(t + FALL_RETRY);
        let due = t + FALL_RETRY + FALL_FOR - CHAIN_BEFORE;
        assert!(has(&s.step(&lying(), due), &NEXT));
        assert!(has(&s.step(&lying(), due + FALL_RETRY), &NEXT));
        // Ran out anyway: up for a frame at most, knocked over at once.
        assert!(has(&s.step(&alive(), due + FALL_RETRY * 2), &FRESH));
    }

    /// Let up while the fall runs: it ends now (it ran on for its 10 s, and
    /// the copy elsewhere waited for the landing with no body at all).
    #[test]
    fn let_up_ends_our_fall_at_once() {
        let (mut s, t) = (State::default(), Instant::now());
        s.ask("res", true, true);
        s.step(&alive(), t);
        s.fell(t);
        s.ask("res", false, true);
        let acts = s.step(&lying(), t + Duration::from_secs(3));
        assert_eq!(acts, [Act::Note("down: off".into()), Act::Told(false), Act::GetUp]);
        assert!(s.idle());
        // Up already, in a car, or never knocked over by us: nothing to end.
        for seen in [alive(), Seen { in_car: true, ..lying() }] {
            let mut s = State::default();
            s.ask("res", true, true);
            s.step(&alive(), t);
            s.fell(t);
            s.ask("res", false, true);
            assert!(!has(&s.step(&seen, t + ms(100)), &Act::GetUp), "{seen:?}");
        }
        let mut s = State::default();
        s.ask("res", true, false);
        s.step(&lying(), t);
        s.ask("res", false, true);
        assert!(!has(&s.step(&lying(), t + ms(100)), &Act::GetUp), "the script's own pose");
    }

    /// The first fall after the revive in place threw the player up about
    /// 2.4 m, 0.2 to 0.3 s after it: the body is left to settle first.
    #[test]
    fn the_first_fall_after_a_revive_waits_for_the_body_to_settle() {
        let (mut s, t) = (State::default(), Instant::now());
        s.ask("res", true, true);
        s.step(&dead(100), t);
        assert_eq!(s.step(&dead(1_000), t + ms(900)), [Act::Revive { seat: None }]);
        let back = t + ms(950);
        assert!(!has(&s.step(&alive(), back), &FRESH));
        assert!(!has(&s.step(&alive(), back + SETTLE - ms(1)), &FRESH));
        assert!(has(&s.step(&alive(), back + SETTLE), &FRESH));
    }

    #[test]
    fn a_body_stands_on_the_ground_under_where_it_lies() {
        // Found under it: its middle STAND over the ground.
        assert_eq!(stand_z(2.9, Some(2.2)), 2.2 + STAND);
        // Lying 1.2 m inside the ground: the ground above it is found.
        assert_eq!(stand_z(1.0, Some(2.2)), 2.2 + STAND);
        // Nothing near (nothing loaded, a roof far up): up from where it lies.
        for none in [None, Some(f32::NAN), Some(0.0), Some(9.0), Some(-5.0)] {
            assert_eq!(stand_z(2.9, none), 2.9 + LYING, "{none:?}");
        }
    }

    #[test]
    fn a_death_while_down_is_taken_back_in_place_before_the_games_respawn() {
        let (mut s, t) = (State::default(), Instant::now());
        s.ask("res", true, true);
        let acts = s.step(&dead(100), t);
        assert_eq!(told(&acts), [true]);
        assert!(
            !has(&acts, &Act::Revive { seat: None }) && !has(&acts, &FRESH),
            "the dead are not knocked over"
        );
        assert!(!has(&acts, &Act::Keep(ON_FOOT)));
        assert_eq!(s.step(&dead(999), t + Duration::from_millis(899)), []);
        assert_eq!(
            s.step(&dead(1_000), t + Duration::from_millis(900)),
            [Act::Revive { seat: None }]
        );
        // Not taken yet: again after REVIVE_AGAIN, well before 6 s.
        assert_eq!(s.step(&dead(1_200), t + Duration::from_millis(1_100)), []);
        assert_eq!(
            s.step(&dead(1_400), t + Duration::from_millis(1_400)),
            [Act::Revive { seat: None }]
        );
        assert!(REVIVE_AFTER + REVIVE_AGAIN * 4 < Duration::from_secs(6));
        // Back: knocked over where we are, once settled.
        s.step(&alive(), t + Duration::from_millis(1_500));
        assert!(has(
            &s.step(&alive(), t + Duration::from_millis(1_500) + SETTLE),
            &FRESH
        ));
        // Let up: now our scripts hear the respawn they were not told of.
        s.ask("res", false, true);
        let acts = s.step(&alive(), t + Duration::from_secs(30));
        assert_eq!(
            acts,
            [Act::Note("down: off".into()), Act::Told(false), Act::Back]
        );
    }

    const CAR: Guid = Guid { low: 9, high: 2 };
    const SEAT: Seat = (CAR, 0);

    fn seated(seen: Seen) -> Seen {
        Seen { in_car: true, seat: Some(SEAT), ..seen }
    }

    /// Down in a car: on the victim's own screen the body ended up on the
    /// car's roof (the revive stood it on the first surface under the seat,
    /// and took it out of the seat). Now it goes back in the same seat.
    #[test]
    fn a_death_in_a_seat_is_taken_back_in_that_seat_with_no_fall() {
        let (mut s, t) = (State::default(), Instant::now());
        s.ask("res", true, true);
        // Seated and down: the car's controls, never a fall.
        assert_eq!(told(&s.step(&seated(alive()), t)), [true]);
        assert_eq!(s.step(&seated(alive()), t + ms(500)), [Act::Keep(IN_CAR)]);
        // Shot in the seat: taken back in it.
        s.step(&seated(dead(100)), t + ms(600));
        assert_eq!(s.step(&seated(dead(1_000)), t + ms(1_500)), [Act::Revive { seat: Some(SEAT) }]);
        // The revive took us out of the car: the seat is asked for again,
        // every RESEAT_RETRY, and no fall meanwhile.
        let back = t + ms(1_550);
        let acts = s.step(&alive(), back);
        assert_eq!(acts, [Act::Keep(ON_FOOT), Act::Reseat(SEAT)]);
        assert_eq!(s.step(&alive(), back + ms(100)), [Act::Keep(ON_FOOT)]);
        let acts = s.step(&alive(), back + RESEAT_RETRY + SETTLE);
        assert_eq!(acts, [Act::Keep(ON_FOOT), Act::Reseat(SEAT)], "no fall while the seat is asked for");
        // Back in the seat: kept there, still no fall.
        let acts = s.step(&seated(alive()), back + ms(900));
        assert_eq!(acts, [Act::Note("down: back in the seat".into()), Act::Keep(IN_CAR)]);
        for tick in 1..100u64 {
            let acts = s.step(&seated(alive()), back + ms(900 + 50 * tick));
            assert_eq!(acts, [Act::Keep(IN_CAR)]);
        }
        // Let up seated: nothing to end, no get-up out of the seat.
        s.ask("res", false, true);
        let acts = s.step(&seated(alive()), back + Duration::from_secs(20));
        assert_eq!(acts, [Act::Note("down: off".into()), Act::Told(false), Act::Back]);
    }

    #[test]
    fn a_seat_that_cant_be_had_leaves_us_down_beside_the_car() {
        let t = Instant::now();
        let died_in_seat = |s: &mut State| {
            s.ask("res", true, true);
            s.step(&seated(alive()), t);
            s.step(&seated(dead(1_000)), t + ms(1_000));
            assert!(has(&s.step(&alive(), t + ms(1_100)), &Act::Reseat(SEAT)));
        };
        // Never got back in: given up after RESEAT_FOR, then the fall once settled.
        let mut s = State::default();
        died_in_seat(&mut s);
        let end = t + ms(1_100) + RESEAT_FOR;
        let acts = s.step(&alive(), end);
        assert!(acts.contains(&Act::Note("down: the seat could not be taken back; kept down beside the car".into())), "{acts:?}");
        assert!(!has(&acts, &FRESH) && !has(&acts, &Act::Reseat(SEAT)));
        assert!(!has(&s.step(&alive(), end + SETTLE - ms(1)), &FRESH));
        assert!(has(&s.step(&alive(), end + SETTLE), &FRESH));
        // The car gone or the seat taken: at once.
        let mut s = State::default();
        died_in_seat(&mut s);
        let lost = t + ms(1_200);
        s.seat_lost(lost);
        assert!(!has(&s.step(&alive(), lost + ms(100)), &Act::Reseat(SEAT)));
        assert!(has(&s.step(&alive(), lost + SETTLE), &FRESH));
        // A next death on foot is taken back where we lie.
        s.step(&dead(100), lost + ms(1_000));
        assert_eq!(s.step(&dead(1_000), lost + ms(2_000)), [Act::Revive { seat: None }]);
        // Found lost at the revive itself, before we are back: no seat asked for.
        let mut s = State::default();
        s.ask("res", true, true);
        s.step(&seated(dead(1_000)), t);
        s.seat_lost(t + ms(10));
        let acts = s.step(&alive(), t + ms(100));
        assert!(!acts.iter().any(|a| matches!(a, Act::Reseat(_))), "{acts:?}");
        assert!(has(&s.step(&alive(), t + ms(100) + SETTLE), &FRESH));
    }

    #[test]
    fn a_player_who_left_the_car_is_not_put_back_in_it() {
        let (mut s, t) = (State::default(), Instant::now());
        s.ask("res", true, true);
        s.step(&seated(alive()), t);
        // Pulled out (or got out before being kept down), then died on foot.
        s.step(&alive(), t + ms(100));
        s.step(&dead(100), t + ms(200));
        assert_eq!(s.step(&dead(1_000), t + ms(1_200)), [Act::Revive { seat: None }]);
        // Back on foot: no seat asked for, the fall once settled.
        let acts = s.step(&alive(), t + ms(1_300));
        assert!(!acts.iter().any(|a| matches!(a, Act::Reseat(_))), "{acts:?}");
        assert!(has(&s.step(&alive(), t + ms(1_300) + SETTLE), &FRESH));
        // Taken back without the seat (the car gone, or thrown out): none asked.
        let mut s = State::default();
        s.ask("res", true, true);
        s.step(&seated(dead(1_000)), t);
        s.forget_seat();
        assert!(!s.step(&alive(), t + ms(100)).iter().any(|a| matches!(a, Act::Reseat(_))));
    }

    /// Carried off (the game's own carry) before the seat was had: the seat
    /// is let go, and the carry's no-fall rule holds.
    #[test]
    fn a_carry_before_the_seat_lets_the_seat_go() {
        let (mut s, t) = (State::default(), Instant::now());
        s.ask("res", true, true);
        s.step(&seated(dead(1_000)), t);
        assert!(has(&s.step(&alive(), t + ms(100)), &Act::Reseat(SEAT)));
        let held = Seen { held: true, ..alive() };
        let acts = s.step(&held, t + ms(400));
        assert!(acts.contains(&Act::Note("down: carried before back in the seat; the seat is let go".into())), "{acts:?}");
        assert!(!acts.iter().any(|a| matches!(a, Act::Reseat(_) | Act::Fall { .. })), "{acts:?}");
        // Put down later: no seat asked for, the fall once settled.
        let acts = s.step(&alive(), t + ms(5_000));
        assert!(!acts.iter().any(|a| matches!(a, Act::Reseat(_))), "{acts:?}");
    }

    #[test]
    fn the_drivers_side_is_the_left() {
        assert!(seat_on_left(-1) && seat_on_left(1) && seat_on_left(3));
        assert!(!seat_on_left(0) && !seat_on_left(2));
    }

    #[test]
    fn let_up_while_still_dead_leaves_the_respawn_to_be_told_as_usual() {
        let (mut s, t) = (State::default(), Instant::now());
        s.ask("res", true, true);
        s.step(&dead(100), t);
        s.ask("res", false, true);
        assert_eq!(
            s.step(&dead(300), t),
            [Act::Note("down: off".into()), Act::Told(false)]
        );
    }

    #[test]
    fn a_script_that_keeps_its_own_pose_gets_no_fall() {
        let (mut s, t) = (State::default(), Instant::now());
        s.ask("server", true, true);
        s.ask("res", true, false);
        let acts = s.step(&alive(), t);
        assert!(!has(&acts, &FRESH) && has(&acts, &Act::Keep(ON_FOOT)));
        assert!(acts.contains(&Act::Note("down: on, the script's own pose".into())));
        // That one lets go: the fall comes back.
        s.ask("res", false, true);
        assert!(has(
            &s.step(&alive(), t + Duration::from_secs(1)),
            &FRESH
        ));
    }

    #[test]
    fn down_ends_with_the_last_who_asked_and_outlasts_a_new_character() {
        let (mut s, t) = (State::default(), Instant::now());
        s.ask("a", true, true);
        s.ask("b", true, true);
        assert_eq!(told(&s.step(&alive(), t)), [true]);
        s.ask("a", false, true);
        assert!(told(&s.step(&alive(), t)).is_empty(), "b still asks");
        s.ask("b", false, true);
        let acts = s.step(&alive(), t);
        assert_eq!(acts, [Act::Note("down: off".into()), Act::Told(false)]);
        assert!(s.idle());
        // Loading (no character): kept, and applied once there is one.
        s.ask("a", true, true);
        assert!(s.step(&Seen::default(), t).is_empty());
        assert_eq!(told(&s.step(&alive(), t)), [true]);
        // Another character (a revive may give one): still down, knocked over again.
        let other = Seen {
            me: Some(OTHER),
            ..Seen::default()
        };
        let acts = s.step(&other, t + Duration::from_millis(100));
        assert!(told(&acts).is_empty() && has(&acts, &FRESH), "{acts:?}");
        assert!(s.asked());
    }

    #[test]
    fn the_servers_down_comes_in_the_props_event() {
        let mut s = State::default();
        // Through the same rules as `apply`, without the shared state.
        assert!(!apply_to(
            &mut s,
            &[serde_json::json!("other"), serde_json::json!(true)]
        ));
        assert!(apply_to(
            &mut s,
            &[
                serde_json::json!("down"),
                serde_json::json!(true),
                serde_json::json!(false)
            ]
        ));
        assert_eq!(s.asked.get(SERVER), Some(&false));
        assert!(apply_to(
            &mut s,
            &[serde_json::json!("down"), serde_json::json!(true)]
        ));
        assert_eq!(s.asked.get(SERVER), Some(&true), "ragdoll unless said");
        assert!(apply_to(
            &mut s,
            &[serde_json::json!("down"), serde_json::json!(false)]
        ));
        assert!(!s.asked());
    }

    fn apply_to(s: &mut State, args: &[serde_json::Value]) -> bool {
        read(args)
            .map(|ask| {
                if let Some((on, ragdoll)) = ask {
                    s.ask(SERVER, on, ragdoll)
                }
            })
            .is_some()
    }
}
