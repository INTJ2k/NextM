//! Players attached to players: `attach_player(id, to, options?)` hangs player
//! `id`'s character on player `to`'s (one player led by another, someone
//! carried over the shoulder) until `detach_player(id)`, or until a rule here
//! lets go: either leaves or dies, either gets into a vehicle, they are no
//! longer in one zone, the resource that attached them stops, or their games
//! put them far apart for a while (a game that can't attach, a teleport).
//!
//! Nothing moves here: every game is told, and each attaches its own copies.
//! Player `id`'s own game hangs its own character on its copy of `to` and
//! takes the controls that move it; every other game hangs its copy of `id`
//! on its copy of `to`. Games get the props' event [`attached::EVENT`] (only
//! games that offered [`larp_net::world::ATTACHED_PROPS`]), with kinds of its
//! own that an older game passes over: `("hold", id, to, tag, offset,
//! rotation, mode)` and `("release", id)`. `tag` is the game's bone tag on
//! `to`'s body, 0 for the body itself (its root: `offset` is then in `to`'s
//! own frame, x right, y forward, z up); `offset` metres and `rotation`
//! degrees, each `[x, y, z]`.
//!
//! The game's own carry (a player picks up another player's character, or
//! a shared person, with the game's own pick-up) comes the other way: the
//! carrier's state says whom they carry (`larp_net::proto::Carry`, their
//! game's claim, with where the body hangs on them and the clips the game
//! plays) and [`Holds::native`] makes it a hold of mode `"native"` that the
//! same rules let go, and that ends when the claim does (put down, dropped).
//! A native hold's `"hold"` has two more arguments, `true` and the clips
//! `[carried, carrier]` as 16 hex digits each ("0" for none): every game but
//! the carrier's hangs its copy (the carried player's game, its own
//! character) on its copy of the carrier and plays the carried clip on it;
//! the carrier's game leaves the body to the game's own carry. A shared
//! person carried goes as `("carry_object", object, carrier, offset,
//! rotation, [clips])` and `("drop_object", object)`. `("carry_rule", on)`
//! says whether this server lets the game's own carry be used at all
//! (`native_carry`). A game older than this passes all three over (it reads
//! a 7-argument `"hold"` only), and shows each where its player's game says.
//!
//! [`attached::EVENT`]: super::attached::EVENT

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use larp_net::proto::{Carried, Carry};
use sixm_script::Json;

/// Furthest from the bone a player may hang (m), and the largest turn on one
/// axis (degrees).
pub const FURTHEST: f32 = 2.0;
pub const MOST_TURN: f32 = 180.;
/// Further apart than this (m), by where their games last said they were...
const APART: f32 = 10.0;
/// ...for this long, they are let go: one game didn't attach.
const APART_FOR: Duration = Duration::from_secs(3);
/// Their games are given this long to bring them together first.
const SETTLE: Duration = Duration::from_secs(5);
/// The owner of holds the game's own carry made: no resource's.
pub const NATIVE: u64 = u64::MAX;
/// A native hold is sent again when the carrier's game measures it this far
/// (m) or this turned (degrees) from what was sent...
const MOVED: f32 = 0.1;
const TURNED: f32 = 15.0;
/// ...at most this often.
const RESEND: Duration = Duration::from_secs(1);
/// A pick-up is believed only with the body this close (m) to the carrier
/// by the server's own last places...
const PICK_UP: f32 = 3.0;
/// ...and a player let go by `detach_player` or a rule is not picked up
/// again by the same carrier for this long, whatever their game says.
const REGRAB: Duration = Duration::from_secs(10);

/// How one player is held: a preset or the script's own numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Led at the side, a little ahead: one player leading another by the arm.
    Escort,
    /// Over the shoulder, a fireman's carry.
    Carry,
    /// The script's bone, offset and rotation.
    Custom,
    /// The game's own carry, as the carrier's game measured it.
    Native,
}

impl Mode {
    pub fn parse(name: &str) -> Option<Mode> {
        match name {
            "escort" => Some(Mode::Escort),
            "carry" => Some(Mode::Carry),
            "custom" => Some(Mode::Custom),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::Escort => "escort",
            Mode::Carry => "carry",
            Mode::Custom => "custom",
            Mode::Native => "native",
        }
    }

    /// The bone tag, offset and rotation a mode starts from. Both presets
    /// are on the carrier's body itself (tag 0), in its own frame. The
    /// carry's numbers are the ones FiveM's carry scripts use; the escort's
    /// stand the held player at the carrier's right, half a step ahead. Not
    /// yet tuned in this game.
    pub fn preset(self) -> (u16, [f32; 3], [f32; 3]) {
        match self {
            Mode::Escort => (0, [0.35, 0.45, 0.0], [0.0; 3]),
            Mode::Carry => (0, [0.27, 0.15, 0.63], [0.5, 0.5, 180.0]),
            Mode::Custom | Mode::Native => (0, [0.0; 3], [0.0; 3]),
        }
    }
}

/// Where and how player `id` hangs on player `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hold {
    pub to: u32,
    pub mode: Mode,
    pub tag: u16,
    pub offset: [f32; 3],
    pub rotation: [f32; 3],
}

/// Whether an offset and a turn are ones every game takes.
pub fn fits(offset: [f32; 3], rotation: [f32; 3]) -> bool {
    offset.iter().chain(&rotation).all(|v| v.is_finite())
        && offset.iter().map(|v| v * v).sum::<f32>() <= FURTHEST * FURTHEST
        && rotation.iter().all(|v| v.abs() <= MOST_TURN)
}

/// What the server knows of a player now, from their last state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Facts {
    pub zone: u32,
    pub in_vehicle: bool,
    pub alive: bool,
    pub pos: Option<[f32; 3]>,
    /// Kept down (`down` here, or `health.down` as their game says).
    pub down: bool,
}

/// What the server knows of a shared person (an object of kind person).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Person {
    pub zone: u32,
    pub pos: [f32; 3],
    /// The player whose game runs it.
    pub owner: u32,
    /// One of the game's own people (not one a player or a script made).
    pub ambient: bool,
    /// At a car's wheel.
    pub driving: bool,
}

impl Person {
    /// Whether `carrier` may move this person with the game's own carry:
    /// one on foot that is the game's own, or that the carrier's game runs.
    /// A person someone else made (a script's, another player's) is theirs.
    pub fn movable_by(&self, carrier: u32) -> bool {
        !self.driving && (self.ambient || self.owner == carrier)
    }
}

/// Whether two places are within [`PICK_UP`] of each other.
fn within_reach(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum::<f32>() <= PICK_UP * PICK_UP
}

/// Why a player was let go, as scripts are told it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// `detach_player`.
    Detached,
    /// One of the two left the server.
    Left,
    Died,
    /// One of the two is in a vehicle.
    Vehicle,
    /// They are no longer in one zone.
    Zone,
    /// The resource that attached them stopped.
    Stopped,
    /// Their games kept them far apart.
    Apart,
    /// The game's own carry ended: put down, dropped, thrown.
    PutDown,
    /// The one carried with the game's own carry is up on their feet again.
    Recovered,
    /// A resource forbade the game's own carry (`native_carry(false)`).
    Forbidden,
}

impl Why {
    pub fn name(self) -> &'static str {
        match self {
            Why::Detached => "detached",
            Why::Left => "left",
            Why::Died => "died",
            Why::Vehicle => "vehicle",
            Why::Zone => "zone",
            Why::Stopped => "stopped",
            Why::Apart => "apart",
            Why::PutDown => "put_down",
            Why::Recovered => "recovered",
            Why::Forbidden => "forbidden",
        }
    }
}

/// What the scripts are told: `player_attached(id, to, mode)` and
/// `player_detached(id, to, why)`.
#[derive(Clone, Debug, PartialEq)]
pub enum Told {
    Attached { id: u32, to: u32, mode: Mode },
    Detached { id: u32, to: u32, why: Why },
    /// `player_carry(carrier, carried, on, kind)`: the game's own carry
    /// began or ended.
    Carry { carrier: u32, carried: Carried, on: bool },
}

impl Told {
    /// The event's name and arguments.
    pub fn event(&self) -> (&'static str, Vec<Json>) {
        match *self {
            Told::Attached { id, to, mode } => ("player_attached", vec![Json::from(id), Json::from(to), Json::from(mode.name())]),
            Told::Detached { id, to, why } => ("player_detached", vec![Json::from(id), Json::from(to), Json::from(why.name())]),
            Told::Carry { carrier, carried, on } => {
                let (id, kind) = match carried {
                    Carried::Player(id) => (id, "player"),
                    Carried::Object(id) => (id, "object"),
                };
                ("player_carry", vec![Json::from(carrier), Json::from(id), Json::from(on), Json::from(kind)])
            }
        }
    }
}

/// What to send: the props' event with `args`, to every game (`to` None) or
/// to one player's.
#[derive(Clone, Debug, PartialEq)]
pub struct Out {
    pub to: Option<u32>,
    pub args: Vec<Json>,
}

fn floats(v: [f32; 3]) -> Json {
    Json::from(v.iter().map(|x| Json::from(f64::from(*x))).collect::<Vec<_>>())
}

/// Clips as sent: 16 hex digits each, "0" for none (a JSON number can't
/// hold 64 bits).
fn clip_words(clips: [u64; 2]) -> Json {
    Json::from(clips.iter().map(|c| Json::from(format!("{c:x}"))).collect::<Vec<_>>())
}

fn hold_args(id: u32, h: &Hold, clips: Option<[u64; 2]>) -> Vec<Json> {
    let mut args = vec![
        Json::from("hold"),
        Json::from(id),
        Json::from(h.to),
        Json::from(h.tag),
        floats(h.offset),
        floats(h.rotation),
        Json::from(h.mode.name()),
    ];
    if let Some(clips) = clips {
        args.push(Json::from(true));
        args.push(clip_words(clips));
    }
    args
}

fn object_args(object: u32, o: &Object) -> Vec<Json> {
    vec![
        Json::from("carry_object"),
        Json::from(object),
        Json::from(o.carrier),
        floats(o.offset),
        floats(o.rotation),
        clip_words(o.clips),
    ]
}

struct Row {
    /// The running copy of the resource that attached them ([`NATIVE`] for
    /// the game's own carry).
    owner: u64,
    hold: Hold,
    since: Instant,
    apart_since: Option<Instant>,
    /// The game's own carry: its clips `[carried, carrier]` and when it was
    /// last sent.
    native: Option<([u64; 2], Instant)>,
}

impl Row {
    fn args(&self, id: u32) -> Vec<Json> {
        hold_args(id, &self.hold, self.native.map(|(c, _)| c))
    }
}

/// A shared person carried with the game's own carry.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Object {
    carrier: u32,
    offset: [f32; 3],
    rotation: [f32; 3],
    clips: [u64; 2],
    sent: Instant,
    since: Instant,
    apart_since: Option<Instant>,
}

/// Whether a measured hold moved or turned enough to be sent again.
fn moved(was: ([f32; 3], [f32; 3], [u64; 2]), now: &Carry) -> bool {
    let d = was.0.iter().zip(now.offset).map(|(a, b)| (a - b) * (a - b)).sum::<f32>().sqrt();
    let t = was.1.iter().zip(now.rotation).map(|(a, b)| {
        let x = (a - b).rem_euclid(360.0);
        x.min(360.0 - x)
    }).fold(0.0f32, f32::max);
    d > MOVED || t > TURNED || was.2 != [now.clip, now.carrier_clip]
}

/// Every attached player, on the scripts' thread. What changed waits in
/// [`Holds::take`] for the host to send and tell.
#[derive(Default)]
pub struct Holds {
    /// By the attached player.
    rows: BTreeMap<u32, Row>,
    /// Shared people carried, by object.
    objects: BTreeMap<u32, Object>,
    /// Carriers whose claim was refused or let go, with what they claimed:
    /// passed over until their claim changes or ends.
    passed: BTreeMap<u32, Carried>,
    /// Resource copies that forbid the game's own carry.
    forbid: std::collections::BTreeSet<u64>,
    /// Carries let go by `detach_player` or a rule: that carrier may not
    /// take that body again until then ([`REGRAB`]).
    cooling: BTreeMap<(u32, Carried), Instant>,
    /// Let go since the last [`Holds::native`]: their wait starts there.
    let_go: Vec<(u32, Carried)>,
    out: Vec<Out>,
    told: Vec<Told>,
}

impl Holds {
    /// Attaches player `id` to player `to` for resource copy `owner`, or
    /// says why not. `facts` is what the server knows of a player (None:
    /// no such player).
    pub fn attach(
        &mut self,
        owner: u64,
        id: u32,
        hold: Hold,
        facts: impl Fn(u32) -> Option<Facts>,
        now: Instant,
    ) -> Result<(), &'static str> {
        let (Some(a), Some(b)) = (facts(id), facts(hold.to)) else { return Err("no such player") };
        if id == hold.to {
            return Err("a player can't be attached to themselves");
        }
        if self.rows.contains_key(&id) {
            return Err("already attached");
        }
        if self.holding(id).is_some() {
            return Err("holding someone");
        }
        // No chains, so no circles either.
        if self.rows.contains_key(&hold.to) {
            return Err("attached to someone");
        }
        if self.holding(hold.to).is_some() {
            return Err("already holding someone");
        }
        if a.zone != b.zone {
            return Err("not in the same zone");
        }
        if a.in_vehicle || b.in_vehicle {
            return Err("in a vehicle");
        }
        if !a.alive || !b.alive {
            return Err("dead");
        }
        let row = Row { owner, hold, since: now, apart_since: None, native: None };
        self.out.push(Out { to: None, args: row.args(id) });
        self.rows.insert(id, row);
        self.told.push(Told::Attached { id, to: hold.to, mode: hold.mode });
        Ok(())
    }

    /// Lets player `id` go, if attached: whichever resource asks.
    pub fn detach(&mut self, id: u32) -> bool {
        self.release(id, Why::Detached)
    }

    fn release(&mut self, id: u32, why: Why) -> bool {
        let Some(row) = self.rows.remove(&id) else { return false };
        self.out.push(Out { to: None, args: vec![Json::from("release"), Json::from(id)] });
        self.told.push(Told::Detached { id, to: row.hold.to, why });
        if row.native.is_some() {
            // Not made again while the carrier's game still claims it, nor
            // soon after by a claim ended and made anew.
            self.passed.insert(row.hold.to, Carried::Player(id));
            if !matches!(why, Why::PutDown | Why::Forbidden | Why::Recovered) {
                self.let_go.push((row.hold.to, Carried::Player(id)));
            }
            self.told.push(Told::Carry { carrier: row.hold.to, carried: Carried::Player(id), on: false });
        }
        true
    }

    /// Lets shared person `object` go; `rule`: by a rule, not put down.
    fn drop_object(&mut self, object: u32, rule: bool) -> bool {
        let Some(o) = self.objects.remove(&object) else { return false };
        self.out.push(Out { to: None, args: vec![Json::from("drop_object"), Json::from(object)] });
        self.passed.insert(o.carrier, Carried::Object(object));
        if rule {
            self.let_go.push((o.carrier, Carried::Object(object)));
        }
        self.told.push(Told::Carry { carrier: o.carrier, carried: Carried::Object(object), on: false });
        true
    }

    fn drop_objects(&mut self, which: impl Fn(&Object) -> bool) {
        let ids: Vec<u32> = self.objects.iter().filter(|(_, o)| which(o)).map(|(id, _)| *id).collect();
        for id in ids {
            self.drop_object(id, true);
        }
    }

    /// Whether the game's own carry may be used: no running resource forbids it.
    pub fn native_allowed(&self) -> bool {
        self.forbid.is_empty()
    }

    /// `native_carry(on)` from resource copy `owner`: whether the game's own
    /// carry is mirrored, and used, on this server. Every game is told when
    /// the answer changes; carries going on are let go when it is forbidden.
    pub fn set_native(&mut self, owner: u64, on: bool) {
        let was = self.native_allowed();
        if on {
            self.forbid.remove(&owner);
        } else {
            self.forbid.insert(owner);
        }
        let now = self.native_allowed();
        if was == now {
            return;
        }
        if !now {
            self.release_all(|_, r| r.native.is_some(), Why::Forbidden);
            let all: Vec<u32> = self.objects.keys().copied().collect();
            for object in all {
                self.drop_object(object, false);
            }
        }
        self.out.push(Out { to: None, args: vec![Json::from("carry_rule"), Json::from(now)] });
    }

    /// The game's own carry, from each player's claim (`claim`: their last
    /// state's), against what is held: new carries are held, ended ones let
    /// go, moved ones sent again. `players`: everyone in; `person`: a shared
    /// person by object id (None: no such object, or not a person).
    pub fn native(
        &mut self,
        players: &[u32],
        claim: impl Fn(u32) -> Option<Carry>,
        facts: impl Fn(u32) -> Option<Facts>,
        person: impl Fn(u32) -> Option<Person>,
        now: Instant,
    ) {
        for key in std::mem::take(&mut self.let_go) {
            self.cooling.insert(key, now + REGRAB);
        }
        self.cooling.retain(|_, until| *until > now);
        let allowed = self.native_allowed();
        for &carrier in players {
            let c = claim(carrier).filter(|_| allowed);
            // What the game's own carry holds on this carrier now.
            let held_player = self.rows.iter().find(|(_, r)| r.native.is_some() && r.hold.to == carrier).map(|(id, _)| *id);
            let held_object = self.objects.iter().find(|(_, o)| o.carrier == carrier).map(|(id, _)| *id);
            if let Some(id) = held_player {
                match c {
                    Some(c) if c.carried == Carried::Player(id) => {
                        let Some(row) = self.rows.get_mut(&id) else { continue };
                        let (clips, sent) = row.native.unwrap_or(([0; 2], now));
                        if moved((row.hold.offset, row.hold.rotation, clips), &c) && now.saturating_duration_since(sent) >= RESEND {
                            row.hold.offset = c.offset;
                            row.hold.rotation = c.rotation;
                            row.native = Some(([c.clip, c.carrier_clip], now));
                            let args = row.args(id);
                            self.out.push(Out { to: None, args });
                        }
                        continue;
                    }
                    _ => {
                        self.release(id, Why::PutDown);
                    }
                }
            }
            if let Some(object) = held_object {
                match c {
                    Some(c) if c.carried == Carried::Object(object) => {
                        let Some(o) = self.objects.get_mut(&object) else { continue };
                        if moved((o.offset, o.rotation, o.clips), &c) && now.saturating_duration_since(o.sent) >= RESEND {
                            (o.offset, o.rotation, o.clips, o.sent) = (c.offset, c.rotation, [c.clip, c.carrier_clip], now);
                            let args = object_args(object, o);
                            self.out.push(Out { to: None, args });
                        }
                        continue;
                    }
                    _ => {
                        self.drop_object(object, false);
                    }
                }
            }
            let Some(c) = c else {
                self.passed.remove(&carrier);
                continue;
            };
            if self.passed.get(&carrier) == Some(&c.carried) {
                continue;
            }
            self.passed.remove(&carrier);
            // Let go by a rule a moment ago: one empty state does not undo it.
            if self.cooling.contains_key(&(carrier, c.carried)) {
                continue;
            }
            let ok = match c.carried {
                Carried::Player(id) => self.carry_player(carrier, id, &c, &facts, now),
                Carried::Object(object) => self.carry_object(carrier, object, &c, &facts, &person, now),
            };
            if !ok {
                self.passed.insert(carrier, c.carried);
            }
        }
    }

    /// Whether the carrier may carry at all now: in, alive, on foot, holding
    /// nobody and held by nobody.
    fn free_carrier(&self, carrier: u32, facts: &impl Fn(u32) -> Option<Facts>) -> Option<Facts> {
        let f = facts(carrier)?;
        let busy = self.rows.contains_key(&carrier)
            || self.holding(carrier).is_some()
            || self.objects.values().any(|o| o.carrier == carrier);
        (f.alive && !f.in_vehicle && !busy).then_some(f)
    }

    /// The carrier's claim on player `id`, checked against what the server
    /// knows: the body lies down or dead, within [`PICK_UP`] of the carrier
    /// by the server's places, in their zone, on foot and free.
    fn carry_player(&mut self, carrier: u32, id: u32, c: &Carry, facts: &impl Fn(u32) -> Option<Facts>, now: Instant) -> bool {
        let Some(a) = self.free_carrier(carrier, facts) else { return false };
        // The carried one may lie dead: that is what is carried.
        let Some(b) = facts(id) else { return false };
        if id == carrier || b.zone != a.zone || b.in_vehicle || self.rows.contains_key(&id) || self.holding(id).is_some() {
            return false;
        }
        // Only a body that can't walk away, picked up where it lies.
        let near = matches!((a.pos, b.pos), (Some(p), Some(q)) if within_reach(p, q));
        if !near || (b.alive && !b.down) {
            return false;
        }
        let hold = Hold { to: carrier, mode: Mode::Native, tag: 0, offset: c.offset, rotation: c.rotation };
        let row = Row { owner: NATIVE, hold, since: now, apart_since: None, native: Some(([c.clip, c.carrier_clip], now)) };
        self.out.push(Out { to: None, args: row.args(id) });
        self.rows.insert(id, row);
        self.told.push(Told::Attached { id, to: carrier, mode: Mode::Native });
        self.told.push(Told::Carry { carrier, carried: Carried::Player(id), on: true });
        true
    }

    /// The carrier's claim on shared person `object`: it must be a person
    /// the server has, in the carrier's zone, within [`PICK_UP`] of them,
    /// and one the carrier may move ([`Person::movable_by`]).
    fn carry_object(
        &mut self,
        carrier: u32,
        object: u32,
        c: &Carry,
        facts: &impl Fn(u32) -> Option<Facts>,
        person: &impl Fn(u32) -> Option<Person>,
        now: Instant,
    ) -> bool {
        let Some(a) = self.free_carrier(carrier, facts) else { return false };
        let Some(p) = person(object) else { return false };
        if self.objects.contains_key(&object) || p.zone != a.zone || !a.pos.is_some_and(|q| within_reach(p.pos, q)) || !p.movable_by(carrier) {
            return false;
        }
        let o = Object { carrier, offset: c.offset, rotation: c.rotation, clips: [c.clip, c.carrier_clip], sent: now, since: now, apart_since: None };
        self.out.push(Out { to: None, args: object_args(object, &o) });
        self.objects.insert(object, o);
        self.told.push(Told::Carry { carrier, carried: Carried::Object(object), on: true });
        true
    }

    /// Who carries shared person `object` with the game's own carry.
    pub fn object_carrier(&self, object: u32) -> Option<u32> {
        self.objects.get(&object).map(|o| o.carrier)
    }

    fn release_all(&mut self, which: impl Fn(u32, &Row) -> bool, why: Why) {
        let ids: Vec<u32> = self.rows.iter().filter(|(id, r)| which(**id, r)).map(|(id, _)| *id).collect();
        for id in ids {
            self.release(id, why);
        }
    }

    /// Who player `id` hangs on, and how.
    pub fn attached_to(&self, id: u32) -> Option<(u32, Mode)> {
        self.rows.get(&id).map(|r| (r.hold.to, r.hold.mode))
    }

    /// Who hangs on player `to`.
    pub fn holding(&self, to: u32) -> Option<u32> {
        self.rows.iter().find(|(_, r)| r.hold.to == to).map(|(id, _)| *id)
    }

    /// Resource copy `owner` stopped (or was started again): whom it
    /// attached is let go, and its word on the game's own carry with it.
    pub fn stopped(&mut self, owner: u64) {
        self.release_all(|_, r| r.owner == owner, Why::Stopped);
        if self.forbid.contains(&owner) {
            self.set_native(owner, true);
        }
    }

    /// Player `id` left: they and whoever they held are let go.
    pub fn left(&mut self, id: u32) {
        self.release_all(|a, r| a == id || r.hold.to == id, Why::Left);
        self.drop_objects(|o| o.carrier == id);
        self.passed.remove(&id);
    }

    /// Player `id`'s game says they died. A body carried with the game's
    /// own carry stays carried: that is what is carried.
    pub fn died(&mut self, id: u32) {
        self.release_all(|a, r| (a == id && r.native.is_none()) || r.hold.to == id, Why::Died);
        self.drop_objects(|o| o.carrier == id);
    }

    /// The rules, against what the server knows now.
    pub fn check(&mut self, facts: impl Fn(u32) -> Option<Facts>, now: Instant) {
        let mut off = Vec::new();
        for (&id, r) in &mut self.rows {
            let (Some(a), Some(b)) = (facts(id), facts(r.hold.to)) else {
                off.push((id, Why::Left));
                continue;
            };
            // A body carried with the game's own carry may lie dead.
            let why = if (!a.alive && r.native.is_none()) || !b.alive {
                Some(Why::Died)
            } else if a.in_vehicle || b.in_vehicle {
                Some(Why::Vehicle)
            } else if a.zone != b.zone {
                Some(Why::Zone)
            } else if r.native.is_some() && a.alive && !a.down {
                // Carried with the game's own carry only while down or dead.
                Some(Why::Recovered)
            } else {
                let far = match (a.pos, b.pos) {
                    (Some(p), Some(q)) => p.iter().zip(q).map(|(x, y)| (x - y) * (x - y)).sum::<f32>() > APART * APART,
                    _ => false,
                };
                if !far || now.saturating_duration_since(r.since) < SETTLE {
                    r.apart_since = None;
                    None
                } else {
                    let since = *r.apart_since.get_or_insert(now);
                    (now.saturating_duration_since(since) >= APART_FOR).then_some(Why::Apart)
                }
            };
            if let Some(why) = why {
                off.push((id, why));
            }
        }
        for (id, why) in off {
            self.release(id, why);
        }
    }

    /// The rules for the shared people carried, against what the server
    /// knows now of both ends: the carrier is in, alive and on foot; the
    /// person is still a person the server has, one the carrier may move,
    /// in the carrier's zone, and not kept far from them (as for players).
    pub fn check_objects(&mut self, facts: impl Fn(u32) -> Option<Facts>, person: impl Fn(u32) -> Option<Person>, now: Instant) {
        let mut off = Vec::new();
        for (&object, o) in &mut self.objects {
            let (Some(f), Some(p)) = (facts(o.carrier), person(object)) else {
                off.push(object);
                continue;
            };
            if !f.alive || f.in_vehicle || f.zone != p.zone || !p.movable_by(o.carrier) {
                off.push(object);
                continue;
            }
            let far = f.pos.is_some_and(|q| p.pos.iter().zip(q).map(|(x, y)| (x - y) * (x - y)).sum::<f32>() > APART * APART);
            if !far || now.saturating_duration_since(o.since) < SETTLE {
                o.apart_since = None;
            } else if now.saturating_duration_since(*o.apart_since.get_or_insert(now)) >= APART_FOR {
                off.push(object);
            }
        }
        for object in off {
            self.drop_object(object, true);
        }
    }

    /// Player `id` is in: everyone attached now, for their game.
    pub fn joined(&self, id: u32) -> Vec<Out> {
        let mut out: Vec<Out> = Vec::new();
        if !self.native_allowed() {
            out.push(Out { to: Some(id), args: vec![Json::from("carry_rule"), Json::from(false)] });
        }
        out.extend(self.rows.iter().map(|(a, r)| Out { to: Some(id), args: r.args(*a) }));
        out.extend(self.objects.iter().map(|(o, x)| Out { to: Some(id), args: object_args(*o, x) }));
        out
    }

    /// Whether a change waits to be sent or told.
    pub fn pending(&self) -> bool {
        !self.out.is_empty() || !self.told.is_empty()
    }

    /// What changed since the last call: to send, and to tell the scripts.
    pub fn take(&mut self) -> (Vec<Out>, Vec<Told>) {
        (std::mem::take(&mut self.out), std::mem::take(&mut self.told))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn up(zone: u32) -> Option<Facts> {
        Some(Facts { zone, in_vehicle: false, alive: true, pos: Some([0.; 3]), down: false })
    }

    /// Everyone in, kept down, at one place: anyone may be picked up.
    fn lying(id: u32) -> Option<Facts> {
        everyone(id).map(|f| Facts { down: true, ..f })
    }

    /// Shared person 77, one of the game's own, next to everyone.
    fn persons(object: u32) -> Option<Person> {
        (object == 77).then_some(person([0.5, 0.5, 0.], 0))
    }

    fn person(pos: [f32; 3], zone: u32) -> Person {
        Person { zone, pos, owner: 50, ambient: true, driving: false }
    }

    fn everyone(id: u32) -> Option<Facts> {
        (id < 100).then(|| up(0)).flatten()
    }

    fn on(to: u32) -> Hold {
        let (tag, offset, rotation) = Mode::Escort.preset();
        Hold { to, mode: Mode::Escort, tag, offset, rotation }
    }

    fn released(h: &mut Holds) -> Vec<(u32, Why)> {
        h.take().1.into_iter().filter_map(|t| match t {
            Told::Detached { id, why, .. } => Some((id, why)),
            Told::Attached { .. } | Told::Carry { .. } => None,
        }).collect()
    }

    fn carry(carried: Carried) -> Carry {
        Carry { carried, offset: [0.2, 0.1, 0.6], rotation: [0.0, 0.0, 180.0], clip: 0xabc, carrier_clip: 0 }
    }

    fn carries(told: &[Told]) -> Vec<(u32, Carried, bool)> {
        told.iter().filter_map(|t| match *t {
            Told::Carry { carrier, carried, on } => Some((carrier, carried, on)),
            _ => None,
        }).collect()
    }

    /// The game's own carry, as a third game hears it: a `"hold"` of mode
    /// native with the clips, for everyone, a late joiner too; the claim
    /// ending lets go (put down), and the scripts hear both ends.
    #[test]
    fn the_games_own_carry_is_held_for_everyone_and_let_go_when_put_down() {
        let now = Instant::now();
        let mut h = Holds::default();
        let mut claim: Option<Carry> = Some(carry(Carried::Player(2)));
        // The carried one lies dead: still carried.
        let dead2 = |id: u32| up(0).map(|f| Facts { alive: id != 2, ..f });
        h.native(&[1, 2, 3], |p| if p == 1 { claim } else { None }, dead2, persons, now);
        let (out, told) = h.take();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].to, None, "every game");
        assert_eq!(out[0].args.len(), 9);
        assert_eq!(out[0].args[0], "hold");
        assert_eq!((out[0].args[1].as_u64(), out[0].args[2].as_u64()), (Some(2), Some(1)));
        assert_eq!(out[0].args[6], "native");
        assert_eq!(out[0].args[7], true);
        assert_eq!(out[0].args[8], serde_json::json!(["abc", "0"]));
        assert_eq!(carries(&told), [(1, Carried::Player(2), true)]);
        assert!(told.contains(&Told::Attached { id: 2, to: 1, mode: Mode::Native }));
        assert_eq!(told.iter().find(|t| matches!(t, Told::Carry { .. })).unwrap().event(),
            ("player_carry", vec![Json::from(1), Json::from(2), Json::from(true), Json::from("player")]));
        assert_eq!(h.attached_to(2), Some((1, Mode::Native)));
        // A late joiner.
        assert_eq!(h.joined(9), vec![Out { to: Some(9), args: out[0].args.clone() }]);
        // The same claim: nothing new; the death of the carried one lets nothing go.
        h.native(&[1, 2, 3], |p| if p == 1 { claim } else { None }, dead2, persons, now + RESEND);
        h.check(dead2, now + RESEND);
        h.died(2);
        assert!(h.take().0.is_empty());
        // Moved on the carrier's body: sent again, not more than once a second.
        claim = Some(Carry { offset: [0.2, 0.4, 0.6], ..carry(Carried::Player(2)) });
        h.native(&[1, 2, 3], |p| if p == 1 { claim } else { None }, dead2, persons, now + RESEND);
        let (out, _) = h.take();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].args[4], serde_json::json!([0.2f32 as f64, 0.4f32 as f64, 0.6f32 as f64]));
        claim = Some(carry(Carried::Player(2)));
        h.native(&[1, 2, 3], |p| if p == 1 { claim } else { None }, dead2, persons, now + RESEND + RESEND / 2);
        assert!(h.take().0.is_empty(), "within the second");
        // Put down.
        h.native(&[1, 2, 3], |_| None, dead2, persons, now + RESEND * 3);
        let (out, told) = h.take();
        assert_eq!(out, vec![Out { to: None, args: vec![Json::from("release"), Json::from(2)] }]);
        assert!(told.contains(&Told::Detached { id: 2, to: 1, why: Why::PutDown }));
        assert_eq!(carries(&told), [(1, Carried::Player(2), false)]);
        assert!(h.joined(9).is_empty());
    }

    #[test]
    fn the_games_own_carry_is_let_go_by_the_rules_and_not_made_again_while_claimed() {
        let now = Instant::now();
        let mut h = Holds::default();
        let claim = Some(carry(Carried::Player(2)));
        h.native(&[1, 2], |p| if p == 1 { claim } else { None }, lying, persons, now);
        h.take();
        // The carrier gets into a car: let go, and not held again from the same claim.
        let riding = |id: u32| up(0).map(|f| Facts { in_vehicle: id == 1, ..f });
        h.check(riding, now);
        assert_eq!(released(&mut h), vec![(2, Why::Vehicle)]);
        h.native(&[1, 2], |p| if p == 1 { claim } else { None }, lying, persons, now);
        assert!(h.take().0.is_empty(), "passed over while claimed");
        // The claim ends, then starts again: not at once (one empty state
        // doesn't undo a rule), held again once the wait is over.
        h.native(&[1, 2], |_| None, lying, persons, now);
        h.native(&[1, 2], |p| if p == 1 { claim } else { None }, lying, persons, now + RESEND);
        assert!(h.take().0.is_empty(), "let go by a rule a moment ago");
        h.native(&[1, 2], |_| None, lying, persons, now + REGRAB);
        h.native(&[1, 2], |p| if p == 1 { claim } else { None }, lying, persons, now + REGRAB);
        assert_eq!(h.take().0.len(), 1);
        // The carrier dies: let go.
        h.died(1);
        assert_eq!(released(&mut h), vec![(2, Why::Died)]);
        // Refusals: another zone, a player already held by a resource, themselves.
        let mut h = Holds::default();
        let apart = |id: u32| if id == 2 { up(1) } else { up(0) };
        h.native(&[1, 2], |p| if p == 1 { claim } else { None }, apart, persons, now);
        assert!(h.take().0.is_empty());
        let mut h = Holds::default();
        h.attach(5, 2, on(3), everyone, now).unwrap();
        h.take();
        h.native(&[1, 2, 3], |p| if p == 1 { claim } else { None }, lying, persons, now);
        assert!(h.take().0.is_empty(), "held by a resource");
        let mut h = Holds::default();
        h.native(&[1], |_| Some(carry(Carried::Player(1))), lying, persons, now);
        assert!(h.take().0.is_empty(), "themselves");
        // detach_player lets go of it too.
        let mut h = Holds::default();
        h.native(&[1, 2], |p| if p == 1 { claim } else { None }, lying, persons, now);
        h.take();
        assert!(h.detach(2));
        assert_eq!(released(&mut h), vec![(2, Why::Detached)]);
    }

    #[test]
    fn a_shared_person_carried_and_a_server_that_forbids_the_games_own_carry() {
        let now = Instant::now();
        let mut h = Holds::default();
        let claim = Some(carry(Carried::Object(77)));
        h.native(&[1], |_| claim, lying, persons, now);
        let (out, told) = h.take();
        assert_eq!(out[0].args[0], "carry_object");
        assert_eq!((out[0].args[1].as_u64(), out[0].args[2].as_u64()), (Some(77), Some(1)));
        assert_eq!(carries(&told), [(1, Carried::Object(77), true)]);
        assert_eq!(told[0].event().1[3], "object");
        assert_eq!(h.object_carrier(77), Some(1));
        assert_eq!(h.joined(4).len(), 1);
        h.native(&[1], |_| None, lying, persons, now);
        let (out, told) = h.take();
        assert_eq!(out, vec![Out { to: None, args: vec![Json::from("drop_object"), Json::from(77)] }]);
        assert_eq!(carries(&told), [(1, Carried::Object(77), false)]);
        // Forbidden: what is carried is let go, every game is told, a joiner too.
        h.native(&[1, 2], |p| if p == 1 { Some(carry(Carried::Player(2))) } else { None }, lying, persons, now);
        h.take();
        h.set_native(40, false);
        let (out, told) = h.take();
        assert_eq!(out.last().unwrap().args, vec![Json::from("carry_rule"), Json::from(false)]);
        assert!(told.contains(&Told::Detached { id: 2, to: 1, why: Why::Forbidden }));
        assert_eq!(h.joined(4)[0].args, vec![Json::from("carry_rule"), Json::from(false)]);
        h.native(&[1, 2], |p| if p == 1 { Some(carry(Carried::Player(2))) } else { None }, lying, persons, now);
        assert!(h.take().0.is_empty(), "not mirrored while forbidden");
        // The resource that forbade it stops: allowed again, and the claim held again.
        h.stopped(40);
        assert_eq!(h.take().0, vec![Out { to: None, args: vec![Json::from("carry_rule"), Json::from(true)] }]);
        h.native(&[1, 2], |p| if p == 1 { Some(carry(Carried::Player(2))) } else { None }, lying, persons, now);
        h.native(&[1, 2], |p| if p == 1 { Some(carry(Carried::Player(2))) } else { None }, lying, persons, now);
        assert!(h.native_allowed());
        let (out, _) = h.take();
        assert_eq!(out.len(), 1, "once the claim was seen gone or new: {out:?}");
    }

    /// The carrier's claim is a claim: the body must lie down or dead
    /// within reach by the server's places, and a player let go by
    /// `detach_player` is not taken back by one empty state.
    #[test]
    fn a_pick_up_is_believed_only_near_a_body_that_lies_down_or_dead() {
        let now = Instant::now();
        let claim = |p: u32| if p == 1 { Some(carry(Carried::Player(2))) } else { None };
        let at = |id: u32, x: f32, down: bool, alive: bool| move |p: u32| {
            up(0).map(|f| if p == id { Facts { pos: Some([x, 0., 0.]), down, alive, ..f } } else { f })
        };
        // Standing and well: no.
        let mut h = Holds::default();
        h.native(&[1, 2], claim, at(2, 1.0, false, true), persons, now);
        assert!(h.take().0.is_empty(), "a player on their feet");
        // Down, but across the street: no.
        let mut h = Holds::default();
        h.native(&[1, 2], claim, at(2, 20.0, true, true), persons, now);
        assert!(h.take().0.is_empty(), "too far");
        // No place known for the body: no.
        let mut h = Holds::default();
        h.native(&[1, 2], claim, |p: u32| up(0).map(|f| Facts { pos: (p != 2).then_some([0.; 3]), down: true, ..f }), persons, now);
        assert!(h.take().0.is_empty(), "no place");
        // Down within reach, or dead within reach: yes.
        let mut h = Holds::default();
        h.native(&[1, 2], claim, at(2, 2.5, true, true), persons, now);
        assert_eq!(h.attached_to(2), Some((1, Mode::Native)));
        let mut h = Holds::default();
        h.native(&[1, 2], claim, at(2, 2.5, false, false), persons, now);
        assert_eq!(h.attached_to(2), Some((1, Mode::Native)));
        // detach_player, then one empty state and the claim again: refused
        // until the wait is over.
        h.take();
        assert!(h.detach(2));
        h.native(&[1, 2], |_| None, at(2, 2.5, false, false), persons, now + RESEND);
        h.native(&[1, 2], claim, at(2, 2.5, false, false), persons, now + RESEND * 2);
        assert_eq!(h.attached_to(2), None, "not taken back at once");
        h.native(&[1, 2], |_| None, at(2, 2.5, false, false), persons, now + RESEND + REGRAB);
        h.native(&[1, 2], claim, at(2, 2.5, false, false), persons, now + RESEND + REGRAB);
        assert_eq!(h.attached_to(2), Some((1, Mode::Native)), "taken again after the wait");
        // Put down by the game and picked up again: no wait.
        h.native(&[1, 2], |_| None, at(2, 2.5, false, false), persons, now + REGRAB * 3);
        h.native(&[1, 2], claim, at(2, 2.5, false, false), persons, now + REGRAB * 3);
        assert_eq!(h.attached_to(2), Some((1, Mode::Native)));
    }

    /// A shared person is carried only if the server has it, it is a
    /// person, in the carrier's zone and within reach.
    #[test]
    fn a_shared_person_is_carried_only_if_it_is_one_and_near() {
        let now = Instant::now();
        let claim = |o: u32| move |_: u32| Some(carry(Carried::Object(o)));
        let mut h = Holds::default();
        h.native(&[1], claim(78), lying, persons, now);
        assert!(h.take().0.is_empty(), "no such person (or a car)");
        h.native(&[1], claim(77), lying, |_| Some(person([10., 0., 0.], 0)), now);
        assert!(h.take().0.is_empty(), "too far");
        let mut h = Holds::default();
        h.native(&[1], claim(77), lying, |_| Some(person([0.; 3], 3)), now);
        assert!(h.take().0.is_empty(), "another zone");
        // A person a script or another player made, or one at a wheel, is not
        // the carrier's to move; one their own game runs is.
        let made = |owner: u32| move |_: u32| Some(Person { ambient: false, owner, ..person([0.; 3], 0) });
        let mut h = Holds::default();
        h.native(&[1], claim(77), lying, made(5), now);
        assert!(h.take().0.is_empty(), "someone else's");
        h.native(&[1], claim(77), lying, |_| Some(Person { driving: true, ..person([0.; 3], 0) }), now + REGRAB);
        assert!(h.take().0.is_empty(), "at a wheel");
        let mut h = Holds::default();
        h.native(&[1], claim(77), lying, made(1), now);
        assert_eq!(h.object_carrier(77), Some(1), "the carrier's own");
        let mut h = Holds::default();
        h.native(&[1], claim(77), lying, persons, now);
        assert_eq!(h.object_carrier(77), Some(1));
        // Let go by a rule (the carrier got into a car): not taken back at once.
        h.check_objects(|id: u32| lying(id).map(|f| Facts { in_vehicle: true, ..f }), persons, now);
        assert_eq!(h.object_carrier(77), None);
        h.native(&[1], |_| None, lying, persons, now + RESEND);
        h.native(&[1], claim(77), lying, persons, now + RESEND);
        assert_eq!(h.object_carrier(77), None);
    }

    /// A shared person carried is checked at both ends while carried: one
    /// removed, moved to another zone, taken over by someone else's game
    /// (not the game's own), or kept far off is let go, and no joiner hears
    /// of it after.
    #[test]
    fn a_shared_person_carried_is_let_go_once_it_can_no_longer_be() {
        let now = Instant::now();
        let claim = move |_: u32| Some(carry(Carried::Object(77)));
        let made = Person { ambient: false, owner: 1, ..person([0.5, 0.5, 0.], 0) };
        for (then, what) in [
            (None, "removed"),
            (Some(Person { zone: 4, ..made }), "in another zone"),
            (Some(Person { owner: 6, ..made }), "someone else's now"),
            (Some(Person { driving: true, ..made }), "at a wheel"),
        ] {
            let mut h = Holds::default();
            h.native(&[1], claim, lying, |_| Some(made), now);
            assert_eq!(h.object_carrier(77), Some(1));
            assert_eq!(h.joined(9).len(), 1);
            h.take();
            h.check_objects(lying, |_| Some(made), now);
            assert!(h.take().0.is_empty(), "all is well");
            h.check_objects(lying, |_| then, now);
            assert_eq!(h.object_carrier(77), None, "{what}");
            assert_eq!(h.take().0, vec![Out { to: None, args: vec![Json::from("drop_object"), Json::from(77)] }], "{what}");
            assert!(h.joined(9).is_empty(), "{what}");
        }
        // Far off from the carrier for a while, once settled.
        let mut h = Holds::default();
        h.native(&[1], claim, lying, |_| Some(made), now);
        let far = |_: u32| Some(Person { pos: [30., 0., 0.], ..made });
        h.check_objects(lying, far, now + SETTLE);
        assert_eq!(h.object_carrier(77), Some(1), "a moment apart");
        h.check_objects(lying, far, now + SETTLE + APART_FOR);
        assert_eq!(h.object_carrier(77), None);
    }

    /// A player carried with the game's own carry is let go once on their
    /// feet again (no longer down, alive), as the server knows it.
    #[test]
    fn a_player_carried_who_gets_up_is_let_go() {
        let now = Instant::now();
        let mut h = Holds::default();
        let claim = Some(carry(Carried::Player(2)));
        h.native(&[1, 2], |p| if p == 1 { claim } else { None }, lying, persons, now);
        h.take();
        h.check(lying, now);
        assert!(h.take().0.is_empty(), "still down");
        // Dead is carried too.
        h.check(|id: u32| lying(id).map(|f| Facts { alive: id != 2, down: false, ..f }), now);
        assert!(h.take().0.is_empty(), "dead");
        h.check(everyone, now);
        assert_eq!(released(&mut h), vec![(2, Why::Recovered)]);
        // Put down by the rule, not by the carrier: no wait to pick them up
        // again once down.
        h.native(&[1, 2], |_| None, lying, persons, now);
        h.native(&[1, 2], |p| if p == 1 { claim } else { None }, lying, persons, now + RESEND);
        assert_eq!(h.attached_to(2), Some((1, Mode::Native)));
    }

    #[test]
    fn everyone_is_told_and_a_joiner_hears_who_is_held() {
        let mut h = Holds::default();
        let now = Instant::now();
        h.attach(1, 2, on(3), everyone, now).unwrap();
        let (out, told) = h.take();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].to, None);
        assert_eq!(out[0].args[0], "hold");
        assert_eq!(out[0].args[1], 2);
        assert_eq!(out[0].args[2], 3);
        assert_eq!(out[0].args[3], 0);
        assert_eq!(out[0].args[6], "escort");
        assert_eq!(told, vec![Told::Attached { id: 2, to: 3, mode: Mode::Escort }]);
        assert_eq!(told[0].event().0, "player_attached");
        assert_eq!(h.attached_to(2), Some((3, Mode::Escort)));
        assert_eq!(h.holding(3), Some(2));
        assert_eq!(h.joined(9), vec![Out { to: Some(9), args: out[0].args.clone() }]);
        assert!(h.detach(2));
        assert!(!h.detach(2), "once");
        let (out, told) = h.take();
        assert_eq!(out, vec![Out { to: None, args: vec![Json::from("release"), Json::from(2)] }]);
        assert_eq!(told, vec![Told::Detached { id: 2, to: 3, why: Why::Detached }]);
        assert_eq!(told[0].event(), ("player_detached", vec![Json::from(2), Json::from(3), Json::from("detached")]));
        assert!(h.joined(9).is_empty());
    }

    #[test]
    fn refusals() {
        let now = Instant::now();
        let mut h = Holds::default();
        assert_eq!(h.attach(1, 2, on(2), everyone, now), Err("a player can't be attached to themselves"));
        assert_eq!(h.attach(1, 2, on(200), everyone, now), Err("no such player"));
        assert_eq!(h.attach(1, 200, on(2), everyone, now), Err("no such player"));
        h.attach(1, 2, on(3), everyone, now).unwrap();
        assert_eq!(h.attach(1, 2, on(4), everyone, now), Err("already attached"));
        // Chains, either way, and so circles.
        assert_eq!(h.attach(1, 3, on(4), everyone, now), Err("holding someone"));
        assert_eq!(h.attach(1, 4, on(2), everyone, now), Err("attached to someone"));
        assert_eq!(h.attach(1, 3, on(2), everyone, now), Err("holding someone"));
        assert_eq!(h.attach(1, 5, on(3), everyone, now), Err("already holding someone"));
        let apart = |id: u32| if id == 6 { up(1) } else { up(0) };
        assert_eq!(h.attach(1, 6, on(7), apart, now), Err("not in the same zone"));
        let riding = |id: u32| up(0).map(|f| Facts { in_vehicle: id == 7, ..f });
        assert_eq!(h.attach(1, 6, on(7), riding, now), Err("in a vehicle"));
        let dead = |id: u32| up(0).map(|f| Facts { alive: id != 6, ..f });
        assert_eq!(h.attach(1, 6, on(7), dead, now), Err("dead"));
        assert_eq!(h.rows.len(), 1, "no refusal attached anyone");
        assert_eq!(h.take().0.len(), 1);
    }

    #[test]
    fn places_every_game_takes() {
        assert!(fits([1.1, 1.1, 1.1], [180., -180., 0.]));
        assert!(!fits([1.5, 1.5, 0.], [0.; 3]));
        assert!(!fits([f32::NAN, 0., 0.], [0.; 3]));
        assert!(!fits([0.; 3], [0., 181., 0.]));
        for m in [Mode::Escort, Mode::Carry, Mode::Custom] {
            let (_, offset, rotation) = m.preset();
            assert!(fits(offset, rotation), "{m:?}");
            assert_eq!(Mode::parse(m.name()), Some(m));
        }
        assert_eq!(Mode::parse("drag"), None);
    }

    #[test]
    fn a_leave_a_death_or_a_stop_lets_go() {
        let now = Instant::now();
        let mut h = Holds::default();
        h.attach(1, 2, on(3), everyone, now).unwrap();
        h.attach(2, 4, on(5), everyone, now).unwrap();
        h.attach(1, 6, on(7), everyone, now).unwrap();
        h.take();
        h.left(3);
        assert_eq!(released(&mut h), vec![(2, Why::Left)], "the carrier left");
        h.died(4);
        assert_eq!(released(&mut h), vec![(4, Why::Died)], "the held one died");
        h.stopped(1);
        assert_eq!(released(&mut h), vec![(6, Why::Stopped)]);
        h.stopped(1);
        h.left(9);
        assert!(h.take().0.is_empty());
    }

    #[test]
    fn the_rules_let_go_in_a_vehicle_another_zone_or_death() {
        let now = Instant::now();
        for (facts, why) in [
            (Box::new(|id: u32| up(0).map(|f| Facts { in_vehicle: id == 3, ..f })) as Box<dyn Fn(u32) -> Option<Facts>>, Why::Vehicle),
            (Box::new(|id: u32| if id == 2 { up(5) } else { up(0) }), Why::Zone),
            (Box::new(|id: u32| up(0).map(|f| Facts { alive: id != 3, ..f })), Why::Died),
            (Box::new(|id: u32| if id == 3 { None } else { up(0) }), Why::Left),
        ] {
            let mut h = Holds::default();
            h.attach(1, 2, on(3), everyone, now).unwrap();
            h.take();
            h.check(everyone, now);
            assert!(h.take().0.is_empty(), "all is well");
            h.check(facts, now);
            assert_eq!(released(&mut h), vec![(2, why)]);
        }
    }

    #[test]
    fn far_apart_for_a_while_after_settling_lets_go() {
        let now = Instant::now();
        let mut h = Holds::default();
        h.attach(1, 2, on(3), everyone, now).unwrap();
        h.take();
        let far = |id: u32| up(0).map(|f| Facts { pos: Some(if id == 2 { [30., 0., 0.] } else { [0.; 3] }), ..f });
        h.check(far, now + Duration::from_secs(4));
        h.check(far, now + Duration::from_secs(4) + APART_FOR);
        assert!(h.take().0.is_empty(), "still settling");
        let t = now + SETTLE;
        h.check(far, t);
        h.check(everyone, t + Duration::from_secs(1));
        h.check(far, t + Duration::from_secs(2));
        h.check(far, t + Duration::from_secs(2) + APART_FOR / 2);
        assert!(h.take().0.is_empty(), "together for a moment starts it again");
        h.check(far, t + Duration::from_secs(2) + APART_FOR);
        assert_eq!(released(&mut h), vec![(2, Why::Apart)]);
        // Unknown positions are no proof of anything.
        h.attach(1, 2, on(3), everyone, now).unwrap();
        h.take();
        let unknown = |_: u32| up(0).map(|f| Facts { pos: None, ..f });
        h.check(unknown, t + Duration::from_secs(60));
        assert!(h.take().0.is_empty());
    }
}
