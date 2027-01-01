//! The game's functions a FiveM script may call: ones that only look.
//!
//! The scripts come from a server, so nothing here trusts them. An entity is
//! a plain number to them (as in FiveM), known here by a table: a number this
//! resource was not given is no entity, and an entity is asked after before
//! anything else is asked about it. No address, guid or native hash crosses.
//!
//! The shapes are FiveM's: headings in degrees, 0 for nothing. A model is the
//! low 53 bits of the game's 64-bit hash, what a script's number can hold.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, Result4, Vector3, natives as n};
use larp_net::View;
use mlua::{Table, Value};
use sixm_script::{Vm, fivem::Info};

use crate::{pool, puppets};

const MODEL_BITS: u64 = (1 << 53) - 1;
/// Past this many, numbers whose entity is gone are forgotten.
const MANY: usize = 4096;
/// How long a line of sight holds (ms), the game's dearest answer here: up
/// to twice this, each pair its own, so they are not all asked in one frame.
const SIGHT: u64 = 350;
/// How far from the player a script sees entities, as on a FiveM server. The
/// game keeps far more cars than FiveM's game, most of them parked out of sight.
const REACH: f32 = 424.0;
/// The farthest a script's search looks.
const FAR: f32 = 1000.0;

/// FiveM's vehicle classes (`GetVehicleClass`) by the spawn list's headings.
/// The game's own class is not known yet: a model the police also drive
/// counts as theirs, whoever drives this one.
fn classes() -> &'static HashMap<u64, i32> {
    static ALL: OnceLock<HashMap<u64, i32>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut all = HashMap::new();
        for line in include_str!("../../../apps/sixm-server/resources/peds/vehicles.txt").lines() {
            let mut parts = line.split('|');
            let (Some(kind), Some(name), Some(model)) = (parts.next(), parts.next(), parts.next()) else { continue };
            let Ok(model) = u64::from_str_radix(model.trim(), 16) else { continue };
            let name = name.to_ascii_lowercase();
            let class = match kind {
                "Coupes & Sedans" => 1,
                "SUVs & Pickups" => 2,
                "Muscle" => 4,
                "Sports Classics" => 5,
                "Sports" => 6,
                "Super" => 7,
                "Motorcycles & Bicycles" => 8,
                "Off-Road" => 9,
                "Industrial & Utility" => 10,
                "Vans & Buses" => 12,
                "Boats" => 14,
                "Helicopters" => 15,
                "Planes" => 16,
                "Police & Service" if name.contains("taxi") => 17,
                "Police & Service" if name.contains("military") => 19,
                "Police & Service" => 18,
                _ if ["ambulance", "firetruk", "polmav", "riot", "brigade", "coastguard"].iter().any(|s| name.starts_with(s)) => 18,
                _ => 19,
            };
            let kept = all.entry(model).or_insert(class);
            // The police's word goes over a civilian heading.
            if class == 18 {
                *kept = 18;
            }
        }
        all
    })
}

#[derive(Default)]
struct Handles {
    last: u32,
    ids: HashMap<(u64, u64), u32>,
    guids: HashMap<u32, Guid>,
    models: HashMap<u64, u64>,
    sizes: HashMap<u64, [f32; 6]>,
    fuel: crate::fuel::Kept,
    /// The bone indices the game gave for an entity that is not a ped, so
    /// only an index it gave is asked about ([`Game::entity_bone`]).
    bones: std::collections::HashSet<(u64, u64, i32)>,
}

struct Game {
    m: Mod,
    handles: RefCell<Handles>,
    /// What the game answered, by function and arguments. FiveM's scripts ask
    /// the same thing over and over: a radar, thousands of times a sweep.
    said: RefCell<HashMap<(u64, [u64; 6]), Said>>,
    blips: RefCell<BlipHandles>,
    /// A resource's asks to run shared entities ([`Control`]).
    control: RefCell<Control>,
}

#[derive(Clone, Copy)]
struct Said {
    answer: Option<Result4>,
    frame: u64,
    at: Instant,
}

/// The game's frame, as the scripts see it: nothing moves within one.
static FRAME: AtomicU64 = AtomicU64::new(0);
/// Asked of the game, answered from memory, and the nanoseconds it took.
static ASKED: AtomicU64 = AtomicU64::new(0);
static REMEMBERED: AtomicU64 = AtomicU64::new(0);
static SPENT: AtomicU64 = AtomicU64::new(0);

/// A new frame: what the game answered may have changed.
pub fn new_frame() {
    FRAME.fetch_add(1, Relaxed);
}

/// What the scripts asked of the game since the last report.
pub fn report() -> String {
    let (asked, kept, ns) = (ASKED.swap(0, Relaxed), REMEMBERED.swap(0, Relaxed), SPENT.swap(0, Relaxed));
    format!("FiveM scripts asked the game {asked} times ({:.1} us each), {kept} more from memory", ns as f64 / 1000.0 / asked.max(1) as f64)
}

impl Game {
    /// What the game says, once a frame for the same question.
    fn ask(&self, native: u64, args: &Args) -> Option<Result4> {
        let mut key = (native, [0u64; 6]);
        let slots = args.slots();
        if slots.len() > key.1.len() {
            return self.m.call(native, args);
        }
        key.1[..slots.len()].copy_from_slice(slots);
        let frame = FRAME.load(Relaxed);
        if let Some(s) = self.said.borrow().get(&key) {
            let holds = match native {
                // What a thing is never changes.
                n::IS_ENTITY_A_VEHICLE | n::IS_ENTITY_A_PED | n::IS_ENTITY_AN_OBJECT | n::GET_ENTITY_MODEL => true,
                n::HAS_ENTITY_CLEAR_LOS_TO_ENTITY => s.at.elapsed() < Duration::from_millis(SIGHT + (key.1[2] >> 4) % SIGHT),
                _ => s.frame == frame,
            };
            if holds {
                REMEMBERED.fetch_add(1, Relaxed);
                return s.answer;
            }
        }
        let at = Instant::now();
        let answer = self.m.call(native, args);
        ASKED.fetch_add(1, Relaxed);
        SPENT.fetch_add(at.elapsed().as_nanos() as u64, Relaxed);
        let mut said = self.said.borrow_mut();
        if said.len() >= 1 << 14 {
            said.clear();
        }
        said.insert(key, Said { answer, frame, at });
        answer
    }

    fn of(&self, native: u64, g: Guid) -> Option<Result4> {
        self.ask(native, &Args::new().guid(g))
    }

    fn exists(&self, g: Guid) -> bool {
        g.is_some() && self.is(n::DOES_ENTITY_EXIST, g)
    }

    fn coords(&self, g: Guid) -> Option<Vector3> {
        self.ask(n::GET_ENTITY_COORDS, &Args::new().guid(g).bool(true)).map(|r| r.vector())
    }

    /// Which way `g` faces, in degrees from 0 to 360.
    fn heading(&self, g: Guid) -> Option<f32> {
        self.of(n::GET_ENTITY_HEADING, g).map(|r| r.float().to_degrees().rem_euclid(360.0))
    }

    /// Pitch, roll and yaw in degrees.
    fn rotation(&self, g: Guid) -> Option<Vector3> {
        let r = self.ask(n::GET_ENTITY_ROTATION, &Args::new().guid(g).int(2))?.vector();
        Some(degrees(r))
    }

    /// A camera's rotation (pitch, roll, yaw) in degrees, by the native `rot`.
    fn camera_rotation(&self, rot: u64) -> Option<Vector3> {
        Some(degrees(self.ask(rot, &Args::new().int(2))?.vector()))
    }

    /// What `g` hangs on, if anything.
    fn parent(&self, g: Guid) -> Option<Guid> {
        self.of(n::GET_ENTITY_ATTACHED_TO, g).map(|r| r.guid()).filter(|p| p.is_some())
    }

    fn rides(&self, ped: Guid) -> bool {
        self.ask(n::IS_PED_IN_ANY_VEHICLE, &Args::new().guid(ped).bool(false).bool(false).bool(false)).is_some_and(|r| r.bool())
    }

    /// How many passengers `vehicle` seats, or None when the game didn't answer.
    fn passenger_seats(&self, vehicle: Guid) -> Option<i32> {
        self.of(n::GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS, vehicle).map(|r| r.int().clamp(0, crate::world::MAX_PASSENGERS))
    }

    /// Who sits in `seat` (-1 the driver's): `Some(None)` when the game says
    /// nobody does, None for a seat the vehicle hasn't or when it didn't answer.
    fn in_seat(&self, vehicle: Guid, seat: i32) -> Option<Option<Guid>> {
        if seat < -1 || seat >= self.passenger_seats(vehicle).unwrap_or(0) {
            return None;
        }
        let g = self.ask(n::GET_PED_IN_VEHICLE_SEAT, &Args::new().guid(vehicle).int(seat))?.guid();
        Some(g.is_some().then_some(g))
    }

    /// The number for an entity: the same one while it lives.
    fn number(&self, g: Option<Guid>) -> u32 {
        let Some(g) = g.filter(|g| g.is_some()) else { return 0 };
        let mut h = self.handles.borrow_mut();
        if let Some(id) = h.ids.get(&(g.low, g.high)) {
            return *id;
        }
        if h.guids.len() >= MANY {
            let gone: Vec<(u32, Guid)> = h.guids.iter().filter(|(_, g)| !self.exists(**g)).map(|(i, g)| (*i, *g)).collect();
            for (i, g) in gone {
                h.guids.remove(&i);
                h.ids.remove(&(g.low, g.high));
                h.fuel.forget((g.low, g.high));
            }
            if h.guids.len() >= MANY {
                return 0;
            }
        }
        // 0 is nothing, and small numbers are left to seats and players.
        h.last = h.last.wrapping_add(1) & 0x00FF_FFFF;
        let id = 0x0001_0000 + h.last;
        h.ids.insert((g.low, g.high), id);
        h.guids.insert(id, g);
        id
    }

    /// The entity a script means, if it is one and still there.
    fn entity(&self, v: &Value) -> Option<Guid> {
        let id = number(v)?;
        if id.fract() != 0.0 || !(1.0..=f64::from(u32::MAX)).contains(&id) {
            return None;
        }
        let g = *self.handles.borrow().guids.get(&(id as u32))?;
        self.exists(g).then_some(g)
    }

    fn vehicle(&self, v: &Value) -> Option<Guid> {
        self.entity(v).filter(|g| self.is(n::IS_ENTITY_A_VEHICLE, *g))
    }

    fn ped(&self, v: &Value) -> Option<Guid> {
        self.entity(v).filter(|g| self.is(n::IS_ENTITY_A_PED, *g))
    }

    fn is(&self, native: u64, g: Guid) -> bool {
        self.of(native, g).is_some_and(|r| r.bool())
    }

    fn model_of(&self, g: Guid) -> f64 {
        let Some(r) = self.of(n::GET_ENTITY_MODEL, g) else { return 0.0 };
        let full = r.0[0];
        self.handles.borrow_mut().models.insert(full & MODEL_BITS, full);
        (full & MODEL_BITS) as f64
    }

    /// The index of the bone named `name` on `e` (not a ped), if its model
    /// has one, kept so `GetWorldPositionOfEntityBone` asks only about it.
    fn entity_bone(&self, e: Guid, name: &str) -> Option<i32> {
        if name.is_empty() || name.len() > 64 {
            return None;
        }
        let hash = crate::script_markers::joaat(name) as i32;
        let i = self.ask(n::GET_ENTITY_BONE_INDEX_BY_NAME, &Args::new().guid(e).int(hash))?.int();
        // The game answers -1 for a bone the model has not.
        if i < 0 {
            return None;
        }
        let mut h = self.handles.borrow_mut();
        if h.bones.len() >= MANY {
            h.bones.clear();
        }
        h.bones.insert((e.low, e.high, i));
        Some(i)
    }

    /// A model a script has from [`Game::model_of`]: no other is asked about.
    fn model(&self, v: &Value) -> Option<u64> {
        let v = number(v)?;
        if v.fract() != 0.0 || !(1.0..=MODEL_BITS as f64).contains(&v) {
            return None;
        }
        self.handles.borrow().models.get(&(v as u64)).copied()
    }

    /// A model whose kind a script asks: one from [`Game::model_of`], or a
    /// listed car's, whose number the layer has for its name.
    fn car_model(&self, v: &Value) -> Option<u64> {
        self.model(v).or_else(|| {
            let low = number(v)?;
            classes().keys().copied().find(|m| (m & MODEL_BITS) as f64 == low)
        })
    }

    /// Two corners of a model, from its own middle.
    fn size(&self, model: u64) -> [f32; 6] {
        if let Some(s) = self.handles.borrow().sizes.get(&model) {
            return *s;
        }
        // Room for a vector in any of the ways the game stores one.
        let (mut min, mut max) = ([0f32; 8], [0f32; 8]);
        let args = Args::new().u64(model).ptr(min.as_mut_ptr()).ptr(max.as_mut_ptr());
        if self.m.call(n::GET_MODEL_DIMENSIONS, &args).is_none() {
            return [0.0; 6];
        }
        let s = [min[0], min[1], min[2], max[0], max[1], max[2]];
        if !s.iter().all(|v| v.is_finite() && v.abs() < 1000.0) {
            return [0.0; 6];
        }
        self.handles.borrow_mut().sizes.insert(model, s);
        s
    }

    fn all(&self, of: Option<Vec<Guid>>) -> Vec<u32> {
        let Some(here) = self.me().and_then(|p| self.coords(p)) else { return Vec::new() };
        let near = |g: &Guid| self.coords(*g).is_some_and(|at| at.distance(here) <= REACH);
        of.unwrap_or_default().into_iter().filter(near).map(|g| self.number(Some(g))).filter(|i| *i != 0).collect()
    }

    fn me(&self) -> Option<Guid> {
        self.ask(n::PLAYER_PED_ID, &Args::new()).map(|r| r.guid()).filter(|g| g.is_some())
    }

    /// `v` if it is our own character: never another player's copy.
    fn own(&self, v: &Value) -> Option<Guid> {
        self.ped(v).filter(|p| self.me().is_some_and(|me| same(me, *p)))
    }

    /// The player whose ped `g` is.
    fn player_of(&self, g: Guid, me: Option<u32>) -> Option<u32> {
        if self.me().is_some_and(|p| same(p, g)) {
            return me;
        }
        puppets::plate_guids().into_iter().find(|(_, p)| same(*p, g)).map(|(id, _)| id)
    }

    /// What `e` is to the hit reports, for [`may_clear_damage`].
    fn damage_kind(&self, e: Guid) -> DamageOf {
        if self.me().is_some_and(|p| same(p, e)) {
            return DamageOf::Free;
        }
        if puppets::plate_guids().into_iter().any(|(_, p)| same(p, e)) {
            return DamageOf::PlayerCopy;
        }
        if crate::objects::object_id_for_vehicle(e).is_some() {
            return DamageOf::SharedCar;
        }
        if puppets::player_cars().into_iter().any(|c| same(c, e)) {
            return DamageOf::PlayerCopy;
        }
        if crate::props::is_prop(e) {
            return DamageOf::ScriptProp;
        }
        DamageOf::Free
    }

    fn sees(&self, a: Guid, b: Guid, flags: i32) -> bool {
        self.ask(n::HAS_ENTITY_CLEAR_LOS_TO_ENTITY, &Args::new().guid(a).guid(b).int(flags).int(0)).is_some_and(|r| r.bool())
    }
}

/// Who runs an entity here.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Runs {
    /// This game: our own character, what only this game has, and shared
    /// objects the server has this game run.
    Us,
    /// A shared car or person another game runs: the server can hand it over.
    Shared { object: u32, owner: u32 },
    /// Never this game's: another player's own character or car.
    Never(&'static str),
}

/// A bound shared object: ours once the server says so and the handover is
/// done here (the grant's pose applied, [`crate::objects::grant_ready`]).
fn shared_runs(object: u32, net: Option<&larp_net::NetObject>, me: Option<u32>, ready: bool) -> Runs {
    match net {
        None => Runs::Never("a shared object the server took away"),
        Some(o) if Some(o.owner) == me && ready => Runs::Us,
        Some(o) => Runs::Shared { object, owner: o.owner },
    }
}

/// A resource's asks to run another game's shared objects, by object: when
/// first asked. One unanswered after [`REFUSED_AFTER`] is said once, with
/// why as this game sees it (the server's log has its own reason).
#[derive(Default)]
struct Control {
    asked: HashMap<u32, Instant>,
    /// An ask that can never be answered (another player's character).
    never: Option<&'static str>,
    told: bool,
}

/// FiveM's games hand an entity over in a round trip; the server here too
/// (well under a second): an ask still unanswered this long was refused.
const REFUSED_AFTER: Duration = Duration::from_secs(2);
/// Asks are forgotten this long after: the script gave up on them.
const ASK_KEPT: Duration = Duration::from_secs(30);

impl Control {
    fn ask(&mut self, object: u32, now: Instant) {
        if self.asked.len() >= 64 {
            self.asked.retain(|_, t| now.saturating_duration_since(*t) < ASK_KEPT);
        }
        self.asked.entry(object).or_insert(now);
    }

    /// The line for an ask refused, once per resource.
    fn refused(&mut self, view: Option<&View>, me: Option<u32>, here: Option<Vector3>, now: Instant) -> Option<String> {
        if self.told {
            return None;
        }
        if let Some(why) = self.never.take() {
            self.told = true;
            return Some(format!("never granted: {why}; FiveM says no for it too"));
        }
        self.asked.retain(|_, t| now.saturating_duration_since(*t) < ASK_KEPT);
        let (view, me) = (view?, me?);
        let (&object, &since) = self.asked.iter()
            .filter(|&(&o, &t)| now.saturating_duration_since(t) >= REFUSED_AFTER && view.objects.get(&o).is_none_or(|n| n.owner != me))
            .min_by_key(|(_, t)| **t)?;
        self.told = true;
        let secs = now.saturating_duration_since(since).as_secs_f32();
        Some(format!("shared object {object} not handed to this game after {secs:.1} s: {}", why_not(view, object, me, here)))
    }
}

/// Why the server keeps `object` from us, as far as this game can tell.
fn why_not(view: &View, object: u32, me: u32, here: Option<Vector3>) -> String {
    let Some(o) = view.objects.get(&object) else { return "it is gone".into() };
    if o.auto_place {
        return "the server places it; no player's game runs it".into();
    }
    let wheel = view.states.iter().filter(|(id, _)| **id != me)
        .find(|(_, (s, seen))| crate::objects::at_the_wheel(s, seen.elapsed(), object));
    if let Some((id, _)) = wheel {
        return format!("#{id} sits at its wheel; it is theirs while they drive");
    }
    let at = view.object_states.get(&object).map_or(o.pos, |(s, _)| s.pos);
    if let Some(d) = here.map(|h| h.distance(Vector3::new(at[0], at[1], at[2]))).filter(|d| *d > larp_net::take::SCRIPT_WITHIN) {
        return format!("it is {d:.0} m from the player; a script's player must be within {:.0} m", larp_net::take::SCRIPT_WITHIN);
    }
    format!("the server keeps it with #{} (its log says why)", o.owner)
}

impl Game {
    /// Who runs `e` here.
    fn runs(&self, e: Guid, view: Option<&View>, me: Option<u32>) -> Runs {
        if self.me().is_some_and(|p| same(p, e)) {
            return Runs::Us;
        }
        if puppets::plate_guids().into_iter().any(|(_, p)| same(p, e)) {
            return Runs::Never("another player's own character");
        }
        if let Some(object) = crate::objects::object_id_for_vehicle(e) {
            let net = view.and_then(|v| v.objects.get(&object));
            return shared_runs(object, net, me, net.is_some_and(|n| crate::objects::grant_ready(n, e)));
        }
        if puppets::player_cars().into_iter().any(|c| same(c, e)) {
            return Runs::Never("another player's own car");
        }
        // A shared person's copy here, or the car its driver sits in.
        if let Some((object, _, _)) = puppets::bound_npc_guids().into_iter()
            .find(|(_, ped, car)| same(*ped, e) || car.is_some_and(|c| same(c, e)))
        {
            return shared_runs(object, view.and_then(|v| v.objects.get(&object)), me, false);
        }
        // Only this game has it: a street car, a prop, our own shared people.
        Runs::Us
    }

    /// `NetworkHasControlOfEntity`, and with `ask` `NetworkRequestControlOfEntity`.
    fn control(&self, e: Guid, view: Option<&View>, me: Option<u32>, ask: bool, now: Instant) -> bool {
        match self.runs(e, view, me) {
            Runs::Us => true,
            Runs::Shared { object, .. } => {
                if ask {
                    self.control.borrow_mut().ask(object, now);
                    crate::objects::ask_for_script(object);
                }
                false
            }
            Runs::Never(why) => {
                if ask {
                    let mut c = self.control.borrow_mut();
                    c.never = c.never.or(Some(why));
                }
                false
            }
        }
    }
}

/// What an entity is to SixM's own hit reports (`world::damaged_by` and
/// `world::clear_damage`, read and cleared by the car damage, the fight
/// contacts and the puppets).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DamageOf {
    /// A street car, a person or car only this game has, our own character:
    /// no report of ours reads it.
    Free,
    /// A prop a resource made (`props.shot` reads and clears its mark).
    ScriptProp,
    /// Another player's character or car as this game shows it.
    PlayerCopy,
    /// A car the server shares between games.
    SharedCar,
}

/// Whether `ClearEntityLastDamageEntity` may clear it: only an entity none of
/// our own hit reports reads, since a clear by a script would hide a hit from
/// them. A refusal does nothing.
fn may_clear_damage(of: DamageOf) -> bool {
    of == DamageOf::Free
}

fn same(a: Guid, b: Guid) -> bool {
    a.low == b.low && a.high == b.high
}

/// The object ID of the shared car this game has bound to `v`, or 0.
fn net_id(v: Option<Guid>) -> u32 {
    v.and_then(crate::objects::object_id_for_vehicle)
        .unwrap_or(0)
}

/// The car this game has bound to the shared object a script named, if any.
fn net_vehicle(id: &Value) -> Option<Guid> {
    let id = number(id)?;
    if id.fract() != 0.0 || !(1.0..f64::from(u32::MAX)).contains(&id) {
        return None;
    }
    crate::objects::seat_vehicle(id as u32)
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(x) if x.is_finite() => Some(*x),
        _ => None,
    }
}

/// A weapon as FiveM's scripts give it: a 32-bit hash, signed or not, never
/// 0. GTA V's `WEAPON_UNARMED` (what porting scripts disarm with) is this
/// game's bare hands.
fn weapon_hash(v: &Value) -> Option<u64> {
    let w = number(v).filter(|w| w.fract() == 0.0 && (-2_147_483_648.0..4_294_967_296.0).contains(w))?;
    match (w as i64).rem_euclid(1 << 32) as u64 {
        0 => None,
        0xa271_9263 => Some(crate::world::UNARMED),
        w => Some(w),
    }
}

/// A FiveM toggle: `true`, or a number that isn't 0.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Boolean(b) => *b,
        _ => number(v).is_some_and(|x| x != 0.0),
    }
}

/// `SetPedCanBeKnockedOffVehicle`'s state, as FiveM has it: 0 the default, 1
/// never, 2 easily, 3 hardly. 0 to 2 seen in the game (2026-12-23).
fn knock_off_state(v: &Value) -> Option<i32> {
    number(v).filter(|x| x.fract() == 0.0 && (0.0..=3.0).contains(x)).map(|x| x as i32)
}

/// A shake by FiveM's name, if this game was seen to take it.
fn shake_hash(v: &Value) -> Option<u32> {
    let Value::String(s) = v else { return None };
    crate::ped_care::shake_hash(&s.to_str().ok()?)
}

#[test]
fn shakes_states_and_toggles_are_checked() {
    let lua = mlua::Lua::new();
    let s = |t: &str| Value::String(lua.create_string(t).unwrap());
    assert_eq!(shake_hash(&s("DRUNK_SHAKE")), Some(0x3820_8C89));
    assert_eq!(shake_hash(&s("hand_shake")), Some(0xEC6A_A82D));
    for no in ["ROAD_VIBRATION_SHAKE", "", "DRUNK"] {
        assert_eq!(shake_hash(&s(no)), None, "{no}");
    }
    assert_eq!(shake_hash(&Value::Integer(0x3820_8C89)), None);
    for (v, state) in [(Value::Integer(0), Some(0)), (Value::Integer(1), Some(1)), (Value::Number(2.0), Some(2)), (Value::Integer(3), Some(3)),
        (Value::Integer(4), None), (Value::Integer(-1), None), (Value::Number(1.5), None), (Value::Boolean(true), None)] {
        assert_eq!(knock_off_state(&v), state);
    }
    assert!(truthy(&Value::Boolean(true)) && truthy(&Value::Integer(1)) && truthy(&Value::Number(0.5)));
    assert!(!truthy(&Value::Boolean(false)) && !truthy(&Value::Integer(0)) && !truthy(&Value::Nil));
}

/// A rotation the game gives in radians, in degrees.
fn degrees(r: Vector3) -> Vector3 {
    Vector3::new(r.x.to_degrees(), r.y.to_degrees(), r.z.to_degrees())
}

type Three = (f32, f32, f32);
fn three(v: Option<Vector3>) -> Three {
    v.map_or((0.0, 0.0, 0.0), |v| (v.x, v.y, v.z))
}

/// How far `p` is from the way from `a` to `b`, and how far along it (m).
fn beside(a: Vector3, b: Vector3, p: Vector3) -> (f32, f32) {
    let (d, w) = ([b.x - a.x, b.y - a.y, b.z - a.z], [p.x - a.x, p.y - a.y, p.z - a.z]);
    let len2 = d.iter().map(|x| x * x).sum::<f32>();
    let t = if len2 > 0.0 { (d.iter().zip(w).map(|(x, y)| x * y).sum::<f32>() / len2).clamp(0.0, 1.0) } else { 0.0 };
    let off = d.iter().zip(w).map(|(x, y)| (y - x * t).powi(2)).sum::<f32>().sqrt();
    (off, t * len2.sqrt())
}

/// What a ray found: whether it hit, where, and what.
#[derive(Clone, Copy, Default)]
struct Ray {
    hit: bool,
    at: Three,
    entity: u32,
}

static SCRIPT_BLIPS: AtomicU64 = AtomicU64::new(0);

/// The FiveM scripts' blips held, all in the companion style the pause map's
/// Personal list takes (see `race::share_rows`).
pub(crate) fn companion_blips() -> usize {
    SCRIPT_BLIPS.load(Relaxed) as usize
}

#[derive(Default)]
struct BlipHandles {
    last: u32,
    native: HashMap<u32, i32>,
}

impl BlipHandles {
    fn insert(&mut self, handle: i32) -> u32 {
        loop {
            self.last = self.last.wrapping_add(1).max(1);
            if let std::collections::hash_map::Entry::Vacant(entry) = self.native.entry(self.last) {
                entry.insert(handle);
                return self.last;
            }
        }
    }
}

/// A blip's id as a script gives it: nil, before it made one, is none, and
/// so is anything but a whole number from 1.
fn blip_id(id: &Value) -> Option<u32> {
    number(id)
        .filter(|n| n.fract() == 0.0 && (1.0..=f64::from(u32::MAX)).contains(n))
        .map(|n| n as u32)
}

fn blip_position(x: f32, y: f32, z: f32) -> bool {
    [x, y, z].into_iter().all(|v| v.is_finite() && v.abs() < 100_000.0)
}

impl Game {
    fn add_blip(&self, x: f32, y: f32, z: f32) -> u32 {
        if !blip_position(x, y, z) || self.blips.borrow().native.len() >= 32
            || ![n::BLIP_ADD_FOR_COORDS, n::DOES_BLIP_EXIST, n::REMOVE_BLIP].into_iter()
                .all(|hash| self.m.native_exists(hash))
            || SCRIPT_BLIPS.fetch_update(Relaxed, Relaxed, |n| (n < 128).then_some(n + 1)).is_err()
        {
            return 0;
        }
        // Same coordinate/style ABI as the existing on-map player marker.
        let result = self.m.call(n::BLIP_ADD_FOR_COORDS,
            &Args::new().int(0x1936_5607).vector(Vector3::new(x, y, z)));
        if let Some(h) = result.map(|r| r.int()).filter(|h| *h != 0) {
            crate::minimap::script_blip(h, Some([x, y]));
            self.blips.borrow_mut().insert(h)
        } else {
            SCRIPT_BLIPS.fetch_sub(1, Relaxed);
            0
        }
    }

    fn raw_blip(&self, id: &Value) -> Option<i32> {
        let id = blip_id(id)?;
        self.blips.borrow().native.get(&id).copied().filter(|h| self.blip_exists(*h))
    }

    fn blip_exists(&self, handle: i32) -> bool {
        self.m.call(n::DOES_BLIP_EXIST, &Args::new().int(handle)).is_some_and(|r| r.bool())
    }

    fn free_blip(&self, mut h: i32) {
        crate::minimap::script_blip(h, None);
        if self.blip_exists(h) {
            let _ = self.m.call(n::REMOVE_BLIP, &Args::new().ptr(&mut h));
        }
        SCRIPT_BLIPS.fetch_sub(1, Relaxed);
    }

    fn remove_blip(&self, id: &Value) {
        let Some(id) = blip_id(id) else { return };
        let h = self.blips.borrow_mut().native.remove(&id);
        if let Some(h) = h {
            self.free_blip(h);
        }
    }
}

impl Drop for Game {
    fn drop(&mut self) {
        // The Lua resource owns the functions' final Game references.
        // Don't carry a RefCell guard across engine calls.
        for (_, h) in std::mem::take(&mut self.blips.get_mut().native) {
            self.free_blip(h);
        }
    }
}

#[test]
fn script_blips_use_resource_handles_and_validate_coordinates() {
    let mut a = BlipHandles::default();
    let mut b = BlipHandles::default();
    let id = a.insert(77);
    let other = b.insert(91);
    assert_eq!(id, other); // Tokens are meaningful only in their own resource.
    assert_eq!(a.native.remove(&id), Some(77));
    assert_eq!(b.native.get(&other), Some(&91));
    assert_ne!(a.insert(77), id);
    assert_eq!(b.native.remove(&other), Some(91));
    assert!(blip_position(1.0, 2.0, 3.0));
    assert!(!blip_position(f32::INFINITY, 2.0, 3.0));
}

/// Makes `vm` one FiveM scripts run in, with the game's functions. `me` is
/// our id on the server, `view` the shared world as this frame read it.
pub fn enable(m: &Mod, vm: &Vm, info: &Info, me: impl Fn() -> Option<u32> + 'static,
    view: impl Fn() -> Option<Arc<View>> + 'static) -> Result<(), String> {
    let table = vm.lua().create_table().map_err(|e| e.to_string())?;
    add(&Rc::new(Game { m: m.clone(), handles: RefCell::default(), said: RefCell::default(), blips: RefCell::default(), control: RefCell::default() }), vm, &table, Rc::new(me), Rc::new(view)).map_err(|e| e.to_string())?;
    vm.api("__fivem").raw_set("game", table).map_err(|e| e.to_string())?;
    vm.enable_fivem(info)
}

/// The part of this game's HUD a FiveM HUD component id stands for, if any.
fn hud_component(id: Option<i64>) -> Option<u16> {
    match id? {
        3 | 4 | 13 => Some(crate::resources::hud_part::CASH),
        _ => None,
    }
}

#[test]
fn only_the_cash_components_hide_anything() {
    for id in [3, 4, 13] {
        assert_eq!(hud_component(Some(id)), Some(crate::resources::hud_part::CASH));
    }
    for id in [0, 1, 2, 6, 14, 141, -1] {
        assert_eq!(hud_component(Some(id)), None, "{id}");
    }
    assert_eq!(hud_component(None), None);
}

/// The pedal bikes of the spawn list (its "Motorcycles & Bicycles" heading
/// mixes them with motorbikes).
fn bicycle(model: u64) -> bool {
    static ALL: OnceLock<Vec<u64>> = OnceLock::new();
    ALL.get_or_init(|| {
        include_str!("../../../apps/sixm-server/resources/peds/vehicles.txt").lines().filter_map(|line| {
            let mut parts = line.split('|');
            let (kind, name, hex) = (parts.next()?, parts.next()?.trim().to_ascii_lowercase(), parts.next()?);
            let pedals = ["bmx", "cruiser", "fixter", "scorcher", "tribike"].iter().any(|b| name.starts_with(b));
            (kind == "Motorcycles & Bicycles" && pedals).then(|| u64::from_str_radix(hex.trim(), 16).ok()).flatten()
        }).collect()
    }).contains(&model)
}

/// A speed a script may set on a car, in m/s: GTA V's cars top out well
/// under 150, and anything not finite is refused.
fn forward_speed(speed: f32) -> Option<f32> {
    (speed.is_finite() && speed.abs() <= 150.0).then_some(speed)
}

#[test]
fn bicycles_are_the_pedal_bikes() {
    let model = |name: &str| {
        include_str!("../../../apps/sixm-server/resources/peds/vehicles.txt").lines()
            .find(|l| l.split('|').nth(1) == Some(name))
            .and_then(|l| u64::from_str_radix(l.split('|').nth(2)?.trim(), 16).ok())
            .unwrap()
    };
    for b in ["bmx", "cruiser", "scorcher", "tribike"] {
        assert!(bicycle(model(b)), "{b}");
        assert_eq!(classes().get(&model(b)), Some(&8), "{b} is a bike too");
    }
    for m in ["sanchez", "bati", "tulip"].iter().filter(|m| include_str!("../../../apps/sixm-server/resources/peds/vehicles.txt").contains(&format!("|{m}|"))) {
        assert!(!bicycle(model(m)), "{m}");
    }
}

#[test]
fn forward_speed_is_finite_and_bounded() {
    assert_eq!(forward_speed(0.0), Some(0.0));
    assert_eq!(forward_speed(-1.0), Some(-1.0));
    assert_eq!(forward_speed(149.0), Some(149.0));
    assert_eq!(forward_speed(151.0), None);
    assert_eq!(forward_speed(f32::NAN), None);
    assert_eq!(forward_speed(f32::NEG_INFINITY), None);
}

fn fuel_level(value: f32) -> Option<f32> {
    value.is_finite().then(|| value.clamp(0.0, 100.0))
}

#[test]
fn script_fuel_is_finite_and_bounded() {
    assert_eq!(fuel_level(-1.0), Some(0.0));
    assert_eq!(fuel_level(42.5), Some(42.5));
    assert_eq!(fuel_level(105.0), Some(100.0));
    assert_eq!(fuel_level(f32::NAN), None);
    assert_eq!(fuel_level(f32::INFINITY), None);
}

type ViewFn = Rc<dyn Fn() -> Option<Arc<View>>>;

/// FiveM's `AddExplosion(x, y, z, type, damageScale, isAudible, isInvisible, cameraShake)`:
/// made here and told to the server ([`crate::script_blasts`]), or why not.
#[allow(clippy::too_many_arguments)]
fn fivem_blast(
    m: &Mod,
    at: [Value; 3],
    t: &Value,
    scale: &Value,
    audible: &Value,
    invisible: &Value,
    shake: &Value,
) -> Option<String> {
    let Some(t) = number(t).filter(|t| t.fract() == 0.0) else {
        return Some("the explosion type is no whole number; nothing happens".into());
    };
    let Some(kind) = sixm_script::explosion::fivem_kind(t as i64) else {
        return Some(format!(
            "explosion type {t} has no kind known in this game (not checked); nothing happens"
        ));
    };
    let place = at
        .iter()
        .map(|v| number(v).filter(|v| v.abs() <= f64::from(sixm_script::explosion::WORLD)));
    let Some(place) = place.collect::<Option<Vec<f64>>>() else {
        return Some("the place is no number; nothing happens".into());
    };
    let most = f64::from(sixm_script::explosion::MOST);
    let bounded = |v: &Value| number(v).unwrap_or(1.0).clamp(0.0, most) as f32;
    let truthy = |v: &Value| !matches!(v, Value::Nil | Value::Boolean(false));
    let a = sixm_script::explosion::Asked {
        at: [place[0] as f32, place[1] as f32, place[2] as f32],
        kind,
        damage: bounded(scale),
        audible: truthy(audible),
        invisible: truthy(invisible),
        shake: bounded(shake),
        zone: 0,
    };
    crate::script_blasts::add(m, &a)
        .err()
        .map(|why| format!("{why}; the rest make nothing"))
}

/// FiveM's `IsExplosionInSphere(type, x, y, z, radius)` ([`crate::script_blasts::near`]), and
/// why the game was not asked: a type with no known kind is never there.
fn fivem_near(m: &Mod, t: &Value, at: [Value; 3], r: &Value) -> (bool, Option<String>) {
    let place = at.iter().map(number).collect::<Option<Vec<f64>>>();
    let (Some(t), Some(place), Some(r)) =
        (number(t).filter(|t| t.fract() == 0.0), place, number(r))
    else {
        return (
            false,
            Some("the type, the place or the radius is no number".into()),
        );
    };
    // -1, FiveM's DONTCARE: any kind, as the game's -1 is.
    let kind = if t == -1.0 {
        None
    } else {
        match sixm_script::explosion::fivem_kind(t as i64) {
            Some(k) => Some(k),
            None => {
                return (
                    false,
                    Some(format!(
                        "explosion type {t} has no kind known in this game (not checked); never true"
                    )),
                );
            }
        }
    };
    let at = [place[0] as f32, place[1] as f32, place[2] as f32];
    (
        r >= 0.0 && crate::script_blasts::near(m, kind, at, r.min(1000.0) as f32),
        None,
    )
}

fn add(g: &Rc<Game>, vm: &Vm, t: &Table, me: Rc<dyn Fn() -> Option<u32>>, view: ViewFn) -> mlua::Result<()> {
    let lua = vm.lua();
    // One function of the table: `|g, args| ...`.
    macro_rules! give {
        ($name:literal, |$g:ident, $args:tt : $ty:ty| $body:expr) => {{
            let $g = g.clone();
            t.raw_set($name, lua.create_function(move |_, $args: $ty| Ok($body))?)?;
        }};
    }
    // FiveM's blasts by its explosion types: nil once made (`script_blasts`), else why not,
    // which the layer says once. The owner of `AddOwnedExplosion` is the layer's to drop.
    give!("AddExplosion", |g,
                           (
        x,
        y,
        z,
        t,
        scale,
        audible,
        invisible,
        shake,
    ): (
        Value,
        Value,
        Value,
        Value,
        Value,
        Value,
        Value,
        Value
    )| {
        fivem_blast(&g.m, [x, y, z], &t, &scale, &audible, &invisible, &shake)
    });
    give!("IsExplosionInSphere", |g,
                                  (t, x, y, z, r): (
        Value,
        Value,
        Value,
        Value,
        Value
    )| {
        fivem_near(&g.m, &t, [x, y, z], &r)
    });
    give!("DoesEntityExist", |g, e: Value| g.entity(&e).is_some());
    give!("IsEntityAVehicle", |g, e: Value| g.vehicle(&e).is_some());
    give!("IsEntityAPed", |g, e: Value| g.ped(&e).is_some());
    give!("IsEntityAnObject", |g, e: Value| g.entity(&e).is_some_and(|e| g.is(n::IS_ENTITY_AN_OBJECT, e)));
    give!("GetEntityType", |g, e: Value| match g.entity(&e) {
        Some(e) if g.is(n::IS_ENTITY_A_PED, e) => 1,
        Some(e) if g.is(n::IS_ENTITY_A_VEHICLE, e) => 2,
        Some(_) => 3,
        None => 0,
    });
    give!("GetEntityCoords", |g, (e, _): (Value, Value)| three(g.entity(&e).and_then(|e| g.coords(e))));
    // The layer's own, never a script's: where an entity is, or nil when the
    // game didn't answer, so a failed read is never taken for the origin.
    give!("_coords", |g, e: Value| g.entity(&e).and_then(|e| g.coords(e)).map(|v| vec![v.x, v.y, v.z]));
    give!("GetEntityHeading", |g, e: Value| g.entity(&e).and_then(|e| g.heading(e)).unwrap_or(0.0));
    // The layer's own too: which way it faces, or nil when the game didn't
    // answer, so a failed read is never taken for north.
    give!("_heading", |g, e: Value| g.entity(&e).and_then(|e| g.heading(e)));
    give!("GetEntityRotation", |g, (e, _): (Value, Value)| three(g.entity(&e).and_then(|e| g.rotation(e))));
    // The camera: where it is and which way it looks, `(0, 0, 0)` and 0 before the game answers.
    give!("GetGameplayCamCoord", |g, _: Value| three(g.ask(n::GET_GAMEPLAY_CAM_COORD, &Args::new()).map(|r| r.vector())));
    give!("GetGameplayCamRot", |g, _: Value| three(g.camera_rotation(n::GET_GAMEPLAY_CAM_ROT)));
    give!("GetGameplayCamFov", |g, _: Value| g.ask(n::GET_GAMEPLAY_CAM_FOV, &Args::new()).map_or(0.0, |r| r.float()));
    give!("GetFinalRenderedCamCoord", |g, _: Value| three(g.ask(n::GET_FINAL_RENDERED_CAM_COORD, &Args::new()).map(|r| r.vector())));
    give!("GetFinalRenderedCamRot", |g, _: Value| three(g.camera_rotation(n::GET_FINAL_RENDERED_CAM_ROT)));
    give!("GetFinalRenderedCamFov", |g, _: Value| g.ask(n::GET_FINAL_RENDERED_CAM_FOV, &Args::new()).map_or(0.0, |r| r.float()));
    give!("GetEntityPitch", |g, e: Value| g.entity(&e).and_then(|e| g.rotation(e)).map_or(0.0, |r| r.x));
    give!("GetEntityRoll", |g, e: Value| g.entity(&e).and_then(|e| g.rotation(e)).map_or(0.0, |r| r.y));
    give!("GetEntitySpeed", |g, e: Value| {
        g.entity(&e).and_then(|e| g.ask(n::GET_ENTITY_SPEED, &Args::new().guid(e))).map_or(0.0, |r| r.float())
    });
    give!("GetEntityVelocity", |g, e: Value| {
        three(g.entity(&e).and_then(|e| g.ask(n::GET_ENTITY_VELOCITY, &Args::new().guid(e).int(crate::world::VELOCITY_WHOLE))).map(|r| r.vector()))
    });
    // Ped bones, as `ped.bone` reads them. Tags are this game's (21030 the
    // head), not GTA V's (31086): an unknown tag is -1, (0, 0, 0).
    give!("GetPedBoneIndex", |g, (p, tag): (Value, Value)| {
        let tag = larp_net::bones::bone(None, number(&tag)).ok();
        g.ped(&p).zip(tag).and_then(|(p, t)| crate::resources::bone_index(&g.m, p, t)).unwrap_or(-1)
    });
    // On a ped, a name as `ped.bone` takes it; on a car or another entity,
    // the name the model gives the bone (`"wheel_lf"`), asked as `light.set`
    // asks it, by the hash of the name.
    give!("GetEntityBoneIndexByName", |g, (e, name): (Value, Value)| {
        match &name {
            Value::String(name) => {
                let name = name.to_string_lossy();
                match g.ped(&e) {
                    Some(p) => larp_net::bones::bone(Some(&name), None).ok().and_then(|t| crate::resources::bone_index(&g.m, p, t)),
                    None => g.entity(&e).and_then(|e| g.entity_bone(e, &name)),
                }
                .unwrap_or(-1)
            }
            _ => -1,
        }
    });
    give!("GetWorldPositionOfEntityBone", |g, (e, index): (Value, Value)| {
        let index = number(&index).filter(|i| i.fract() == 0.0 && *i >= 0.0 && *i <= f64::from(i32::MAX));
        let place = |e: Guid, i: f64| g.ask(n::GET_WORLD_POSITION_OF_ENTITY_BONE, &Args::new().guid(e).int(i as i32)).map(|r| r.vector());
        three(g.entity(&e).zip(index).and_then(|(e, i)| {
            if g.is(n::IS_ENTITY_A_PED, e) {
                if i >= crate::pose::bone_count(e)? as f64 {
                    return None;
                }
                return place(e, i);
            }
            // Never an index the game did not give for this entity.
            if !g.handles.borrow().bones.contains(&(e.low, e.high, i as i32)) {
                return None;
            }
            place(e, i)
        }))
    });
    give!("GetPedBoneCoords", |g, (p, tag, x, y, z): (Value, Value, Value, Value, Value)| {
        let tag = larp_net::bones::bone(None, number(&tag)).ok();
        let at = |v: &Value| number(v).unwrap_or(0.0) as f32;
        let offset = Vector3::new(at(&x), at(&y), at(&z));
        three(g.ped(&p).zip(tag).and_then(|(p, t)| crate::resources::bone_place(&g.m, p, t, offset)))
    });
    give!("GetEntityForwardVector", |g, e: Value| {
        three(g.entity(&e).and_then(|e| g.ask(n::GET_ENTITY_FORWARD_VECTOR, &Args::new().guid(e))).map(|r| r.vector()))
    });
    give!("GetEntityHealth", |g, e: Value| g.entity(&e).and_then(|e| g.of(n::GET_ENTITY_HEALTH, e)).map_or(0, |r| r.int()));
    give!("GetEntityMaxHealth", |g, e: Value| {
        g.entity(&e).and_then(|e| g.ask(n::GET_ENTITY_MAX_HEALTH, &Args::new().guid(e).int(0))).map_or(0, |r| r.int())
    });
    give!("GetPedMaxHealth", |g, e: Value| g.ped(&e).and_then(|e| g.of(n::GET_PED_MAX_HEALTH, e)).map_or(0, |r| r.int()));
    give!("IsEntityDead", |g, (e, _): (Value, Value)| g.entity(&e).is_some_and(|e| g.is(n::IS_ENTITY_DEAD, e)));
    // A ped's state, as death, revive and animation scripts ask it.
    give!("IsPedDeadOrDying", |g, (e, _): (Value, Value)| {
        g.ped(&e).and_then(|e| g.ask(n::IS_PED_DEAD_OR_DYING, &Args::new().guid(e).bool(true))).is_some_and(|r| r.bool())
    });
    give!("IsPedRagdoll", |g, e: Value| g.ped(&e).is_some_and(|e| g.is(n::IS_PED_RAGDOLL, e)));
    give!("IsPedMale", |g, e: Value| g.ped(&e).is_some_and(|e| g.is(n::IS_PED_MALE, e)));
    give!("IsPedFalling", |g, e: Value| g.ped(&e).is_some_and(|e| g.is(n::IS_PED_FALLING, e)));
    // The mod only ever asks these of the player's own ped, and some ped
    // reads fault for anyone else in this build (see IsPedGettingIntoAVehicle):
    // asked of our own ped only, anyone else reads false.
    for (name, native) in [
        ("IsPedSwimming", n::IS_PED_SWIMMING),
        ("IsPedSwimmingUnderWater", n::IS_PED_SWIMMING_UNDER_WATER),
        ("IsPedSprinting", n::IS_PED_SPRINTING),
        // Combat and gait: the mod reads all but IsPedStill off its own ped for the wire.
        ("IsPedShooting", n::IS_PED_SHOOTING),
        ("IsPedReloading", n::IS_PED_RELOADING),
        ("IsPedInMeleeCombat", n::IS_PED_IN_MELEE_COMBAT),
        ("IsPedClimbing", n::IS_PED_CLIMBING),
        ("IsPedJumping", n::IS_PED_JUMPING),
        ("IsPedRunning", n::IS_PED_RUNNING),
        ("IsPedWalking", n::IS_PED_WALKING),
        ("IsPedStill", n::IS_PED_STILL),
    ] {
        let g = g.clone();
        t.raw_set(name, lua.create_function(move |_, e: Value| {
            Ok(g.ped(&e).filter(|e| g.me().is_some_and(|p| same(p, *e))).is_some_and(|e| g.is(native, e)))
        })?)?;
    }
    // Weapons of our own character only, as `weapon.current` reads them:
    // HAS_PED_GOT_WEAPON(ped, hash, 0, false), as the mod asks it.
    give!("HasPedGotWeapon", |g, (p, w): (Value, Value)| {
        let mine = g.ped(&p).filter(|p| g.me().is_some_and(|me| same(me, *p)));
        mine.zip(weapon_hash(&w)).is_some_and(|(p, w)| crate::world::has_weapon(&g.m, p, w))
    });
    // A weapon our character carries goes in its hand, as the server's
    // `select_weapon` puts it: never given. Alive and in free roam only; the
    // one already in hand is left alone, so asking every frame is safe.
    give!("SetCurrentPedWeapon", |g, (p, w): (Value, Value)| {
        let live = crate::resources::live_ped(&g.m);
        let mine = g.ped(&p).filter(|p| live.is_some_and(|me| same(me, *p)));
        if let Some((p, w)) = mine.zip(weapon_hash(&w))
            && crate::world::weapon(&g.m, p) != w
        {
            crate::world::equip(&g.m, p, w, false);
        }
    });
    // Our own character's looks and falls, and the camera's shake: the
    // same calls as the own `ped.*` and `camera.*` (`ped_care`), as seen in
    // the game. ClearPedEnvDirt is ClearPedBloodDamage's call: the game's
    // own dirt call showed nothing, and that one takes the earth too.
    give!("ClearPedBloodDamage", |g, p: Value| {
        if let Some(p) = g.own(&p) {
            let _ = crate::ped_care::clear_blood(&g.m, p);
        }
    });
    give!("ClearPedEnvDirt", |g, p: Value| {
        if let Some(p) = g.own(&p) {
            let _ = crate::ped_care::clear_blood(&g.m, p);
        }
    });
    give!("ClearPedWetness", |g, p: Value| {
        if let Some(p) = g.own(&p) {
            let _ = crate::ped_care::dry(&g.m, p);
        }
    });
    // Off is not taken while the body lies limp (it could crash the game):
    // scripts that want it ask again, most each frame.
    give!("SetPedCanRagdoll", |g, (p, on): (Value, Value)| {
        if let Some(p) = g.own(&p) {
            let _ = crate::ped_care::can_ragdoll(&g.m, p, truthy(&on));
        }
    });
    give!("SetPedCanBeKnockedOffVehicle", |g, (p, state): (Value, Value)| {
        if let Some((p, state)) = g.own(&p).zip(knock_off_state(&state)) {
            let _ = crate::ped_care::bike_fall(&g.m, p, state);
        }
    });
    // `false` from a name this game hasn't been seen to take: the layer says
    // so once.
    give!("ShakeGameplayCam", |g, (name, amplitude): (Value, Value)| {
        let a = number(&amplitude).and_then(crate::ped_care::amplitude);
        shake_hash(&name).zip(a).is_some_and(|(hash, a)| crate::ped_care::shake(&g.m, hash, a).is_ok())
    });
    give!("StopGameplayCamShaking", |g, now: Value| {
        let _ = crate::ped_care::stop_shake(&g.m, truthy(&now));
    });
    give!("SetGameplayCamShakeAmplitude", |g, a: Value| {
        if let Some(a) = number(&a).and_then(crate::ped_care::amplitude) {
            let _ = crate::ped_care::shake_amplitude(&g.m, a);
        }
    });
    give!("IsGameplayCamShaking", |g, (): ()| crate::ped_care::shaking(&g.m));
    // Sweat, the combat walk, the time in and under water and the turn of
    // the head, as seen in the game: our own character only. The setters say
    // whether the game took it, so the layer's getters keep only what went on
    // (the game has no read of them).
    give!("SetPedSweat", |g, (p, level): (Value, Value)| {
        let level = number(&level).map(|v| v.clamp(0.0, crate::ped_care::SWEAT_MOST as f64));
        g.own(&p).zip(level).is_some_and(|(p, v)| crate::ped_care::sweat(&g.m, p, v as f32).is_ok())
    });
    give!("SetPedUsingActionMode", |g, (p, on): (Value, Value)| {
        g.own(&p).is_some_and(|p| crate::ped_care::action_mode(&g.m, p, truthy(&on)).is_ok())
    });
    give!("IsPedUsingActionMode", |g, p: Value| g.own(&p).is_some_and(|p| crate::ped_care::in_action_mode(&g.m, p)));
    give!("SetPedMaxTimeInWater", |g, (p, s): (Value, Value)| {
        let s = number(&s).map(|v| v.clamp(0.0, crate::ped_care::WATER_MOST as f64) as f32);
        g.own(&p).zip(s).is_some_and(|(p, s)| crate::ped_care::water_time(&g.m, p, Some(s), None).is_ok())
    });
    give!("SetPedMaxTimeUnderwater", |g, (p, s): (Value, Value)| {
        let s = number(&s).map(|v| v.clamp(0.0, crate::ped_care::WATER_MOST as f64) as f32);
        g.own(&p).zip(s).is_some_and(|(p, s)| crate::ped_care::water_time(&g.m, p, None, Some(s)).is_ok())
    });
    give!("SetPedCanHeadIk", |g, (p, on): (Value, Value)| {
        g.own(&p).is_some_and(|p| crate::ped_care::look_around(&g.m, p, truthy(&on)).is_ok())
    });
    give!("IsEntityInWater", |g, e: Value| g.entity(&e).is_some_and(|e| g.is(n::IS_ENTITY_IN_WATER, e)));
    // 0 (dry) to 1 (under).
    give!("GetEntitySubmergedLevel", |g, e: Value| g.entity(&e).and_then(|e| g.of(n::GET_ENTITY_SUBMERGED_LEVEL, e)).map_or(0.0, |r| r.float()));
    give!("GetEntityHeightAboveGround", |g, e: Value| {
        g.entity(&e).and_then(|e| g.ask(n::GET_ENTITY_HEIGHT_ABOVE_GROUND, &Args::new().guid(e).bool(false))).map_or(0.0, |r| r.float())
    });
    give!("GetEntityModel", |g, e: Value| g.entity(&e).map_or(0.0, |e| g.model_of(e)));
    give!("GetOffsetFromEntityInWorldCoords", |g, (e, x, y, z): (Value, f32, f32, f32)| {
        let ok = [x, y, z].iter().all(|v| v.is_finite() && v.abs() < 100_000.0);
        let r = g.entity(&e).filter(|_| ok).and_then(|e| g.ask(n::GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS, &Args::new().guid(e).vector(Vector3::new(x, y, z))));
        three(r.map(|r| r.vector()))
    });
    give!("HasEntityClearLosToEntity", |g, (a, b, flags): (Value, Value, Option<i32>)| {
        match (g.entity(&a), g.entity(&b)) {
            (Some(a), Some(b)) => g.sees(a, b, flags.unwrap_or(17)),
            _ => false,
        }
    });
    // Whether `victim` was hurt by `by` since its damage was last cleared.
    // The third argument FiveM has is accepted and not used: the game's own
    // check is made the way SixM's hit reports make it.
    give!("HasEntityBeenDamagedByEntity", |g, (victim, by, _flag): (Value, Value, Option<Value>)| {
        match (g.entity(&victim), g.entity(&by)) {
            (Some(victim), Some(by)) => crate::world::damaged_by(&g.m, victim, by),
            _ => false,
        }
    });
    // Forgets who last hurt the entity. `false`, and nothing done, for what
    // SixM's own hit reports read and clear: another player's copy here, a
    // shared car and a resource's prop (see [`may_clear_damage`]).
    give!("ClearEntityLastDamageEntity", |g, e: Value| {
        match g.entity(&e).filter(|e| may_clear_damage(g.damage_kind(*e))) {
            Some(e) => {
                crate::world::clear_damage(&g.m, e);
                true
            }
            None => false,
        }
    });

    give!("GetModelDimensions", |g, model: Value| {
        let s = g.model(&model).map_or([0.0; 6], |m| g.size(m));
        (s[0], s[1], s[2], s[3], s[4], s[5])
    });
    for (name, native) in [
        ("IsThisModelABoat", n::IS_THIS_MODEL_A_BOAT),
        ("IsThisModelACar", n::IS_THIS_MODEL_A_CAR),
        ("IsThisModelAHeli", n::IS_THIS_MODEL_A_HELI),
        ("IsThisModelAPlane", n::IS_THIS_MODEL_A_PLANE),
        ("IsThisModelAJetski", n::IS_THIS_MODEL_A_JETSKI),
        ("IsModelAVehicle", n::IS_MODEL_A_VEHICLE),
    ] {
        let g = g.clone();
        t.raw_set(name, lua.create_function(move |_, model: Value| {
            Ok(g.car_model(&model).is_some_and(|m| g.ask(native, &Args::new().u64(m)).is_some_and(|r| r.bool())))
        })?)?;
    }

    // Seats a car model has, the driver's included, as key and radial-menu
    // scripts count them before they put someone in. 0 for a model that is no car.
    give!("GetVehicleModelNumberOfSeats", |g, model: Value| {
        g.model(&model).and_then(|m| g.ask(n::GET_VEHICLE_MODEL_NUMBER_OF_SEATS, &Args::new().u64(m)))
            .map_or(0, |r| r.int().clamp(0, crate::world::MAX_PASSENGERS + 1))
    });
    // This game has no bike or bicycle natives: the spawn list's
    // "Motorcycles & Bicycles" heading is FiveM's class 8, and the pedal
    // bikes in it are named. A bicycle is a bike too, as in FiveM.
    give!("IsThisModelABike", |g, model: Value| g.car_model(&model).is_some_and(|m| classes().get(&m) == Some(&8)));
    give!("IsThisModelABicycle", |g, model: Value| g.car_model(&model).is_some_and(bicycle));
    give!("IsVehicleOnAllWheels", |g, e: Value| g.vehicle(&e).is_some_and(|v| g.is(n::IS_VEHICLE_ON_ALL_WHEELS, v)));
    // Two that change a car, for a car this game runs only (what
    // `NetworkHasControlOfEntity` answers true for): a street car, a car
    // the server handed to this game, ours. Another player's car is left alone.
    {
        let (g, me, view) = (g.clone(), me.clone(), view.clone());
        t.raw_set("SetVehicleOnGroundProperly", lua.create_function(move |_, e: Value| {
            let Some(v) = g.vehicle(&e) else { return Ok(false) };
            if g.runs(v, view().as_deref(), me()) != Runs::Us {
                return Ok(false);
            }
            Ok(g.m.call(n::vehicle::SET_VEHICLE_ON_GROUND_PROPERLY, &Args::new().guid(v).bool(false).int(0).bool(false)).is_some_and(|r| r.bool()))
        })?)?;
    }
    {
        let (g, me, view) = (g.clone(), me.clone(), view.clone());
        t.raw_set("SetVehicleForwardSpeed", lua.create_function(move |_, (e, speed): (Value, f32)| {
            let Some(speed) = forward_speed(speed) else { return Ok(()) };
            if let Some(v) = g.vehicle(&e).filter(|v| g.runs(*v, view().as_deref(), me()) == Runs::Us) {
                let _ = g.m.call(n::vehicle::SET_VEHICLE_FORWARD_SPEED, &Args::new().guid(v).float(speed).bool(false));
            }
            Ok(())
        })?)?;
    }

    // Any model of the game's own a script has from `GetEntityModel` (a
    // prop's too): what `IsModelValid` adds to cars and listed people.
    give!("_ModelIsValid", |g, model: Value| {
        g.model(&model).is_some_and(|m| crate::world::model_validity(&g.m, m) == Some(true))
    });

    // A level this resource set on a car it doesn't drive, as set, until it
    // goes on that car's tank; else the game's gauge, 0 to 100, for a car
    // whose tank it reads; else full.
    give!("GetVehicleFuelLevel", |g, e: Value| g.vehicle(&e).map_or(0.0, |v| {
        g.handles.borrow().fuel.get((v.low, v.high), || crate::fuel::read(&g.m, v).map(|f| f * 100.0))
    }));
    // The car we drive: its real tank. Another car: kept here, and put on
    // its tank once this player drives it (`_fuel_apply`).
    give!("SetVehicleFuelLevel", |g, (e, level): (Value, f32)| {
        if let (Some(v), Some(level)) = (g.vehicle(&e), fuel_level(level)) {
            let applied = crate::fuel::own_car(&g.m) == Some(v) && crate::fuel::set_own(&g.m, level / 100.0).is_ok();
            g.handles.borrow_mut().fuel.set((v.low, v.high), level, applied);
        }
    });
    // Each frame, from the prelude: a level kept for the car this player
    // now drives goes on its tank.
    give!("_fuel_apply", |g, _: ()| {
        if g.handles.borrow().fuel.is_empty() {
            return Ok(());
        }
        let Some(v) = crate::fuel::own_car(&g.m) else { return Ok(()) };
        let Some(level) = g.handles.borrow().fuel.waiting((v.low, v.high)) else { return Ok(()) };
        if crate::fuel::set_own(&g.m, level / 100.0).is_ok() {
            g.handles.borrow_mut().fuel.set((v.low, v.high), level, true);
        }
    });

    // Dirt, 0 to 15 as FiveM counts it; the game's is 0 to 1 (car_dirt). On
    // any car in this game; a car this game runs sends it to the others with
    // its looks.
    give!("GetVehicleDirtLevel", |g, e: Value| {
        g.vehicle(&e)
            .and_then(|v| crate::car_dirt::read(&g.m, v))
            .map_or(0.0, |l| l * crate::car_dirt::FIVEM_MOST)
    });
    give!("SetVehicleDirtLevel", |g, (e, level): (Value, Value)| {
        if let (Some(v), Some(level)) = (
            g.vehicle(&e),
            number(&level).and_then(crate::car_dirt::from_fivem),
        ) {
            let _ = crate::car_dirt::set(&g.m, v, level);
        }
    });
    give!("WashDecalsFromVehicle", |g, (e, amount): (Value, Value)| {
        if let (Some(v), Some(amount)) = (g.vehicle(&e), number(&amount).filter(|a| a.is_finite()))
        {
            let _ = crate::car_dirt::wash_decals(&g.m, v, amount as f32);
        }
    });

    // Whether a car's engine runs, as fuel scripts ask before they burn fuel.
    for name in ["GetIsVehicleEngineRunning", "IsVehicleEngineOn"] {
        let g = g.clone();
        t.raw_set(name, lua.create_function(move |_, e: Value| Ok(g.vehicle(&e).is_some_and(|v| crate::world::engine_running(&g.m, v))))?)?;
    }
    // The seat our character walks to (-1 the driver's), as key and carjack
    // scripts ask. The mod asks this of its own ped only (ride.rs), so any
    // other ped reads -3, the game's and FiveM's "none".
    give!("GetSeatPedIsTryingToEnter", |g, e: Value| {
        g.ped(&e)
            .filter(|e| g.me().is_some_and(|p| same(p, *e)))
            .and_then(|e| g.of(n::GET_SEAT_PED_IS_TRYING_TO_ENTER, e))
            .map_or(-3, |r| r.int())
    });
    // A door off the car our character drives, as mechanic and carjack
    // scripts do; the damage sync carries it to the others. Another car is
    // left alone. FiveM numbers the doors front left, front right, rear left,
    // rear right, hood, boot; this game has the rear left second. The door
    // always falls to the ground: `deleteDoor` is not passed on, since the
    // mod calls the native with false only.
    give!("SetVehicleDoorBroken", |g, (e, index, _delete): (Value, Value, Value)| {
        const GAME_DOOR: [i32; 6] = [0, 2, 1, 3, 4, 5];
        let door = number(&index).filter(|i| i.fract() == 0.0 && (0.0..6.0).contains(i)).map(|i| GAME_DOOR[i as usize]);
        let me = g.me();
        if let (Some(v), Some(door)) = (g.vehicle(&e).filter(|v| me.is_some() && g.in_seat(*v, -1) == Some(me)), door) {
            let _ = g.m.call(n::SET_VEHICLE_DOOR_BROKEN, &Args::new().guid(v).int(door).bool(false));
        }
    });

    // The game's street labels at a place, and their words.
    give!("GetStreetNameAtCoord", |g, (x, y, z): (f32, f32, f32)| {
        crate::location::labels(&g.m, larp_mod_api::Vector3::new(x, y, z)).unwrap_or((0, 0))
    });
    give!("GetStreetNameFromHashKey", |_g, label: f64| {
        (label.is_finite() && label >= 0.0 && label <= f64::from(u32::MAX))
            .then(|| crate::location::name(label as u32)).flatten().unwrap_or_default()
    });
    // The game's interiors, 0 outside (`IsValidInterior` is the prelude's).
    give!("GetInteriorFromEntity", |g, e: Value| g.entity(&e).map_or(0, |e| crate::interior::of(&g.m, e)));
    give!("GetInteriorAtCoords", |g, (x, y, z): (f64, f64, f64)| {
        crate::interior::place(Some(x), Some(y), Some(z)).ok().flatten().map_or(0, |at| crate::interior::at(&g.m, at))
    });
    // The nearest spot a person can stand near a place: found, x, y, z (the
    // prelude makes the three a vector3); false and zeros for none.
    give!("GetSafeCoordForPed", |g, (x, y, z, pavement, flags): (f32, f32, f32, Option<bool>, Option<i32>)| {
        let at = larp_mod_api::Vector3::new(x, y, z);
        let spot = [x, y, z].iter().all(|v| v.is_finite() && v.abs() <= 100_000.0)
            .then(|| crate::safe_spot::near(&g.m, at, pavement.unwrap_or(false), flags.unwrap_or(0))).flatten();
        let (x, y, z) = three(spot);
        (spot.is_some(), x, y, z)
    });
    // The ground under a place, from its z down: found and the height, or
    // false and 0 (a bad place, nothing loaded there). `ignoreWater` changes
    // nothing: the game's call reads land, not water.
    give!("GetGroundZFor_3dCoord", |g, (x, y, z): (f64, f64, f64)| {
        crate::ground::place(x, y, Some(z))
            .ok()
            .and_then(|(x, y, z)| crate::ground::under(&g.m, x, y, z))
            .map_or((false, 0.0), |h| (true, h))
    });
    give!("PlayerPedId", |g, (): ()| g.number(g.me()));
    let own = me.clone();
    give!("GetPlayerPed", |g, id: i64| {
        if id < 0 || own().map(i64::from) == Some(id) {
            g.number(g.me())
        } else {
            g.number(puppets::plate_guids().into_iter().find(|(p, _)| i64::from(*p) == id).map(|(_, e)| e))
        }
    });
    // The game knows its own player's aim only: anyone else reads false.
    let own = me.clone();
    give!("IsPlayerFreeAiming", |g, id: Value| {
        number(&id).is_some_and(|id| own().map(f64::from) == Some(id)) && g.ask(n::IS_PLAYER_FREE_AIMING, &Args::new().int(0)).is_some_and(|r| r.bool())
    });
    // Our own character's condition, the same calls as the own `stamina.*`
    // and `ped.*` (`ped_condition`), as seen in the game. Only our own
    // player or character: another's is left as it is, as in FiveM, where
    // these change the local player only.
    let mine = {
        let me = me.clone();
        move |id: &Value| number(id).is_some_and(|id| me().map(f64::from) == Some(id))
    };
    let own_character =
        |g: &Game, p: &Value| g.ped(p).filter(|p| g.me().is_some_and(|me| same(me, *p)));
    give!("SetPedIsDrunk", |g, (p, on): (Value, Value)| {
        // FiveM's toggle: on is the full drunkenness seen in the game.
        let on = match on {
            Value::Boolean(b) => b,
            v => number(&v).is_some_and(|x| x != 0.0),
        };
        if let Some(p) = own_character(&g, &p) {
            let _ = crate::ped_condition::drunk(
                &g.m,
                p,
                if on {
                    crate::ped_condition::DRUNK_MOST
                } else {
                    0.0
                },
            );
        }
    });
    let is_me = mine.clone();
    give!("ResetPlayerStamina", |g, id: Value| {
        if is_me(&id)
            && let Ok(p) = crate::ped_condition::me(&g.m)
        {
            let _ = crate::ped_condition::reset_stamina(&g.m, p);
        }
    });
    let is_me = mine.clone();
    give!("RestorePlayerStamina", |g, (id, share): (Value, Value)| {
        if let Some(share) = number(&share).and_then(crate::ped_condition::share)
            && is_me(&id)
            && let Ok(p) = crate::ped_condition::me(&g.m)
        {
            let _ = crate::ped_condition::restore_stamina(&g.m, p, share);
        }
    });
    let is_me = mine.clone();
    give!("SetPlayerHealthRechargeMultiplier", |g,
                                                (id, rate): (
        Value,
        Value
    )| {
        if let Some(rate) = number(&rate).and_then(crate::ped_condition::recharge)
            && is_me(&id)
            && let Ok(p) = crate::ped_condition::me(&g.m)
        {
            let _ = crate::ped_condition::health_recharge(&g.m, p, rate);
        }
    });
    let of_player = {
        let (g, me) = (g.clone(), me.clone());
        move |e: &Value| g.ped(e).and_then(|e| g.player_of(e, me()))
    };
    let p = of_player.clone();
    t.raw_set("IsPedAPlayer", lua.create_function(move |_, e: Value| Ok(p(&e).is_some()))?)?;
    t.raw_set("NetworkGetPlayerIndexFromPed", lua.create_function(move |_, e: Value| Ok(of_player(&e).map_or(-1, i64::from)))?)?;
    // A shared car's object ID, as the server knows it. Only a handle this game
    // has bound to one answers: a street car or a nearby car of the same model never does.
    for name in ["NetworkGetNetworkIdFromEntity", "VehToNet"] {
        let g = g.clone();
        t.raw_set(name, lua.create_function(move |_, e: Value| Ok(net_id(g.vehicle(&e))))?)?;
    }
    for name in ["NetworkGetEntityFromNetworkId", "NetToVeh"] {
        let g = g.clone();
        t.raw_set(name, lua.create_function(move |_, id: Value| Ok(g.number(net_vehicle(&id).filter(|v| g.exists(*v) && g.is(n::IS_ENTITY_A_VEHICLE, *v)))))?)?;
    }
    // What an entity hangs on (`ATTACH_ENTITY_TO_ENTITY`): a held player, a
    // prop on a body. The entity it hangs on directly, 0 for none.
    give!("GetEntityAttachedTo", |g, e: Value| g.number(g.entity(&e).and_then(|e| g.parent(e))));
    give!("IsEntityAttached", |g, e: Value| g.entity(&e).and_then(|e| g.parent(e)).is_some());
    give!("IsEntityAttachedToEntity", |g, (a, b): (Value, Value)| {
        match (g.entity(&a), g.entity(&b)) {
            (Some(a), Some(b)) => g.parent(a).is_some_and(|p| same(p, b)),
            _ => false,
        }
    });
    // Who runs an entity (`NetworkHasControlOfEntity`): this game, for its own
    // character, what only it has, and the shared cars and people the server
    // has it run. Asking for another's (`NetworkRequestControlOfEntity`) asks
    // the server to hand it over: true once it did (see [`Control`]).
    for (name, ask) in [("NetworkHasControlOfEntity", false), ("NetworkRequestControlOfEntity", true)] {
        let (g, me, view) = (g.clone(), me.clone(), view.clone());
        t.raw_set(name, lua.create_function(move |_, e: Value| {
            let Some(e) = g.entity(&e) else { return Ok(false) };
            let view = view();
            Ok(g.control(e, view.as_deref(), me(), ask, Instant::now()))
        })?)?;
    }
    // The layer's own: why a resource's ask went unanswered, once (nil else).
    {
        let (g, me, view) = (g.clone(), me.clone(), view.clone());
        t.raw_set("_control_refused", lua.create_function(move |_, ()| {
            let view = view();
            let here = g.me().and_then(|p| g.coords(p));
            Ok(g.control.borrow_mut().refused(view.as_deref(), me(), here, Instant::now()))
        })?)?;
    }
    give!("IsPedInAnyVehicle", |g, (e, _): (Value, Value)| g.ped(&e).is_some_and(|e| g.rides(e)));
    give!("GetVehiclePedIsIn", |g, (e, _): (Value, Value)| {
        let ped = g.ped(&e).filter(|e| g.rides(*e));
        g.number(ped.and_then(|e| g.ask(n::GET_VEHICLE_PED_IS_USING, &Args::new().guid(e).int(0))).map(|r| r.guid()))
    });
    give!("GetVehiclePedIsUsing", |g, e: Value| {
        g.number(g.ped(&e).and_then(|e| g.ask(n::GET_VEHICLE_PED_IS_USING, &Args::new().guid(e).int(0))).map(|r| r.guid()))
    });
    // Both fault inside the game when asked about anyone but the player in this
    // build (an access violation inside the native), and a fault there leaves
    // the game's native lock held: the game stands a second later. Asked of our
    // own ped only; anyone else reads as not entering.
    give!("GetVehiclePedIsEntering", |g, e: Value| {
        let ped = g.ped(&e).filter(|e| g.me().is_some_and(|p| same(p, *e)));
        g.number(ped.and_then(|e| g.ask(n::GET_VEHICLE_PED_IS_ENTERING, &Args::new().guid(e).int(0))).map(|r| r.guid()))
    });
    give!("IsPedGettingIntoAVehicle", |g, e: Value| {
        g.ped(&e).filter(|e| g.me().is_some_and(|p| same(p, *e))).is_some_and(|e| g.is(n::IS_PED_GETTING_INTO_A_VEHICLE, e))
    });

    give!("GetPedInVehicleSeat", |g, (e, seat): (Value, i32)| {
        g.number(g.vehicle(&e).and_then(|v| g.in_seat(v, seat)).flatten())
    });
    // Free only when the game says nobody sits there: not a seat whose occupant
    // didn't read, nor any seat of a car whose passenger count didn't read.
    give!("IsVehicleSeatFree", |g, (e, seat): (Value, i32)| {
        g.vehicle(&e).is_some_and(|v| g.passenger_seats(v).is_some() && g.in_seat(v, seat) == Some(None))
    });
    give!("GetVehicleMaxNumberOfPassengers", |g, e: Value| g.vehicle(&e).and_then(|v| g.passenger_seats(v)).unwrap_or(0));
    give!("GetVehicleClass", |g, e: Value| {
        // FiveM's answer for what is no vehicle is its first class, too.
        let model = g.vehicle(&e).and_then(|v| g.ask(n::GET_ENTITY_MODEL, &Args::new().guid(v))).map(|r| r.0[0]);
        model.map_or(0, |m| classes().get(&m).copied().unwrap_or(1))
    });
    // Nobody has found how this game keeps a plate's letters: an empty plate,
    // never a made-up one.
    give!("IsVehiclePreviouslyOwnedByPlayer", |_g, _e: Value| false);
    give!("IsPauseMenuActive", |_g, (): ()| crate::map_visibility::open());
    // GTA V's cash parts (3 HUD_CASH, 4 HUD_MP_CASH, 13 HUD_CASH_CHANGE) hide
    // this game's cash and bank for the frame; the other parts aren't found
    // in this game yet and change nothing.
    t.raw_set("HideHudComponentThisFrame", lua.create_function(|lua, id: Value| {
        let id = match id {
            Value::Integer(i) => Some(i64::from(i)),
            Value::Number(f) if f.fract() == 0.0 && f.abs() < 1e9 => Some(f as i64),
            _ => None,
        };
        if let Some(part) = hud_component(id) {
            crate::resources::hide_hud_this_frame(lua, part);
        }
        Ok(())
    })?)?;
    // The game's time of day, as the player sees it (the server's clock once
    // a server sets it).
    for (name, native) in [
        ("GetClockHours", n::GET_CLOCK_HOURS),
        ("GetClockMinutes", n::GET_CLOCK_MINUTES),
        ("GetClockSeconds", n::GET_CLOCK_SECONDS),
        ("GetClockDayOfWeek", n::GET_CLOCK_DAY_OF_WEEK),
        ("GetClockDayOfMonth", n::GET_CLOCK_DAY_OF_MONTH),
        ("GetClockMonth", n::GET_CLOCK_MONTH),
        ("GetClockYear", n::GET_CLOCK_YEAR),
    ] {
        let g = g.clone();
        t.raw_set(name, lua.create_function(move |_, ()| Ok(g.ask(native, &Args::new()).map_or(0, |r| r.int())))?)?;
    }
    give!("_vehicles", |g, (): ()| g.all(pool::vehicles()));
    give!("_peds", |g, (): ()| g.all(pool::peds()));
    give!("_objects", |_g, (): ()| Vec::<u32>::new());

    give!("AddBlipForCoord", |g, (x, y, z): (f32, f32, f32)| g.add_blip(x, y, z));
    give!("AddBlipForRadius", |_g, (_x, _y, _z, _radius): (f32, f32, f32, f32)| 0);
    give!("DoesBlipExist", |g, id: Value| g.raw_blip(&id).is_some());
    give!("RemoveBlip", |g, id: Value| g.remove_blip(&id));
    give!("SetBlipScale", |g, (id, scale): (Value, f32)| {
        if let Some(h) = g.raw_blip(&id).filter(|_| (0.1..=4.0).contains(&scale)) {
            let _ = g.m.call(n::SET_BLIP_SCALE, &Args::new().int(h).float(scale));
        }
    });
    // Moves only this resource's own blip, the way player blips and race
    // marks move theirs (`SET_BLIP_COORDS`); true when the game took it.
    give!("SetBlipCoords", |g, (id, x, y, z): (Value, f32, f32, f32)| {
        g.raw_blip(&id).filter(|_| blip_position(x, y, z)).is_some_and(|h| {
            let to = Args::new().int(h).vector(Vector3::new(x, y, z));
            let moved = g.m.call(n::SET_BLIP_COORDS, &to).is_some_and(|r| r.bool());
            if moved { crate::minimap::script_blip(h, Some([x, y])); }
            moved
        })
    });
    give!("SetBlipSprite", |g, (id, sprite): (Value, u32)| {
        // Only the title's observed chequered race sprite is known; the
        // FiveM's numeric sprite table is not the title's hash table.
        if let Some(h) = g.raw_blip(&id).filter(|_| sprite == 0x7fec_961b) {
            let _ = g.m.call(n::SET_BLIP_SPRITE, &Args::new().int(h).int(sprite as i32).bool(true));
        }
    });
    give!("SetBlipColour", |_g, (_id, _colour): (Value, i32)| ());
    give!("SetBlipAlpha", |_g, (_id, _alpha): (Value, i32)| ());

    // A thick ray, answered from where everything is: the nearest vehicle or
    // ped within its radius, if nothing stands between it and the one asking.
    let rays: Rc<RefCell<(u32, HashMap<u32, Ray>)>> = Rc::default();
    let (gg, kept) = (g.clone(), rays.clone());
    let cast = lua.create_function(move |_, a: mlua::Variadic<Value>| {
        let f = |i: usize| a.get(i).and_then(number).unwrap_or(0.0) as f32;
        let (from, to) = (Vector3::new(f(0), f(1), f(2)), Vector3::new(f(3), f(4), f(5)));
        let radius = f(6).clamp(0.0, 50.0);
        let flags = f(7) as i32;
        let asking = a.get(8).and_then(|v| gg.entity(v));
        let mut ray = Ray { at: (to.x, to.y, to.z), ..Ray::default() };
        if from.distance(to) <= FAR {
            let mut all = Vec::new();
            if flags & 2 != 0 || flags == -1 {
                all.extend(pool::vehicles().unwrap_or_default());
            }
            if flags & (4 | 8) != 0 || flags == -1 {
                all.extend(pool::peds().unwrap_or_default());
            }
            let mut near: Vec<(f32, Guid, Vector3)> = all
                .into_iter()
                .filter(|e| asking.is_none_or(|a| !same(a, *e)))
                .filter_map(|e| {
                    let at = gg.coords(e)?;
                    let (off, along) = beside(from, to, at);
                    // About half a car's width on top of the ray's own.
                    (off <= radius + 1.0).then_some((along, e, at))
                })
                .collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            let seen = near.into_iter().take(8).find(|(_, e, _)| asking.is_none_or(|a| gg.sees(a, *e, 17)));
            if let Some((_, e, at)) = seen {
                ray = Ray { hit: true, at: (at.x, at.y, at.z), entity: gg.number(Some(e)) };
            }
        }
        let mut k = kept.borrow_mut();
        if k.1.len() >= 64 {
            k.1.clear();
        }
        k.0 = k.0 % 0x7FFF_FFFF + 1;
        let id = k.0;
        k.1.insert(id, ray);
        Ok(id)
    })?;
    for name in ["StartShapeTestCapsule", "StartShapeTestSweptSphere", "StartExpensiveSynchronousShapeTestLosProbe", "StartShapeTestRay", "StartShapeTestLosProbe"] {
        t.raw_set(name, cast.clone())?;
    }
    t.raw_set("GetShapeTestResult", lua.create_function(move |_, id: Value| {
        let ray = number(&id).and_then(|id| rays.borrow_mut().1.remove(&(id as u32)));
        let r = ray.unwrap_or_default();
        Ok((if ray.is_some() { 2 } else { 0 }, i32::from(r.hit), r.at.0, r.at.1, r.at.2, 0.0, 0.0, 1.0, r.entity))
    })?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FiveM's explosion types become the game's kinds where they are known (STICKYBOMB, 2, is
    /// the game's 1); any other makes nothing and says why.
    #[test]
    fn fivem_blasts_use_the_known_kinds_only() {
        use crate::vehicle_lights::tests::fake_host;
        let m = fake_host::test_mod();
        let vm = Vm::new("heist", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game {
            m,
            handles: RefCell::default(),
            said: RefCell::default(),
            blips: RefCell::default(),
            control: RefCell::default(),
        });
        add(&g, &vm, &t, Rc::new(|| None), Rc::new(|| None)).unwrap();
        vm.lua().globals().set("game", t).unwrap();
        fake_host::take_calls();
        let said = vm
            .eval("return { game.AddExplosion(1, 2, 3, 2, 9, true, false, 0.5), game.AddExplosion(1, 2, 3, 7, 1, true, false, 1), game.AddExplosion(0/0, 2, 3, 0, 1, true, false, 1) }")
            .unwrap();
        assert_eq!(said[0], serde_json::Value::Null, "{said}");
        assert!(
            said[1]
                .as_str()
                .unwrap()
                .contains("explosion type 7 has no kind known in this game (not checked)"),
            "{said}"
        );
        assert!(
            said[2].as_str().unwrap().contains("the place is no number"),
            "{said}"
        );
        let made: Vec<_> = fake_host::take_calls()
            .into_iter()
            .filter(|(h, _)| *h == n::ADD_EXPLOSION)
            .map(|(_, a)| a)
            .collect();
        let want = Args::new()
            .vector(Vector3::new(1.0, 2.0, 3.0))
            .int(1)
            .float(4.0)
            .bool(true)
            .bool(false)
            .float(0.5);
        assert_eq!(
            made,
            [want.slots().to_vec()],
            "the damage scale within 0 to 4"
        );
        let said = vm
            .eval("return { game.IsExplosionInSphere(3, 1, 2, 3, 5) }")
            .unwrap();
        assert_eq!(said, serde_json::json!([false]));
        let said = vm
            .eval("return { game.IsExplosionInSphere(5, 1, 2, 3, 5) }")
            .unwrap();
        assert_eq!(said[0], false);
        assert!(
            said[1].as_str().unwrap().contains("explosion type 5"),
            "{said}"
        );
        let asked: Vec<u64> = fake_host::take_calls()
            .into_iter()
            .filter(|(h, _)| *h == n::IS_EXPLOSION_IN_SPHERE)
            .map(|(_, a)| a[0])
            .collect();
        assert_eq!(asked, [2], "the molotov's kind; type 5 never asked");
    }

    #[test]
    fn the_spawn_list_gives_classes() {
        let c = classes();
        assert!(c.len() > 200);
        // A police Stanier is a taxi and a plain one, too: the police's word holds.
        assert_eq!(c[&0xbf0a_70c5_2349_c98f], 18);
        assert_eq!(c[&0x3b06_70be_a710_2573], 18, "an ambulance");
        assert_eq!(c[&0x833f_7939_ecb6_a4e3], 19, "a tank");
        assert_eq!(c[&0x9132_b1fa_6b15_6c7c], 7, "a supercar");
    }

    fn shared(id: u32) -> larp_net::NetObject {
        larp_net::NetObject {
            auto_place: false,
            id,
            owner: 2,
            kind: larp_net::ObjectKind::Vehicle,
            model: 0x1234,
            pos: [0.0; 3],
            heading: 0.0,
            tag: 0,
            parked_source: None,
            street: None,
            paint_epoch: None,
            paint: None,
            owner_epoch: 0,
            preset: None, looks: None,
        }
    }

    fn handle(low: u64) -> Guid {
        Guid {
            low,
            high: 0x7a_0001,
        }
    }

    /// A ped's dead, ragdolled and male reads are the game's, for a ped only.
    #[test]
    fn ped_states_are_the_games() {
        use crate::vehicle_lights::tests::fake_host;
        let m = fake_host::test_mod();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        fake_host::answer(n::IS_ENTITY_A_PED, 1);
        fake_host::answer(n::IS_PED_DEAD_OR_DYING, 1);
        fake_host::answer(n::IS_PED_RAGDOLL, 1);
        fake_host::answer(n::IS_PED_MALE, 0);
        let vm = Vm::new("peds", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game { m, handles: RefCell::default(), said: RefCell::default(), blips: RefCell::default(), control: RefCell::default() });
        let ped = g.number(Some(Guid { low: 41, high: 42 }));
        add(&g, &vm, &t, Rc::new(|| None), Rc::new(|| None)).unwrap();
        vm.lua().globals().set("game", t).unwrap();
        vm.lua().globals().set("ped", ped).unwrap();
        let said = vm.eval("return {game.IsPedDeadOrDying(ped, true), game.IsPedRagdoll(ped), game.IsPedMale(ped), game.IsPedRagdoll(0), game.IsPedDeadOrDying(nil)}").unwrap();
        assert_eq!(said, serde_json::json!([true, true, false, false, false]));
        let calls = fake_host::take_calls();
        assert!(calls.iter().any(|(h, a)| *h == n::IS_PED_DEAD_OR_DYING && a.len() == 3 && a[2] == 1), "with its bool: {calls:?}");
    }

    /// `GetEntityVelocity` asks for the entity as a whole, as SixM's own reads do.
    #[test]
    fn velocity_is_read_for_the_whole_entity() {
        use crate::vehicle_lights::tests::fake_host;
        let m = fake_host::test_mod();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        let vm = Vm::new("velocity", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game { m, handles: RefCell::default(), said: RefCell::default(), blips: RefCell::default(), control: RefCell::default() });
        let ped = g.number(Some(Guid { low: 41, high: 42 }));
        add(&g, &vm, &t, Rc::new(|| None), Rc::new(|| None)).unwrap();
        vm.lua().globals().set("game", t).unwrap();
        vm.lua().globals().set("ped", ped).unwrap();
        fake_host::take_calls();
        vm.eval("return game.GetEntityVelocity(ped)").unwrap();
        let calls = fake_host::take_calls();
        let whole = u64::from(crate::world::VELOCITY_WHOLE as u32);
        assert!(calls.iter().any(|(h, a)| *h == n::GET_ENTITY_VELOCITY && a.len() == 3 && a[2] == whole), "{calls:?}");
        assert!(calls.iter().all(|(h, a)| *h != n::GET_ENTITY_VELOCITY || a[2] == whole), "{calls:?}");
    }

    /// A heading the game gives is in degrees, north a real 0, for the scripts
    /// and the layer alike; one it doesn't give is 0 for the scripts but nil
    /// for the layer, never north.
    #[test]
    fn a_heading_that_doesnt_read_is_nil_for_the_layer() {
        use crate::vehicle_lights::tests::fake_host;
        let m = fake_host::test_mod();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        let vm = Vm::new("heading", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game { m, handles: RefCell::default(), said: RefCell::default(), blips: RefCell::default(), control: RefCell::default() });
        let ped = g.number(Some(Guid { low: 41, high: 42 }));
        add(&g, &vm, &t, Rc::new(|| None), Rc::new(|| None)).unwrap();
        vm.lua().globals().set("game", t).unwrap();
        vm.lua().globals().set("ped", ped).unwrap();
        // The game answers 0: north, a number for both.
        let said = vm.eval("return {game.GetEntityHeading(ped), game._heading(ped)}").unwrap();
        assert_eq!(said, serde_json::json!([0, 0]));
        // A quarter turn, which the game gives in radians.
        fake_host::answer(n::GET_ENTITY_HEADING, u64::from(std::f32::consts::FRAC_PI_2.to_bits()));
        new_frame();
        let said = vm.eval("return {game.GetEntityHeading(ped), game._heading(ped)}").unwrap();
        assert!(said.as_array().unwrap().iter().all(|h| (h.as_f64().unwrap() - 90.0).abs() < 1e-3), "{said}");
        // The game doesn't answer, or there is no such entity.
        fake_host::fail(n::GET_ENTITY_HEADING, true);
        new_frame();
        let said = vm.eval("return {game.GetEntityHeading(ped), game._heading(ped) == nil, game._heading(0) == nil, game._heading(nil) == nil}").unwrap();
        assert_eq!(said, serde_json::json!([0, true, true, true]));
    }

    /// Blood, wetness, ragdoll and the knock-off state change our own ped
    /// only; ragdoll off waits while it lies limp; a shake needs a name this
    /// game was seen to take.
    #[test]
    fn own_looks_ragdoll_and_camera_shakes() {
        use crate::vehicle_lights::tests::fake_host;
        let m = fake_host::test_mod();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        fake_host::answer(n::IS_ENTITY_A_PED, 1);
        fake_host::answer(n::PLAYER_PED_ID, 41);
        let vm = Vm::new("looks", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game { m, handles: RefCell::default(), said: RefCell::default(), blips: RefCell::default(), control: RefCell::default() });
        let mine = g.number(Some(Guid { low: 41, high: 0 }));
        let other = g.number(Some(Guid { low: 51, high: 0 }));
        add(&g, &vm, &t, Rc::new(|| Some(7)), Rc::new(|| None)).unwrap();
        vm.lua().globals().set("game", t).unwrap();
        vm.lua().globals().set("mine", mine).unwrap();
        vm.lua().globals().set("other", other).unwrap();
        let _ = fake_host::take_calls();
        let made = |native: u64| -> Vec<Vec<u64>> {
            fake_host::take_calls().into_iter().filter(|(h, _)| *h == native).map(|(_, a)| a).collect()
        };

        vm.eval("game.ClearPedBloodDamage(mine) game.ClearPedEnvDirt(mine) game.ClearPedWetness(mine) game.ClearPedBloodDamage(other) game.ClearPedWetness(other) game.ClearPedEnvDirt(nil)").unwrap();
        let calls = fake_host::take_calls();
        let of = |native: u64| calls.iter().filter(|(h, _)| *h == native).map(|(_, a)| a.clone()).collect::<Vec<_>>();
        assert_eq!(of(n::CLEAR_PED_BLOOD_DAMAGE), [vec![41, 0], vec![41, 0]], "blood and dirt, ours only");
        assert_eq!(of(n::CLEAR_PED_WETNESS), [vec![41, 0]]);
        assert!(of(n::CLEAR_PED_ENV_DIRT).is_empty());

        vm.eval("game.SetPedCanRagdoll(mine, false) game.SetPedCanRagdoll(other, false)").unwrap();
        assert_eq!(made(n::SET_PED_CAN_RAGDOLL), [vec![41, 0, 0]], "standing: off");
        fake_host::answer(n::IS_PED_RAGDOLL, 1);
        vm.eval("game.SetPedCanRagdoll(mine, false)").unwrap();
        assert!(made(n::SET_PED_CAN_RAGDOLL).is_empty(), "lying limp: not now");
        vm.eval("game.SetPedCanRagdoll(mine, true) game.SetPedCanRagdoll(mine, 1)").unwrap();
        assert_eq!(made(n::SET_PED_CAN_RAGDOLL), [vec![41, 0, 1], vec![41, 0, 1]], "on is always safe");
        fake_host::answer(n::IS_PED_RAGDOLL, 0);

        vm.eval("game.SetPedCanBeKnockedOffVehicle(mine, 1) game.SetPedCanBeKnockedOffVehicle(mine, 2) game.SetPedCanBeKnockedOffVehicle(mine, 9) game.SetPedCanBeKnockedOffVehicle(other, 1)").unwrap();
        assert_eq!(made(n::SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE), [vec![41, 0, 1], vec![41, 0, 2]]);

        let started = vm.eval("return { game.ShakeGameplayCam('DRUNK_SHAKE', 1.0), game.ShakeGameplayCam('ROAD_VIBRATION_SHAKE', 1.0), game.ShakeGameplayCam(42, 1.0), game.ShakeGameplayCam('HAND_SHAKE', 0/0) }").unwrap();
        assert_eq!(started, serde_json::json!([true, false, false, false]));
        assert_eq!(made(n::SHAKE_GAMEPLAY_CAM), [vec![0x3820_8C89, u64::from(1.0f32.to_bits())]]);
        vm.eval("game.SetGameplayCamShakeAmplitude(50) game.StopGameplayCamShaking(true) game.StopGameplayCamShaking()").unwrap();
        let calls = fake_host::take_calls();
        assert!(calls.contains(&(n::SET_GAMEPLAY_CAM_SHAKE_AMPLITUDE, vec![u64::from(10.0f32.to_bits())])), "{calls:?}");
        let stops: Vec<_> = calls.iter().filter(|(h, _)| *h == n::STOP_GAMEPLAY_CAM_SHAKING).map(|(_, a)| a.clone()).collect();
        assert_eq!(stops, [vec![1], vec![0]]);
        fake_host::answer(n::IS_GAMEPLAY_CAM_SHAKING, 1);
        assert_eq!(vm.eval("return game.IsGameplayCamShaking()").unwrap(), serde_json::json!(true));
    }

    /// Sweat, the combat walk, the time in and under water and the turn of
    /// the head: our own character only, and each says whether it went on.
    #[test]
    fn own_sweat_walk_water_and_head_by_fivem_names() {
        use crate::vehicle_lights::tests::fake_host;
        let m = fake_host::test_mod();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        fake_host::answer(n::IS_ENTITY_A_PED, 1);
        fake_host::answer(n::PLAYER_PED_ID, 41);
        let vm = Vm::new("body", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game { m, handles: RefCell::default(), said: RefCell::default(), blips: RefCell::default(), control: RefCell::default() });
        let mine = g.number(Some(Guid { low: 41, high: 0 }));
        let other = g.number(Some(Guid { low: 51, high: 0 }));
        add(&g, &vm, &t, Rc::new(|| Some(7)), Rc::new(|| None)).unwrap();
        vm.lua().globals().set("game", t).unwrap();
        vm.lua().globals().set("mine", mine).unwrap();
        vm.lua().globals().set("other", other).unwrap();
        let _ = fake_host::take_calls();
        let took = vm
            .eval(
                "return { game.SetPedSweat(mine, 150), game.SetPedSweat(other, 50), game.SetPedSweat(mine, 'x'),
                    game.SetPedUsingActionMode(mine, true, -1, 'DEFAULT_ACTION'), game.SetPedUsingActionMode(other, true),
                    game.SetPedMaxTimeInWater(mine, 5), game.SetPedMaxTimeUnderwater(mine, 9000), game.SetPedMaxTimeUnderwater(other, 5),
                    game.SetPedCanHeadIk(mine, false), game.SetPedCanHeadIk(other, 0) }",
            )
            .unwrap();
        assert_eq!(took, serde_json::json!([true, false, false, true, false, true, true, false, true, false]));
        let f = |x: f32| u64::from(x.to_bits());
        let seen: Vec<_> = fake_host::take_calls()
            .into_iter()
            .filter(|(h, _)| [n::SET_PED_SWEAT, n::SET_PED_USING_ACTION_MODE, n::SET_PED_MAX_TIME_IN_WATER, n::SET_PED_MAX_TIME_UNDERWATER, n::SET_PED_CAN_HEAD_IK].contains(h))
            .collect();
        assert_eq!(
            seen,
            [
                (n::SET_PED_SWEAT, vec![41, 0, f(100.0)]),
                (n::SET_PED_USING_ACTION_MODE, vec![41, 0, 1, 0xFFFF_FFFF]),
                (n::SET_PED_MAX_TIME_IN_WATER, vec![41, 0, f(5.0)]),
                (n::SET_PED_MAX_TIME_UNDERWATER, vec![41, 0, f(3600.0)]),
                (n::SET_PED_CAN_HEAD_IK, vec![41, 0, 0]),
            ]
        );
        fake_host::answer(n::IS_PED_USING_ACTION_MODE, 1);
        assert_eq!(vm.eval("return { game.IsPedUsingActionMode(mine), game.IsPedUsingActionMode(other) }").unwrap(), serde_json::json!([true, false]));
    }

    /// Swimming, sprinting and aiming are the game's for our own ped and
    /// player only; falling, water and height for any entity we were given.
    #[test]
    fn movement_states_are_the_games() {
        use crate::vehicle_lights::tests::fake_host;
        let m = fake_host::test_mod();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        fake_host::answer(n::IS_ENTITY_A_PED, 1);
        fake_host::answer(n::PLAYER_PED_ID, 41);
        for native in [n::IS_PED_SWIMMING, n::IS_PED_SWIMMING_UNDER_WATER, n::IS_PED_SPRINTING, n::IS_PED_FALLING, n::IS_ENTITY_IN_WATER, n::IS_PLAYER_FREE_AIMING] {
            fake_host::answer(native, 1);
        }
        fake_host::answer(n::GET_ENTITY_SUBMERGED_LEVEL, u64::from(0.5f32.to_bits()));
        fake_host::answer(n::GET_ENTITY_HEIGHT_ABOVE_GROUND, u64::from(12.5f32.to_bits()));
        let vm = Vm::new("moves", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game { m, handles: RefCell::default(), said: RefCell::default(), blips: RefCell::default(), control: RefCell::default() });
        let mine = g.number(Some(Guid { low: 41, high: 0 }));
        let other = g.number(Some(Guid { low: 51, high: 0 }));
        add(&g, &vm, &t, Rc::new(|| Some(7)), Rc::new(|| None)).unwrap();
        vm.lua().globals().set("game", t).unwrap();
        vm.lua().globals().set("mine", mine).unwrap();
        vm.lua().globals().set("other", other).unwrap();
        let said = vm.eval("return {game.IsPedSwimming(mine), game.IsPedSwimmingUnderWater(mine), game.IsPedSprinting(mine), game.IsPedFalling(mine), game.IsEntityInWater(mine), game.GetEntitySubmergedLevel(mine), game.GetEntityHeightAboveGround(mine), game.IsPlayerFreeAiming(7)}").unwrap();
        assert_eq!(said, serde_json::json!([true, true, true, true, true, 0.5, 12.5, true]));
        // Another ped: the own-ped reads stay false, the rest are asked.
        let said = vm.eval("return {game.IsPedSwimming(other), game.IsPedSwimmingUnderWater(other), game.IsPedSprinting(other), game.IsPedFalling(other), game.IsEntityInWater(other)}").unwrap();
        assert_eq!(said, serde_json::json!([false, false, false, true, true]));
        // Nothing, or another player: false and 0.
        let said = vm.eval("return {game.IsPedSwimming(0), game.IsPedFalling(nil), game.IsEntityInWater('x'), game.GetEntitySubmergedLevel(0), game.GetEntityHeightAboveGround(nil), game.IsPlayerFreeAiming(8), game.IsPlayerFreeAiming(nil)}").unwrap();
        assert_eq!(said, serde_json::json!([false, false, false, 0, 0, false, false]));
        let calls = fake_host::take_calls();
        assert!(calls.iter().all(|(h, a)| *h != n::IS_PED_SWIMMING || a[0] == 41), "own ped only: {calls:?}");
        assert!(calls.iter().any(|(h, a)| *h == n::GET_ENTITY_HEIGHT_ABOVE_GROUND && a.len() == 3 && a[2] == 0), "with its bool: {calls:?}");
        assert!(calls.iter().any(|(h, a)| *h == n::IS_PLAYER_FREE_AIMING && a == &[0]), "player index 0: {calls:?}");
    }

    /// Shooting, reloading, melee and the gaits: the game's answer for our
    /// own ped, false for anyone else and for nothing.
    #[test]
    fn combat_and_gait_states_are_our_peds() {
        use crate::vehicle_lights::tests::fake_host;
        const READS: [(&str, u64); 8] = [
            ("IsPedShooting", n::IS_PED_SHOOTING),
            ("IsPedReloading", n::IS_PED_RELOADING),
            ("IsPedInMeleeCombat", n::IS_PED_IN_MELEE_COMBAT),
            ("IsPedClimbing", n::IS_PED_CLIMBING),
            ("IsPedJumping", n::IS_PED_JUMPING),
            ("IsPedRunning", n::IS_PED_RUNNING),
            ("IsPedWalking", n::IS_PED_WALKING),
            ("IsPedStill", n::IS_PED_STILL),
        ];
        let m = fake_host::test_mod();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        fake_host::answer(n::IS_ENTITY_A_PED, 1);
        fake_host::answer(n::PLAYER_PED_ID, 41);
        for (_, native) in READS {
            fake_host::answer(native, 1);
        }
        let vm = Vm::new("states", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game { m, handles: RefCell::default(), said: RefCell::default(), blips: RefCell::default(), control: RefCell::default() });
        let mine = g.number(Some(Guid { low: 41, high: 0 }));
        let other = g.number(Some(Guid { low: 51, high: 0 }));
        add(&g, &vm, &t, Rc::new(|| Some(7)), Rc::new(|| None)).unwrap();
        vm.lua().globals().set("game", t).unwrap();
        vm.lua().globals().set("mine", mine).unwrap();
        vm.lua().globals().set("other", other).unwrap();
        for (name, native) in READS {
            let said = vm.eval(&format!("return {{game.{name}(mine), game.{name}(other), game.{name}(0), game.{name}(nil)}}")).unwrap();
            assert_eq!(said, serde_json::json!([true, false, false, false]), "{name}");
            let calls = fake_host::take_calls();
            assert!(calls.iter().any(|(h, a)| *h == native && a[0] == 41), "{name} asked of our ped: {calls:?}");
            assert!(calls.iter().all(|(h, a)| *h != native || a[0] == 41), "{name} our ped only: {calls:?}");
        }
    }

    /// HasPedGotWeapon and SetCurrentPedWeapon: our own ped only, FiveM's
    /// numbers signed or not, and a weapon is only ever selected, never given.
    #[test]
    fn weapons_are_our_peds_and_only_selected() {
        use crate::vehicle_lights::tests::fake_host;
        const PISTOL: u64 = 0x362c_337e;
        const RIFLE: u64 = 0x13a8_dc79;
        let m = fake_host::test_mod();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        fake_host::answer(n::IS_ENTITY_A_PED, 1);
        fake_host::answer(n::PLAYER_PED_ID, 41);
        fake_host::answer(n::HAS_PED_GOT_WEAPON, 1);
        // The pistol is in hand (GET_CURRENT_PED_WEAPON says nothing here).
        fake_host::answer(n::_GET_PED_CURRENT_HELD_WEAPON, PISTOL);
        let vm = Vm::new("weapons", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game { m, handles: RefCell::default(), said: RefCell::default(), blips: RefCell::default(), control: RefCell::default() });
        let mine = g.number(Some(Guid { low: 41, high: 0 }));
        let other = g.number(Some(Guid { low: 51, high: 0 }));
        add(&g, &vm, &t, Rc::new(|| Some(7)), Rc::new(|| None)).unwrap();
        vm.lua().globals().set("game", t).unwrap();
        vm.lua().globals().set("mine", mine).unwrap();
        vm.lua().globals().set("other", other).unwrap();
        let asked = |native: u64| -> Vec<Vec<u64>> {
            fake_host::take_calls().into_iter().filter(|(h, _)| *h == native).map(|(_, a)| a).collect()
        };

        let said = vm
            .eval("return {game.HasPedGotWeapon(mine, 0x13a8dc79, false), game.HasPedGotWeapon(other, 0x13a8dc79), game.HasPedGotWeapon(mine, 0), game.HasPedGotWeapon(mine, 'x'), game.HasPedGotWeapon(mine, 1.5)}")
            .unwrap();
        assert_eq!(said, serde_json::json!([true, false, false, false, false]));
        assert_eq!(asked(n::HAS_PED_GOT_WEAPON), vec![vec![41, 0, RIFLE, 0, 0]]);
        fake_host::answer(n::HAS_PED_GOT_WEAPON, 0);
        assert_eq!(vm.eval("return game.HasPedGotWeapon(mine, 0x13a8dc79)").unwrap(), serde_json::json!(false));
        fake_host::answer(n::HAS_PED_GOT_WEAPON, 1);

        crate::story::test_free_roam(|| {
            // The one in hand is left alone; another carried one is drawn;
            // GTA V's WEAPON_UNARMED (signed, as GetHashKey gives it) is bare hands.
            vm.load("s", "game.SetCurrentPedWeapon(mine, 0x362c337e, true) game.SetCurrentPedWeapon(mine, 0x13a8dc79, true) game.SetCurrentPedWeapon(mine, -1569615261, true) game.SetCurrentPedWeapon(other, 0x13a8dc79, true) game.SetCurrentPedWeapon(mine, 0, true)").unwrap();
            let calls = fake_host::take_calls();
            let set: Vec<_> = calls.iter().filter(|(h, _)| *h == n::SET_CURRENT_PED_WEAPON).map(|(_, a)| a.clone()).collect();
            assert_eq!(set, vec![vec![41, 0, RIFLE, 1, 0, 0, 0, 0], vec![41, 0, crate::world::UNARMED, 1, 0, 0, 0, 0]]);
            // Not carried: nothing drawn and nothing given.
            fake_host::answer(n::HAS_PED_GOT_WEAPON, 0);
            vm.load("s", "game.SetCurrentPedWeapon(mine, 0x13a8dc79, true)").unwrap();
            let calls = fake_host::take_calls();
            assert!(calls.iter().all(|(h, _)| *h != n::SET_CURRENT_PED_WEAPON && *h != n::_GIVE_WEAPON_TO_PED_BY_DESCRIPTOR), "{calls:?}");
            // Dead: nothing.
            fake_host::answer(n::HAS_PED_GOT_WEAPON, 1);
            fake_host::answer(n::IS_ENTITY_DEAD, 1);
            vm.load("s", "game.SetCurrentPedWeapon(mine, 0x13a8dc79, true)").unwrap();
            assert!(asked(n::SET_CURRENT_PED_WEAPON).is_empty());
            fake_host::answer(n::IS_ENTITY_DEAD, 0);
        });
    }

    /// The seat our ped walks to is the game's answer; anyone else's, and
    /// nothing, reads -3.
    #[test]
    fn seat_trying_to_enter_is_our_peds() {
        use crate::vehicle_lights::tests::fake_host;
        let m = fake_host::test_mod();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        fake_host::answer(n::IS_ENTITY_A_PED, 1);
        fake_host::answer(n::PLAYER_PED_ID, 41);
        fake_host::answer(n::GET_SEAT_PED_IS_TRYING_TO_ENTER, u64::from(-1i32 as u32));
        let vm = Vm::new("seat", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game { m, handles: RefCell::default(), said: RefCell::default(), blips: RefCell::default(), control: RefCell::default() });
        let mine = g.number(Some(Guid { low: 41, high: 0 }));
        let other = g.number(Some(Guid { low: 51, high: 0 }));
        add(&g, &vm, &t, Rc::new(|| Some(7)), Rc::new(|| None)).unwrap();
        vm.lua().globals().set("game", t).unwrap();
        vm.lua().globals().set("mine", mine).unwrap();
        vm.lua().globals().set("other", other).unwrap();
        let f = "game.GetSeatPedIsTryingToEnter";
        let said = vm.eval(&format!("return {{{f}(mine), {f}(other), {f}(0), {f}(nil)}}")).unwrap();
        assert_eq!(said, serde_json::json!([-1, -3, -3, -3]));
        let calls = fake_host::take_calls();
        let asked: Vec<_> = calls.iter().filter(|(h, _)| *h == n::GET_SEAT_PED_IS_TRYING_TO_ENTER).collect();
        assert_eq!(asked.len(), 1, "asked once, of our ped: {calls:?}");
        assert_eq!(asked[0].1[0], 41);
    }

    /// The kind of a listed car's model is asked by the number the layer has
    /// for its name, with no such car read first; an unlisted number's never.
    #[test]
    fn a_listed_cars_kind_is_asked_with_none_in_sight() {
        use crate::vehicle_lights::tests::fake_host;
        let m = fake_host::test_mod();
        fake_host::answer(n::IS_MODEL_A_VEHICLE, 1);
        fake_host::answer(n::IS_THIS_MODEL_A_CAR, 1);
        let vm = Vm::new("cars", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game { m, handles: RefCell::default(), said: RefCell::default(), blips: RefCell::default(), control: RefCell::default() });
        add(&g, &vm, &t, Rc::new(|| Some(7)), Rc::new(|| None)).unwrap();
        vm.lua().globals().set("game", t).unwrap();
        // The low 53 bits of an emerus and of a bmx.
        let said = vm
            .eval("local emerus, bmx = 5262238677298300, 5997068260830155 return {game.IsModelAVehicle(emerus), game.IsThisModelACar(emerus), game.IsThisModelABike(emerus), game.IsThisModelABike(bmx), game.IsThisModelABicycle(bmx), game.IsModelAVehicle(12345)}")
            .unwrap();
        assert_eq!(said, serde_json::json!([true, true, false, true, true, false]));
        let calls = fake_host::take_calls();
        let asked: Vec<_> = calls.iter().filter(|(h, _)| *h == n::IS_MODEL_A_VEHICLE).collect();
        assert_eq!(asked.len(), 1, "{calls:?}");
        assert_eq!(asked[0].1[0], 0x9132_b1fa_6b15_6c7c, "the whole model");
    }

    /// Seats, wheels and bike kinds are read from a model or car a script was
    /// given; the two writes go only to a car this game runs, and only with a
    /// sane speed.
    #[test]
    fn vehicle_ground_seats_and_wheels() {
        use crate::vehicle_lights::tests::fake_host;
        const BMX: u64 = 0x70d5_4e4d_4361_6bcb;
        let m = fake_host::test_mod();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        fake_host::answer(n::IS_ENTITY_A_VEHICLE, 1);
        fake_host::answer(n::IS_ENTITY_A_PED, 0);
        fake_host::answer(n::PLAYER_PED_ID, 41);
        fake_host::answer(n::GET_ENTITY_MODEL, BMX);
        fake_host::answer(n::GET_VEHICLE_MODEL_NUMBER_OF_SEATS, 1);
        fake_host::answer(n::IS_VEHICLE_ON_ALL_WHEELS, 1);
        fake_host::answer(n::vehicle::SET_VEHICLE_ON_GROUND_PROPERLY, 1);
        let vm = Vm::new("cars", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game { m, handles: RefCell::default(), said: RefCell::default(), blips: RefCell::default(), control: RefCell::default() });
        let car = g.number(Some(Guid { low: 61, high: 0 }));
        add(&g, &vm, &t, Rc::new(|| Some(7)), Rc::new(|| None)).unwrap();
        vm.lua().globals().set("game", t).unwrap();
        vm.lua().globals().set("car", car).unwrap();

        let said = vm
            .eval("local m = game.GetEntityModel(car) return {game.GetVehicleModelNumberOfSeats(m), game.IsThisModelABike(m), game.IsThisModelABicycle(m), game.IsVehicleOnAllWheels(car), game.GetVehicleModelNumberOfSeats(12345), game.IsThisModelABicycle(12345), game.IsVehicleOnAllWheels(0)}")
            .unwrap();
        assert_eq!(said, serde_json::json!([1, true, true, true, 0, false, false]));
        // A model the script never got from the game is never asked about.
        let calls = fake_host::take_calls();
        assert_eq!(calls.iter().filter(|(h, _)| *h == n::GET_VEHICLE_MODEL_NUMBER_OF_SEATS).count(), 1, "{calls:?}");

        assert_eq!(vm.eval("return game.SetVehicleOnGroundProperly(car)").unwrap(), serde_json::json!(true));
        assert_eq!(vm.eval("return game.SetVehicleOnGroundProperly(0)").unwrap(), serde_json::json!(false));
        vm.load("s", "game.SetVehicleForwardSpeed(car, 12.5) game.SetVehicleForwardSpeed(car, 0/0) game.SetVehicleForwardSpeed(car, 1e9) game.SetVehicleForwardSpeed(0, 3)").unwrap();
        let calls = fake_host::take_calls();
        let ground: Vec<_> = calls.iter().filter(|(h, _)| *h == n::vehicle::SET_VEHICLE_ON_GROUND_PROPERLY).collect();
        assert_eq!(ground.len(), 1, "{calls:?}");
        assert_eq!(ground[0].1[0], 61);
        let speed: Vec<_> = calls.iter().filter(|(h, _)| *h == n::vehicle::SET_VEHICLE_FORWARD_SPEED).collect();
        assert_eq!(speed.len(), 1, "only the sane speed on a real car: {calls:?}");
        assert_eq!(f32::from_bits(speed[0].1[2] as u32), 12.5, "{speed:?}");
    }

    /// Dirt goes to the game at its own scale (FiveM's 0 to 15 over 15) and
    /// reads back as set; a decal wash takes the amount as given.
    #[test]
    fn vehicle_dirt_goes_to_the_game() {
        use crate::vehicle_lights::tests::fake_host;
        let m = fake_host::test_mod();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        fake_host::answer(n::IS_ENTITY_A_VEHICLE, 1);
        fake_host::answer(n::_GET_VEHICLE_DIRT_LEVEL, u64::from(0.25f32.to_bits()));
        let vm = Vm::new("dirt", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game {
            m,
            handles: RefCell::default(),
            said: RefCell::default(),
            blips: RefCell::default(),
            control: RefCell::default(),
        });
        let car = g.number(Some(Guid { low: 63, high: 0 }));
        add(&g, &vm, &t, Rc::new(|| Some(7)), Rc::new(|| None)).unwrap();
        vm.lua().globals().set("game", t).unwrap();
        vm.lua().globals().set("car", car).unwrap();

        let before = vm.eval("return game.GetVehicleDirtLevel(car)").unwrap();
        assert_eq!(
            before,
            serde_json::json!(3.75),
            "the game's reading, 0.25 of 15"
        );
        let _ = fake_host::take_calls();
        vm.load("s", "game.SetVehicleDirtLevel(car, 7.5) game.SetVehicleDirtLevel(car, 99) game.SetVehicleDirtLevel(car, 0/0) game.SetVehicleDirtLevel(0, 3) game.WashDecalsFromVehicle(car, 1.0) game.WashDecalsFromVehicle(car, 0/0)").unwrap();
        let calls = fake_host::take_calls();
        let of = |native: u64| -> Vec<f32> {
            calls
                .iter()
                .filter(|(h, a)| *h == native && a[0] == 63)
                .map(|(_, a)| f32::from_bits(a[2] as u32))
                .collect()
        };
        assert_eq!(of(n::SET_VEHICLE_DIRT_LEVEL), [0.5, 1.0], "{calls:?}");
        assert_eq!(of(n::_WASH_DECALS_FROM_VEHICLE), [1.0]);
        let after = vm
            .eval("return game.GetVehicleDirtLevel(car)")
            .unwrap()
            .as_f64()
            .unwrap();
        assert!(
            (after - 15.0).abs() < 1e-6,
            "what was set last, until the reader proves itself: {after}"
        );
        assert_eq!(
            vm.eval("return game.GetVehicleDirtLevel(0)").unwrap(),
            serde_json::json!(0)
        );
    }

    /// A door comes off the car our ped drives, by this game's door order;
    /// a car someone else drives, and a door that isn't one, are left alone.
    #[test]
    fn door_broken_only_on_the_car_we_drive() {
        use crate::vehicle_lights::tests::fake_host;
        let m = fake_host::test_mod();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        fake_host::answer(n::IS_ENTITY_A_VEHICLE, 1);
        fake_host::answer(n::PLAYER_PED_ID, 41);
        fake_host::answer(n::GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS, 3);
        fake_host::answer(n::GET_PED_IN_VEHICLE_SEAT, 41);
        let vm = Vm::new("doors", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game { m, handles: RefCell::default(), said: RefCell::default(), blips: RefCell::default(), control: RefCell::default() });
        let car = g.number(Some(Guid { low: 77, high: 0 }));
        add(&g, &vm, &t, Rc::new(|| Some(7)), Rc::new(|| None)).unwrap();
        vm.lua().globals().set("game", t).unwrap();
        vm.lua().globals().set("car", car).unwrap();
        let broken = || -> Vec<Vec<u64>> {
            fake_host::take_calls().into_iter().filter(|(h, _)| *h == n::SET_VEHICLE_DOOR_BROKEN).map(|(_, a)| a).collect()
        };
        // FiveM's 0..5 as this game's doors, rear left and front right swapped.
        vm.eval("for i = 0, 5 do game.SetVehicleDoorBroken(car, i, true) end").unwrap();
        // The car's guid fills two words, then the door, then false.
        let doors: Vec<u64> = broken().iter().map(|a| { assert_eq!((a[0], a[3]), (77, 0), "{a:?}"); a[2] }).collect();
        assert_eq!(doors, [0, 2, 1, 3, 4, 5]);
        vm.eval("game.SetVehicleDoorBroken(car, 6, false); game.SetVehicleDoorBroken(car, -1, false); game.SetVehicleDoorBroken(car, 1.5, false); game.SetVehicleDoorBroken(0, 0, false)").unwrap();
        assert!(broken().is_empty());
        // Someone else at the wheel.
        super::new_frame();
        fake_host::answer(n::GET_PED_IN_VEHICLE_SEAT, 51);
        vm.eval("game.SetVehicleDoorBroken(car, 0, false)").unwrap();
        assert!(broken().is_empty());
    }

    /// Until a script made its blip, the id it holds is nil: no blip, and
    /// nothing is asked of the game. One it made is found, and removed.
    #[test]
    fn a_blip_not_made_yet_is_no_blip() {
        use crate::vehicle_lights::tests::fake_host;
        let m = fake_host::test_mod();
        fake_host::answer(n::BLIP_ADD_FOR_COORDS, 77);
        fake_host::answer(n::DOES_BLIP_EXIST, 1);
        let vm = Vm::new("blips", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game {
            m,
            handles: RefCell::default(),
            said: RefCell::default(),
            blips: RefCell::default(),
            control: RefCell::default(),
        });
        add(&g, &vm, &t, Rc::new(|| None), Rc::new(|| None)).unwrap();
        vm.lua().globals().set("game", t).unwrap();
        let there = vm
            .eval(
                r#"
                local there = game.DoesBlipExist
                game.RemoveBlip(nil)
                game.SetBlipScale(nil, 1)
                game.SetBlipSprite(nil, 0x7fec961b)
                game.SetBlipColour(nil, 1)
                game.SetBlipAlpha(nil, 255)
                return { there(nil), there(false), there(0), there(-1), there(1.5) }
                "#,
            )
            .unwrap();
        assert_eq!(
            there,
            serde_json::json!([false, false, false, false, false])
        );
        let calls = fake_host::take_calls();
        assert!(calls.is_empty(), "{calls:?}");

        let there = vm
            .eval(
                r#"
                local id = game.AddBlipForCoord(1, 2, 3)
                local before = game.DoesBlipExist(id)
                game.RemoveBlip(id)
                return { before, game.DoesBlipExist(id) }
                "#,
            )
            .unwrap();
        assert_eq!(there, serde_json::json!([true, false]));
        let calls = fake_host::take_calls();
        let removed = calls.iter().filter(|(h, _)| *h == n::REMOVE_BLIP);
        assert_eq!(removed.count(), 1, "{calls:?}");
    }

    /// A car's bones go by the name its model gives them, and only an index
    /// the game gave for that car is asked where it is.
    #[test]
    fn car_bones_are_asked_by_name_and_only_given_indices() {
        use crate::vehicle_lights::tests::fake_host;
        let m = fake_host::test_mod();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        fake_host::answer(n::GET_ENTITY_BONE_INDEX_BY_NAME, 5);
        fake_host::answer(n::GET_WORLD_POSITION_OF_ENTITY_BONE, u64::from(2.5f32.to_bits()));
        let vm = Vm::new("carbones", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game { m, handles: RefCell::default(), said: RefCell::default(), blips: RefCell::default(), control: RefCell::default() });
        let car = g.number(Some(Guid { low: 61, high: 62 }));
        add(&g, &vm, &t, Rc::new(|| None), Rc::new(|| None)).unwrap();
        vm.lua().globals().set("game", t).unwrap();
        vm.lua().globals().set("car", car).unwrap();
        // Before any index was given, none is asked about.
        let said = vm.eval("return {game.GetWorldPositionOfEntityBone(car, 5)}").unwrap();
        assert_eq!(said, serde_json::json!([0, 0, 0]));
        let said = vm.eval("local i = game.GetEntityBoneIndexByName(car, 'wheel_lf') return {i, game.GetWorldPositionOfEntityBone(car, i)}").unwrap();
        assert_eq!(said, serde_json::json!([5, 2.5, 0, 0]));
        // Another index, a bad name or no entity: nothing asked, -1 or (0, 0, 0).
        let said = vm.eval("return {game.GetEntityBoneIndexByName(car, 7), game.GetEntityBoneIndexByName(0, 'wheel_lf'), game.GetWorldPositionOfEntityBone(car, 6)}").unwrap();
        assert_eq!(said, serde_json::json!([-1, -1, 0, 0, 0]));
        let calls = fake_host::take_calls();
        let hash = u64::from(crate::script_markers::joaat("wheel_lf"));
        assert!(calls.iter().any(|(h, a)| *h == n::GET_ENTITY_BONE_INDEX_BY_NAME && (a[2] & 0xFFFF_FFFF) == hash), "by the name's hash: {calls:?}");
        assert!(calls.iter().filter(|(h, _)| *h == n::GET_WORLD_POSITION_OF_ENTITY_BONE).all(|(_, a)| a[2] == 5), "given indices only: {calls:?}");
        // The game's -1: no such bone, nothing kept.
        fake_host::answer(n::GET_ENTITY_BONE_INDEX_BY_NAME, u64::from(u32::MAX));
        new_frame();
        let said = vm.eval("return {game.GetEntityBoneIndexByName(car, 'boot')}").unwrap();
        assert_eq!(said, serde_json::json!([-1]));
    }

    /// FiveM's clock reads are the game's own clock.
    #[test]
    fn the_clock_is_the_games() {
        use crate::vehicle_lights::tests::fake_host;
        let m = fake_host::test_mod();
        fake_host::answer(n::GET_CLOCK_HOURS, 21);
        fake_host::answer(n::GET_CLOCK_MINUTES, 45);
        fake_host::answer(n::GET_CLOCK_SECONDS, 7);
        fake_host::answer(n::GET_CLOCK_DAY_OF_WEEK, 3);
        fake_host::answer(n::GET_CLOCK_DAY_OF_MONTH, 31);
        fake_host::answer(n::GET_CLOCK_MONTH, 9);
        fake_host::answer(n::GET_CLOCK_YEAR, 2019);
        let vm = Vm::new("clock", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game { m, handles: RefCell::default(), said: RefCell::default(), blips: RefCell::default(), control: RefCell::default() });
        add(&g, &vm, &t, Rc::new(|| None), Rc::new(|| None)).unwrap();
        vm.lua().globals().set("game", t).unwrap();
        let said = vm.eval("return {game.GetClockHours(), game.GetClockMinutes(), game.GetClockSeconds(), game.GetClockDayOfWeek()}").unwrap();
        assert_eq!(said, serde_json::json!([21, 45, 7, 3]));
        let said = vm.eval("return {game.GetClockDayOfMonth(), game.GetClockMonth(), game.GetClockYear()}").unwrap();
        assert_eq!(said, serde_json::json!([31, 9, 2019]));
    }

    /// A seat is free only when the game says nobody sits there: not one whose
    /// occupant doesn't read, nor any seat of a car whose passenger count
    /// doesn't read (0 for the scripts then), so `IsVehicleEmpty` never says
    /// empty on a read that failed.
    #[test]
    fn a_seat_that_doesnt_read_is_not_free() {
        use crate::vehicle_lights::tests::fake_host;
        let m = fake_host::test_mod();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        fake_host::answer(n::IS_ENTITY_A_VEHICLE, 1);
        fake_host::answer(n::GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS, 3);
        let vm = Vm::new("seats", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game { m, handles: RefCell::default(), said: RefCell::default(), blips: RefCell::default(), control: RefCell::default() });
        let car = g.number(Some(Guid { low: 61, high: 62 }));
        add(&g, &vm, &t, Rc::new(|| None), Rc::new(|| None)).unwrap();
        vm.set("CLIENT", true).unwrap();
        vm.api("__fivem").raw_set("game", t).unwrap();
        vm.enable_fivem(&sixm_script::fivem::Info::default()).unwrap();
        let seats = format!(
            "return {{IsVehicleSeatFree({car}, -1), IsVehicleSeatFree({car}, 2), IsVehicleSeatFree({car}, 3), GetVehicleMaxNumberOfPassengers({car}), IsVehicleEmpty({car})}}"
        );
        // Nobody in it: the driver's seat and passengers 0 to 2 are free, no other.
        assert_eq!(vm.eval(&seats).unwrap(), serde_json::json!([true, true, false, 3, true]));
        // Someone in every seat.
        fake_host::answer(n::GET_PED_IN_VEHICLE_SEAT, 71);
        new_frame();
        assert_eq!(vm.eval(&seats).unwrap(), serde_json::json!([false, false, false, 3, false]));
        // Who sits there doesn't read.
        fake_host::fail(n::GET_PED_IN_VEHICLE_SEAT, true);
        new_frame();
        assert_eq!(vm.eval(&seats).unwrap(), serde_json::json!([false, false, false, 3, false]));
        // Every seat reads free again, but the passenger count doesn't: the
        // driver's seat isn't free either.
        fake_host::fail(n::GET_PED_IN_VEHICLE_SEAT, false);
        fake_host::answer(n::GET_PED_IN_VEHICLE_SEAT, 0);
        fake_host::fail(n::GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS, true);
        new_frame();
        assert_eq!(vm.eval(&seats).unwrap(), serde_json::json!([false, false, false, 0, false]));
    }

    #[test]
    fn a_bound_shared_car_gives_its_id_and_back() {
        let car = handle(1);
        crate::objects::bind_for_test(&shared(7101), car);
        assert_eq!(net_id(Some(car)), 7101);
        let back = net_vehicle(&Value::Integer(7101)).expect("bound");
        assert!(same(back, car));
        // Lua numbers arrive as floats as often as integers.
        assert!(net_vehicle(&Value::Number(7101.0)).is_some_and(|v| same(v, car)));
        crate::objects::unbind_for_test(7101);
    }

    #[test]
    fn a_car_that_is_not_bound_gives_zero() {
        // A street car, a ped, a copy bound to nothing, or no handle at all.
        assert_eq!(net_id(Some(handle(2))), 0);
        assert_eq!(net_id(Some(Guid { low: 0, high: 0 })), 0);
        assert_eq!(net_id(None), 0);
    }

    #[test]
    fn an_unknown_number_gives_no_car() {
        crate::objects::bind_for_test(&shared(7103), handle(3));
        for v in [
            Value::Integer(7104),
            Value::Integer(0),
            Value::Integer(-7103),
            Value::Integer(i64::from(u32::MAX)),
            Value::Integer(i64::MAX),
            Value::Number(7103.5),
            Value::Number(f64::NAN),
            Value::Number(f64::INFINITY),
            Value::Nil,
            Value::Boolean(true),
        ] {
            assert!(net_vehicle(&v).is_none(), "{v:?}");
        }
        crate::objects::unbind_for_test(7103);
    }

    #[test]
    fn two_handles_never_give_one_id() {
        // Two cars, two ids, each back to its own car.
        let (a, b) = (handle(4), handle(5));
        crate::objects::bind_for_test(&shared(7105), a);
        crate::objects::bind_for_test(&shared(7106), b);
        assert_ne!(net_id(Some(a)), net_id(Some(b)));
        assert!(net_vehicle(&Value::Integer(7105)).is_some_and(|v| same(v, a)));
        assert!(net_vehicle(&Value::Integer(7106)).is_some_and(|v| same(v, b)));
        // One handle bound to two shared cars is no answer for either.
        crate::objects::bind_for_test(&shared(7107), a);
        assert_eq!(net_id(Some(a)), 0);
        for id in [7105, 7106, 7107] {
            crate::objects::unbind_for_test(id);
        }
        assert_eq!(net_id(Some(a)), 0);
    }

    fn control_game() -> Game {
        use crate::vehicle_lights::tests::fake_host;
        Game { m: fake_host::test_mod(), handles: RefCell::default(), said: RefCell::default(), blips: RefCell::default(), control: RefCell::default() }
    }

    fn with_car(id: u32, owner: u32) -> View {
        let mut view = View::default();
        view.objects.insert(id, larp_net::NetObject { owner, ..shared(id) });
        view
    }

    /// Only what this game runs is under its control: a car it has alone,
    /// a shared car the server gave it; another game's shared car is not,
    /// until the server hands it over, and asking for it asks the server.
    #[test]
    fn control_is_who_runs_it() {
        let g = control_game();
        let now = Instant::now();
        // A car only this game has (street traffic, a script's prop).
        assert!(g.control(handle(20), None, Some(1), false, now));
        // A shared car #2 runs: not ours, and asking queues a take.
        let car = handle(21);
        crate::objects::bind_for_test(&shared(7121), car);
        let view = with_car(7121, 2);
        assert!(!g.control(car, Some(&view), Some(1), false, now));
        assert!(g.control.borrow().asked.is_empty(), "only a request asks");
        assert!(!g.control(car, Some(&view), Some(1), true, now));
        assert!(g.control.borrow().asked.contains_key(&7121));
        // Handed over: the game's binding says #1 and the view does too.
        crate::objects::bind_for_test(&larp_net::NetObject { owner: 1, ..shared(7121) }, car);
        let ours = with_car(7121, 1);
        assert!(g.control(car, Some(&ours), Some(1), false, now));
        // Lost to the next driver: no longer.
        let lost = with_car(7121, 3);
        assert!(!g.control(car, Some(&lost), Some(1), false, now));
        crate::objects::unbind_for_test(7121);
    }

    #[test]
    fn a_shared_object_is_ours_only_when_the_server_says_so_and_the_handover_is_done() {
        let o = larp_net::NetObject { owner: 4, ..shared(9) };
        assert_eq!(shared_runs(9, Some(&o), Some(4), true), Runs::Us);
        assert_eq!(shared_runs(9, Some(&o), Some(4), false), Runs::Shared { object: 9, owner: 4 }, "the grant's pose not applied yet");
        assert_eq!(shared_runs(9, Some(&o), Some(5), true), Runs::Shared { object: 9, owner: 4 });
        assert!(matches!(shared_runs(9, None, Some(4), true), Runs::Never(_)));
    }

    #[test]
    fn a_script_clears_damage_only_where_no_hit_report_reads_it() {
        assert!(may_clear_damage(DamageOf::Free));
        assert!(!may_clear_damage(DamageOf::PlayerCopy), "another player's character or car");
        assert!(!may_clear_damage(DamageOf::SharedCar), "a car the server shares");
        assert!(!may_clear_damage(DamageOf::ScriptProp), "a prop a resource made, which props.shot reads");
    }

    /// An ask refused is said once per resource, after 2 s, with why.
    #[test]
    fn a_refused_ask_is_said_once_with_why() {
        let t = Instant::now();
        let mut view = with_car(7130, 2);
        let mut c = Control::default();
        c.ask(7130, t);
        assert_eq!(c.refused(Some(&view), Some(1), Some(Vector3::new(3.0, 0.0, 0.0)), t + Duration::from_secs(1)), None, "not yet");
        // Someone at its wheel.
        let driver = larp_net::PlayerState { seat_parent: 7130, seat: -1, flags: larp_net::flags::DRIVER, ..Default::default() };
        view.states.insert(3, (driver, Instant::now()));
        let line = c.refused(Some(&view), Some(1), Some(Vector3::new(3.0, 0.0, 0.0)), t + REFUSED_AFTER).expect("said");
        assert!(line.starts_with("shared object 7130 not handed to this game after 2.0 s: #3 sits at its wheel"), "{line}");
        assert_eq!(c.refused(Some(&view), Some(1), None, t + REFUSED_AFTER * 2), None, "once per resource");
        // Too far, or the server's own reason.
        view.states.clear();
        assert!(why_not(&view, 7130, 1, Some(Vector3::new(80.0, 0.0, 0.0))).starts_with("it is 80 m from the player"));
        assert_eq!(why_not(&view, 7130, 1, Some(Vector3::new(3.0, 0.0, 0.0))), "the server keeps it with #2 (its log says why)");
        // Granted in time: nothing to say.
        let mut c = Control::default();
        c.ask(7130, t);
        assert_eq!(c.refused(Some(&with_car(7130, 1)), Some(1), None, t + REFUSED_AFTER), None);
        // Another player's character: said at once.
        let mut c = Control { never: Some("another player's own character"), ..Default::default() };
        assert!(c.refused(None, None, None, t).is_some_and(|l| l.contains("another player's own character")));
    }

    #[test]
    fn a_rotation_in_radians_comes_out_in_degrees() {
        let r = degrees(Vector3::new(std::f32::consts::FRAC_PI_2, -std::f32::consts::FRAC_PI_4, std::f32::consts::PI));
        assert_eq!((r.x.round(), r.y.round(), r.z.round()), (90.0, -45.0, 180.0));
    }

    #[test]
    fn a_ray_measures_beside_and_along_itself() {
        let (a, b) = (Vector3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 10.0, 0.0));
        assert_eq!(beside(a, b, Vector3::new(3.0, 4.0, 0.0)), (3.0, 4.0));
        assert_eq!(beside(a, b, Vector3::new(0.0, 13.0, 4.0)), (5.0, 10.0));
        assert_eq!(beside(a, a, Vector3::new(0.0, 2.0, 0.0)), (2.0, 0.0));
    }

    /// Drunkenness, stamina and healing change our own player and character
    /// only, with the calls seen in the game; a number that isn't one changes
    /// nothing.
    #[test]
    fn own_drunkenness_stamina_and_healing() {
        use crate::vehicle_lights::tests::fake_host;
        let m = fake_host::test_mod();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        fake_host::answer(n::IS_ENTITY_A_PED, 1);
        fake_host::answer(n::PLAYER_PED_ID, 41);
        let vm = Vm::new("condition", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        let t = vm.lua().create_table().unwrap();
        let g = Rc::new(Game {
            m,
            handles: RefCell::default(),
            said: RefCell::default(),
            blips: RefCell::default(),
            control: RefCell::default(),
        });
        let mine = g.number(Some(Guid { low: 41, high: 0 }));
        let other = g.number(Some(Guid { low: 51, high: 0 }));
        add(&g, &vm, &t, Rc::new(|| Some(7)), Rc::new(|| None)).unwrap();
        vm.lua().globals().set("game", t).unwrap();
        vm.lua().globals().set("mine", mine).unwrap();
        vm.lua().globals().set("other", other).unwrap();
        let _ = fake_host::take_calls();
        let f = |x: f32| u64::from(x.to_bits());
        let made = |native: u64| -> Vec<Vec<u64>> {
            fake_host::take_calls()
                .into_iter()
                .filter(|(h, _)| *h == native)
                .map(|(_, a)| a)
                .collect()
        };

        vm.eval("game.SetPedIsDrunk(mine, true) game.SetPedIsDrunk(mine, false) game.SetPedIsDrunk(mine, 1) game.SetPedIsDrunk(other, true) game.SetPedIsDrunk(nil, true)").unwrap();
        assert_eq!(
            made(n::_SET_PED_DRUNKNESS),
            [
                vec![41, 0, 1, f(1.0)],
                vec![41, 0, 0, f(0.0)],
                vec![41, 0, 1, f(1.0)]
            ],
            "ours only"
        );

        vm.eval("game.ResetPlayerStamina(7) game.ResetPlayerStamina(8)")
            .unwrap();
        assert_eq!(
            made(n::_RESET_PED_STAMINA),
            [vec![41, 0]],
            "our player only"
        );
        vm.eval("game.RestorePlayerStamina(7, 0.1) game.RestorePlayerStamina(7, 3) game.RestorePlayerStamina(8, 1.0) game.RestorePlayerStamina(7, 0/0)").unwrap();
        assert_eq!(
            made(n::_RESTORE_PED_STAMINA),
            [vec![41, 0, f(0.1)], vec![41, 0, f(1.0)]]
        );
        vm.eval("game.SetPlayerHealthRechargeMultiplier(7, 0.0) game.SetPlayerHealthRechargeMultiplier(7, 2) game.SetPlayerHealthRechargeMultiplier(8, 0.0) game.SetPlayerHealthRechargeMultiplier(7, 'x')").unwrap();
        assert_eq!(
            made(n::_SET_HEALTH_RECHARGE_MULTIPLIER),
            [vec![41, 0, f(0.0)], vec![41, 0, f(2.0)]]
        );
    }
}
