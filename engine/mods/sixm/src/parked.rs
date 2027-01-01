//! Empty cars, shared with the people (`npcs`): a game shares those in the
//! spots it is in charge of, as vehicle objects marked [`PARKED_TAG`], and
//! clears its own elsewhere. Sitting in one takes it over like any shared car
//! ([`crate::objects`]).

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod, Vector3, game};
use larp_net::{Client, ObjectKind, PARKED_TAG, View};

use crate::{objects, puppets, world};

/// The most parked cars we share at once.
const MOST: usize = 80;
/// Shared within this (m) of our player.
const SHARE: f32 = larp_net::server::RELEVANT;
const NEW_PER_SCAN: usize = 4;
/// The most of our own cleared in one look.
const CLEAR_MOST: usize = 10;
/// NextM: the most of those only we have, in one look (`npcs::leftover`).
const LEFT_MOST: usize = 3;
const PENDING_WAIT: Duration = Duration::from_secs(5);
/// Keep one grant while its owner is still by the car, even when alone.
const BY_CAR: f32 = 25.0;

#[derive(Default)]
struct Parked {
    next_tag: u32,
    pending: HashMap<u32, (Guid, Instant, u64, [f32;3])>,
    /// Cars our player has sat in: never cleared.
    used: HashSet<String>,
    last_used: Option<(u32, Guid)>,
    /// NextM: cars someone of the street just got out of, and when: shared first.
    left: Vec<(Guid, Instant)>,
    /// NextM: cars the server would not have from us, until then.
    refused: Vec<(Guid, Instant)>,
}

static PARKED: Mutex<Option<Parked>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Parked) -> R) -> R {
    f(PARKED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Parked::default))
}

/// Drop connection-scoped handle claims. Preserve the tag counter across reconnects.
pub fn clear() {
    with(|s| { s.pending.clear(); s.used.clear(); s.last_used = None; s.left.clear(); s.refused.clear(); });
}

/// NextM: how long a car just left goes before the others.
const LEFT_FOR: Duration = Duration::from_secs(30);
/// NextM: places over [`MOST`] for cars just left or got into.
const LEFT_OVER: usize = 10;
/// NextM: how long a car the server refused is not offered again.
const REFUSED_FOR: Duration = Duration::from_secs(10);

/// NextM: the driver of `car` got out (or lies dead in it): the others lost
/// it with him, so it is shared before any other empty car.
pub(crate) fn left(car: Guid) {
    with(|s| {
        s.left.retain(|(g, at)| *g != car && at.elapsed() < LEFT_FOR);
        s.left.push((car, Instant::now()));
    });
}

/// NextM: the server refused our share `tag`: the car is not waited for.
pub(crate) fn refused(tag: u32) {
    with(|s| if let Some((g, ..)) = s.pending.remove(&tag) {
        s.refused.retain(|(_, until)| *until > Instant::now());
        s.refused.push((g, Instant::now() + REFUSED_FOR));
    });
}

/// NextM: whether a car just left may be shared: it stands, and nobody lives
/// at its wheel. People still in the back do not keep it from the others.
fn left_ready(speed: Option<f32>, wheel: Option<Option<Guid>>, dead: impl FnOnce(Guid) -> bool) -> bool {
    speed.is_some_and(|v| (0.0..=0.35).contains(&v)) && match wheel {
        Some(None) => true,
        Some(Some(who)) => dead(who),
        None => false,
    }
}

/// NextM: not shared yet, and the game's own.
fn unshared(m: &Mod, g: Guid) -> bool {
    !objects::is_object(g) && !puppets::is_puppet(g) && !crate::is_ours(g) && !pending_car(g) && !crate::traffic::holds(g)
        && world::exists(m, g)
        && m.call(n::IS_ENTITY_A_MISSION_ENTITY, &Args::new().guid(g)).is_some_and(|r| !r.bool())
}

fn left_car(m: &Mod, g: Guid) -> bool {
    unshared(m, g)
        && game::player_ped(m).and_then(|p| world::vehicle_of(m, p)) != Some(g)
        && left_ready(m.call(n::GET_ENTITY_SPEED, &Args::new().guid(g)).map(|r| r.float()),
            world::seat_occupant(m, g, -1), |who| world::is_dead(m, who))
}

fn offer(m: &Mod, client: &Client, g: Guid, model: u64, c: Vector3) {
    let tag = with(|s| {
        s.next_tag = (s.next_tag + 1) & !PARKED_TAG;
        let tag = s.next_tag | PARKED_TAG;
        s.pending.insert(tag, (g, Instant::now(),model,[c.x,c.y,c.z]));
        tag
    });
    client.share(ObjectKind::Vehicle, model, [c.x, c.y, c.z], world::heading(m, g).unwrap_or(0.0), tag);
}

/// NextM, every tick: our player walks to the door of a car nobody shares. It
/// is shared now, not once they drive it: the others can only show the way in
/// at a car they have (`crate::board_phase`).
pub(crate) fn approach(m: &Mod, client: &Client, view: &View, player: Guid, here: Vector3, seen: &dyn Fn(Vector3) -> bool) {
    if game::in_any_vehicle(m, player) != Some(false)
        || !m.call(n::IS_PED_GETTING_INTO_A_VEHICLE, &Args::new().guid(player)).is_some_and(|r| r.bool()) { return; }
    let Some(g) = m.call(n::GET_VEHICLE_PED_IS_ENTERING, &Args::new().guid(player).int(0)).map(|r| r.guid()).filter(|g| g.is_some()) else { return };
    if with(|s| s.refused.iter().any(|(car, until)| *car == g && *until > Instant::now())) || !unshared(m, g) { return; }
    let (Some(model), Some(c)) = (world::model_of(m, g).filter(|&x| x != 0), game::coords(m, g)) else { return };
    if c.distance(here) > 15.0 || !seen(c) || crate::flight::rails(m, model) || !left_car(m, g) { return; }
    let mine = view.objects.values().filter(|o| o.kind == ObjectKind::Vehicle && o.tag & PARKED_TAG != 0 && !o.is_moving_street() && Some(o.owner) == view.id).count();
    if mine + with(|s| s.pending.len()) >= MOST + LEFT_OVER { return; }
    offer(m, client, g, model, c);
    m.log("parked: the car our player walks to is shared now");
}

/// NextM: the game's own boat of `model` moored at `at`, if one is here, waits to
/// become the shared one (`crate::left_cars`).
pub(crate) fn moored_is(m: &Mod, model: u64, at: Vector3) {
    let own = crate::pool::vehicles().unwrap_or_default().into_iter()
        .filter(|g| world::model_of(m, *g) == Some(model) && !crate::left_cars::holds(*g) && empty_car(m, *g))
        .filter_map(|g| Some((g, game::coords(m, g)?.distance(at))))
        .filter(|(_, far)| *far <= crate::left_cars::OBJECT_REACH)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let Some((g, _)) = own else { return };
    m.call(n::SET_ENTITY_AS_MISSION_ENTITY, &Args::new().guid(g).bool(true).bool(true));
    if crate::left_cars::keep(m, g, model, crate::left_cars::UNSHARED_FOR, false) {
        m.log("parked: the boat moored here is the shared one now");
    }
}

pub enum Claim { Bound(Guid), Defer, Reject }
fn matches_request(model:u64, pos:[f32;3], grant_model:u64, grant_pos:[f32;3]) -> bool {
    model != 0 && model == grant_model && pos == grant_pos
}
pub fn claim(m:&Mod, tag:u32, model:u64, pos:[f32;3]) -> Claim {
    let Some((g,_,asked,at))=with(|s| s.pending.get(&tag).copied()) else {return Claim::Reject};
    // Compare original request metadata, not the car's current position:
    // a player may already have entered and driven it away.
    if !matches_request(asked,at,model,pos) { return Claim::Reject }
    match world::existence(m,g) {
        Some(false)=>return Claim::Reject,
        None=>return Claim::Defer,
        Some(true)=>{}
    }
    match world::model_of(m,g) {
        None|Some(0)=>Claim::Defer,
        Some(actual) if actual==model=>{with(|s|s.pending.remove(&tag));Claim::Bound(g)}
        _=>Claim::Reject,
    }
}
pub fn pending_car(g:Guid)->bool { with(|s|s.pending.values().any(|(car,..)|*car==g)) }
/// Every tick: remembers what our player sits in.
pub fn note_used(m: &Mod, player: Guid) {
    if let Some(v) = world::vehicle_of(m, player) {
        // The object can be granted after we got in. Remember the exact
        // binding so a later use of the same handle cannot inherit it.
        if with(|s| s.last_used.is_some_and(|(_, g)| g == v)) { return; }
        let last = objects::object_id_for_vehicle(v).map(|id| (id, v));
        with(|s| {
            s.used.insert(v.to_string());
            s.last_used = last;
        });
    }
}

/// A stationary car of the game's own with every seat confirmed empty,
/// that nothing of ours claims. An unreadable native is not proof.
/// Cars a save put there count too: another player's save differs.
pub(crate) fn protected_car(g: Guid) -> bool {
    with(|s| s.used.contains(&g.to_string()) || s.pending.values().any(|(p, ..)| *p == g))
}

fn empty_car(m: &Mod, g: Guid) -> bool {
    !objects::is_object(g)
        && !crate::traffic::holds(g)
        && !puppets::is_puppet(g)
        && !crate::is_ours(g)
        && !protected_car(g)
        && world::exists(m, g)
        // A clone on its way or a mission vehicle is not ours to take.
        && m.call(n::IS_ENTITY_A_MISSION_ENTITY, &Args::new().guid(g)).is_some_and(|r| !r.bool())
        && stationary_and_unoccupied(m, g)
}

fn stationary_and_unoccupied(m: &Mod, g: Guid) -> bool {
    parked_and_empty(
            m.call(n::GET_ENTITY_SPEED, &Args::new().guid(g)).map(|r| r.float()),
            m.call(n::GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS, &Args::new().guid(g)).map(|r| r.int()),
            |seat| world::seat_occupant(m, g, seat),
        )
}

fn parked_and_empty(
    speed: Option<f32>,
    passengers: Option<i32>,
    seat: impl FnMut(i32) -> Option<Option<Guid>>,
) -> bool {
    let Some(count) = passengers.and_then(crate::world::capped_passengers) else { return false };
    if !speed.is_some_and(|speed| (0.0..=0.35).contains(&speed)) { return false; }
    let mut seat = seat;
    (-1..count).all(|index| seat(index) == Some(None))
}

fn keep_empty(quiet: bool, reported: Vector3, used: Option<Vector3>, here: Option<Vector3>, seen: &dyn Fn(Vector3) -> bool) -> bool {
    !quiet && (seen(used.unwrap_or(reported)) || used.zip(here).is_some_and(|(car, owner)| car.distance(owner) <= BY_CAR))
}

/// From the population's tick. `together`: someone is near enough to share
/// with; `ours_at`: whether a spot is in our charge; `seen`: whether another
/// player is near enough to see it.
pub fn scan(m: &Mod, client: &Client, view: &View, together: bool, quiet: bool, ours_at: &dyn Fn(Vector3) -> bool, seen: &dyn Fn(Vector3) -> bool, covered: &dyn Fn(u64, Vector3) -> bool, shared_vehicle_spot: &dyn Fn(Vector3) -> bool, left_over: &dyn Fn(Vector3) -> bool) {
    let last = with(|s| {
        s.pending.retain(|_, (_, at, ..)| at.elapsed() < PENDING_WAIT);
        s.last_used
    });
    let here = game::player_ped(m).and_then(|p| game::coords(m, p));
    let mine: Vec<_> = view
        .objects
        .values()
        .filter(|o| o.kind == ObjectKind::Vehicle && o.tag & PARKED_TAG != 0 && !o.is_moving_street() && Some(o.owner) == view.id)
        .collect();
    // Ours that no one needs: off the list, the car staying here.
    for &o in &mine {
        let p = view.object_states.get(&o.id).map_or(o.pos, |s| s.0.pos);
        // Our own states aren't echoed. After a drive the grant can still
        // say where we first shared the car. Once removed, a used car is
        // protected from the ordinary scan and wouldn't be shared again.
        let used = last.and_then(|(id, g)| {
            if quiet || id != o.id || !o.claims_local_parked(o.owner, view.street_session)
                || !objects::grant_ready(o, g) || world::existence(m, g) != Some(true)
                || o.model == 0 || world::model_of(m, g) != Some(o.model) { return None; }
            game::coords(m, g).filter(|c| c.x.is_finite() && c.y.is_finite() && c.z.is_finite())
        });
        // Scope loss alone is not retirement: the original owner can still be
        // driving a car marked PARKED_TAG. Absence of a local handle is not
        // evidence that the car is empty, either; objects::tick handles loss.
        // `quiet`: none of ours is shared (a race without traffic, a server
        // without ambient life).
        if !keep_empty(quiet, Vector3::new(p[0], p[1], p[2]), used, here, seen)
            && objects::seat_vehicle(o.id).is_some_and(|g| world::existence(m, g) == Some(true) && stationary_and_unoccupied(m, g))
        {
            client.remove_object(o.id);
        }
    }
    if !together {
        return;
    }
    let mut have = mine.len() + with(|s| s.pending.len());
    let mut added = 0;
    let mut cleared = 0;
    let mut left = 0;
    // Nearest first: what the cap leaves out is the farthest.
    let here = here.unwrap_or_default();
    let mut all: Vec<(f32, Guid, Vector3)> = crate::pool::vehicles().unwrap_or_default().into_iter().filter_map(|g| game::coords(m, g).map(|c| (c.distance(here), g, c))).collect();
    // NextM: cars just left first, then the nearest.
    let just_left: Vec<Guid> = with(|s| {
        s.left.retain(|(_, at)| at.elapsed() < LEFT_FOR);
        s.left.iter().map(|(g, _)| *g).collect()
    });
    all.sort_by(|a, b| just_left.contains(&b.1).cmp(&just_left.contains(&a.1)).then(a.0.total_cmp(&b.0)));
    for (far, g, c) in all {
        if far > SHARE { continue; }
        let first = just_left.contains(&g) && left_car(m, g);
        // Moored boats stay each game's own: neither shared nor retired as
        // a duplicate. A boat spot makes a new boat as soon as its boat is
        // deleted, so a follower's retired duplicate came straight back, was
        // shared in turn, and the leader's went the same way: kayaks and
        // cruisers were shared ~100 times in 3 minutes, back and forth, and
        // piled up as duplicates (2026-12-11). A boat someone drives goes
        // with its driver like any vehicle.
        // NextM: a train standing at a station is no parked car either (crate::trains).
        if world::model_of(m, g).is_some_and(|model| crate::flight::floats(m, model) || crate::flight::rails(m, model)) {
            continue;
        }
        if !first && (!empty_car(m, g) || world::model_of(m, g).is_some_and(|model| puppets::on_its_way(model, c))) {
            continue;
        }
        let Some(model) = world::model_of(m, g) else { continue };
        let duplicate = covered(model, c);
        let strict_follower = shared_vehicle_spot(c);
        let ours = ours_at(c);
        if strict_follower || !ours {
            // No model substitution. This path handles only fully verified
            // empty, non-mission cars with no local use or replication claim.
            if first && !empty_car(m, g) { continue; }
            if crate::npcs::can_retire_duplicate(strict_follower, ours, duplicate) && cleared < CLEAR_MOST && crate::npcs::clearing() {
                crate::npcs::delete_car(m, g);
                cleared += 1;
            } else if !duplicate && left < LEFT_MOST && crate::npcs::clearing() && left_over(c)
                && crate::npcs::leftover::unnoticed(far, m.call(n::IS_ENTITY_ON_SCREEN, &Args::new().guid(g)).map(|r| r.bool()))
            {
                // NextM: nobody else has this one, and the supplier's are here.
                crate::npcs::delete_car(m, g);
                left += 1;
            }
            continue;
        }
        if !seen(c) {
            continue;
        }
        if if first { have >= MOST + LEFT_OVER } else { have >= MOST || added >= NEW_PER_SCAN } {
            continue;
        }
        offer(m, client, g, model, c);
        have += 1;
        if !first { added += 1; }
    }
    if left > 0 {
        m.log(&format!("parked: {left} cars only we had taken away"));
    }
}

/// Cars of the game's own taken away for standing where a shared car is.
static SWEPT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The most taken away in one sweep.
const SWEEP_MOST: usize = 4;

/// One car per spot: of the cars of one model within a metre of each other
/// one stays (a shared one if there is), and the others of the game's own
/// (bound to no shared object, no script's, empty and still) go: the same
/// car twice. Who owns a shared one does not matter. Copies released to the game when the mod went (it has no ticks
/// left to delete them) stood beside the next session's copies: 8 to 15
/// cars doubled after each reload (2026-12-12). Boats stay each game's own
/// (see `scan`).
pub fn sweep_doubles(m: &Mod) {
    if !crate::npcs::sweeps_doubles() { return; }
    if !crate::story::free(m) { return; }
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return;
        }
        *last = Some(Instant::now());
    }
    let bound = objects::bound_vehicles();
    // Every car, the shared ones first: of two at one spot, the first kept.
    let mut cars: Vec<(Guid, u64, Vector3, bool)> = crate::pool::vehicles().unwrap_or_default().into_iter()
        .filter_map(|g| Some((g, world::model_of(m, g)?, game::coords(m, g)?, bound.contains(&g) || crate::traffic::holds(g)))).collect();
    cars.sort_by_key(|c| !c.3);
    let mut kept: Vec<(u64, Vector3)> = Vec::new();
    let mut swept = 0u32;
    for (g, model, at, is_bound) in cars {
        let twice = kept.iter().any(|(md, c)| *md == model && c.distance(at) < 1.0);
        if !twice || is_bound {
            kept.push((model, at));
            continue;
        }
        if swept as usize >= SWEEP_MOST || crate::flight::floats(m, model) || !empty_car(m, g) {
            continue;
        }
        crate::npcs::delete_car(m, g);
        swept += 1;
    }
    if swept > 0 {
        let all = SWEPT.fetch_add(swept, std::sync::atomic::Ordering::Relaxed) + swept;
        m.log(&format!("parked: {swept} cars standing in shared cars taken away ({all} in all)"));
    }    sweep_people(m);
}

static PEOPLE_SWEPT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// People the same way: a person of one of our copies' model standing in it
/// (within half a metre), nobody's and on foot, is a copy an earlier load
/// left behind. It is taken back and retired; the copy stays.
fn sweep_people(m: &Mod) {
    let player = game::player_ped(m);
    let mut ours: Vec<(u64, Vector3)> = Vec::new();
    let mut others: Vec<(Guid, u64, Vector3)> = Vec::new();
    for g in crate::pool::peds().unwrap_or_default() {
        if Some(g) == player || puppets::retired(g) {
            continue;
        }
        let (Some(model), Some(at)) = (world::model_of(m, g), game::coords(m, g)) else { continue };
        if puppets::is_puppet(g) || crate::objects::is_object(g) || crate::is_ours(g) {
            ours.push((model, at));
        } else {
            others.push((g, model, at));
        }
    }
    let mut swept = 0u32;
    for (g, model, at) in others {
        if swept as usize >= SWEEP_MOST {
            break;
        }
        if !ours.iter().any(|(md, c)| *md == model && c.distance(at) < 0.5)
            || m.call(n::IS_ENTITY_A_MISSION_ENTITY, &Args::new().guid(g)).is_some_and(|r| r.bool())
            || game::in_any_vehicle(m, g) != Some(false)
        {
            continue;
        }
        m.call(n::SET_ENTITY_AS_MISSION_ENTITY, &Args::new().guid(g).bool(true).bool(true));
        puppets::retire(m, g);
        swept += 1;
    }
    if swept > 0 {
        let all = PEOPLE_SWEPT.fetch_add(swept, std::sync::atomic::Ordering::Relaxed) + swept;
        m.log(&format!("parked: {swept} people standing in our copies taken away ({all} in all)"));
    }
}

/// `mod sixm peds`: the game's people, and those shown twice (the same
/// model within half a metre: one person twice).
pub fn peds_report(m: &Mod) -> String {
    let player = game::player_ped(m);
    let (mut total, mut puppets_n, mut mission) = (0, 0, 0);
    let mut seen: Vec<(u64, Vector3, Guid)> = Vec::new();
    let mut pairs = Vec::new();
    let what = |g: Guid| format!("{:08x} {}{}", g.high as u32,
        if puppets::is_puppet(g) { "p" } else { "-" },
        if m.call(n::IS_ENTITY_A_MISSION_ENTITY, &Args::new().guid(g)).is_some_and(|r| r.bool()) { " m" } else { "" });
    for g in crate::pool::peds().unwrap_or_default() {
        if Some(g) == player || !world::exists(m, g) {
            continue;
        }
        total += 1;
        if puppets::is_puppet(g) { puppets_n += 1; }
        if m.call(n::IS_ENTITY_A_MISSION_ENTITY, &Args::new().guid(g)).is_some_and(|r| r.bool()) { mission += 1; }
        let (Some(model), Some(at)) = (world::model_of(m, g), game::coords(m, g)) else { continue };
        if let Some((_, _, other)) = seen.iter().find(|(md, c, _)| *md == model && c.distance(at) < 0.5) {
            pairs.push(format!("[{} | {}]", what(*other), what(g)));
        }
        seen.push((model, at, g));
    }
    let doubled = pairs.len();
    pairs.truncate(6);
    format!("{total} people, {puppets_n} puppets or clones, {mission} a script's; {doubled} doubled (same model within 0.5 m){}{}\n{}",
        if pairs.is_empty() { "" } else { ": " }, pairs.join(" "), crate::leftovers::report())
}

/// `mod sixm vehicles`: what the game's vehicles are to us.
pub fn report(m: &Mod) -> String {
    let here = game::player_ped(m).and_then(|p| game::coords(m, p)).unwrap_or_default();
    let (mut total, mut exists, mut near, mut mission, mut moving, mut taken, mut empty) = (0, 0, 0, 0, 0, 0, 0);
    let mut seen: Vec<(u64, larp_mod_api::Vector3, Guid)> = Vec::new();
    let mut doubled = 0;
    let mut pairs = Vec::new();
    // What a car is to us: shared object id (or -), a script's (m), moving (v).
    let what = |g: Guid| format!("{}{}{}",
        crate::objects::object_id_for_vehicle(g).map_or("-".to_owned(), |id| id.to_string()),
        if m.call(n::IS_ENTITY_A_MISSION_ENTITY, &Args::new().guid(g)).is_some_and(|r| r.bool()) { " m" } else { "" },
        if world::speed(m, g) >= 0.3 { " v" } else { "" });
    for g in crate::pool::vehicles().unwrap_or_default() {
        total += 1;
        if !world::exists(m, g) {
            continue;
        }
        exists += 1;
        // The same model within a metre of another: one car shown twice.
        if let (Some(model), Some(at)) = (world::model_of(m, g), game::coords(m, g)) {
            if let Some((_, _, other)) = seen.iter().find(|(md, c, _)| *md == model && c.distance(at) < 1.0) {
                doubled += 1;
                if pairs.len() < 6 {
                    pairs.push(format!("[{} | {}]", what(*other), what(g)));
                }
            }
            seen.push((model, at, g));
        }
        if game::coords(m, g).is_some_and(|c| c.distance(here) < 150.0) {
            near += 1;
        }
        if m.call(n::IS_ENTITY_A_MISSION_ENTITY, &Args::new().guid(g)).is_some_and(|r| r.bool()) {
            mission += 1;
        } else if world::speed(m, g) >= 0.3 {
            moving += 1;
        } else if (-1..4).any(|seat| world::ped_in_seat(m, g, seat).is_some()) {
            taken += 1;
        } else {
            empty += 1;
        }
    }
    format!("{total} vehicles, {exists} exist, {near} within 150 m; {mission} a script's, {moving} moving, {taken} with someone in, {empty} empty; {doubled} doubled (same model within 1 m), {} taken away for doubling{}{}",
        SWEPT.load(std::sync::atomic::Ordering::Relaxed),
        if pairs.is_empty() { "" } else { ": " }, pairs.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_car_just_left_stays_shared_for_an_arrival_at_its_current_spot() {
        let old = Vector3::new(700., 0., 0.);
        let here = Some(Vector3::default());
        let car = Vector3::new(2., 0., 0.);
        // Drove away from the original share, got out alone, then a visitor arrived.
        assert!(keep_empty(false, old, Some(car), here, &|_| false));
        assert!(keep_empty(false, old, Some(car), Some(old), &|p| p == car));
        assert!(!keep_empty(false, old, Some(car), Some(old), &|p| p == old));
        assert!(!keep_empty(true, old, Some(car), here, &|_| true));
    }

    #[test]
    fn only_a_verified_used_car_near_its_owner_outlives_the_last_observer() {
        let here = Some(Vector3::default());
        let at = Vector3::new(25., 0., 0.);
        assert!(keep_empty(false, at, Some(at), here, &|_| false));
        for car in [None, Some(Vector3::new(25.1, 0., 0.)), Some(Vector3::new(f32::NAN, 0., 0.))] {
            assert!(!keep_empty(false, at, car, here, &|_| false));
        }
        assert!(!keep_empty(false, at, Some(at), None, &|_| false));
        assert!(keep_empty(false, at, None, None, &|p| p == at));
    }

    #[test]
    fn a_car_just_left_is_shared_once_nobody_lives_at_its_wheel() {
        let who = Guid { low: 9, high: 0 };
        assert!(left_ready(Some(0.0), Some(None), |_| false));
        assert!(left_ready(Some(0.0), Some(Some(who)), |g| g == who), "its driver lies dead in it");
        assert!(!left_ready(Some(0.0), Some(Some(who)), |_| false), "someone drives it");
        assert!(!left_ready(Some(5.0), Some(None), |_| false), "it still rolls");
        assert!(!left_ready(None, Some(None), |_| false) && !left_ready(Some(0.0), None, |_| true), "unread is no proof");
    }

    #[test]
    fn same_tag_is_not_proof_of_the_same_vehicle() {
        let a=[10.0,20.0,30.0];
        assert!(matches_request(4,a,4,a));
        assert!(!matches_request(4,a,5,a));
        assert!(!matches_request(4,a,4,[11.0,20.0,30.0]));
        assert!(!matches_request(0,a,0,a));
    }
    #[test]
    fn moving_unknown_or_occupied_cars_are_not_parked_candidates() {
        assert!(parked_and_empty(Some(0.1), Some(6), |_| Some(None)));
        assert!(!parked_and_empty(Some(4.0), Some(6), |_| Some(None)));
        assert!(!parked_and_empty(None, Some(6), |_| Some(None)));
        assert!(!parked_and_empty(Some(0.0), None, |_| Some(None)));
        assert!(!parked_and_empty(Some(0.0), Some(6), |seat| (seat != 4).then_some(None)));
        let occupant = Guid { low: 42, high: 0 };
        assert!(!parked_and_empty(Some(0.0), Some(6), |seat| Some((seat == 5).then_some(occupant))));
    }
}
