//! Things a player can look at and pick an action on (`target.add`): a
//! server person, a shared car, another player, an object of a model, or a
//! sphere of the world. FiveM's ox_target and qb-target, as a server's
//! resources give them: the player holds a key, looks at the thing, and picks
//! one of the actions on it from a short list; the resource that added the
//! action hears `target_selected`.
//!
//! Each game that said [`READY`] is told the actions it may show, in
//! [`EVENT`]:
//! - `("target", id, {kind, label, icon?, distance, npc?|car?|player?|model?|x, y, z, radius})`:
//!   an action, new or changed;
//! - `("target_gone", id)`;
//! - `("target_reset")`: forget every action (the player changed zone; the
//!   actions of the new one follow).
//!
//! A game is told the actions of its own zone (and those of every zone) that
//! are for it (`can_see`). A pick comes back as the game's event [`SELECT`]
//! `(id, what)`, which is checked here (the zone, the thing, the distance,
//! how often) before the resource hears it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use sixm_script::Json;

use super::npcs::{Out, Seen};

/// The event that tells a game the actions it may show; scripts can't send it.
pub const EVENT: &str = "sixm:targets";
/// What a game sends once it takes [`EVENT`] (a game from before targets never
/// does, and is told nothing).
pub const READY: &str = "sixm:targets:ok";
/// What a game sends when its player picks an action; scripts never hear it
/// as such.
pub const SELECT: &str = "sixm:target";
/// Most actions one resource keeps.
pub const MOST_PER_RESOURCE: usize = 512;
/// Most actions on the server, all resources together.
pub const MOST: usize = 4096;
/// Most `add` and `can_see` one resource may ask for in [`RATE_WINDOW`].
pub const RATE: usize = 100;
const RATE_WINDOW: Duration = Duration::from_secs(1);
/// How far a player may be from the thing when not told (m), as ox_target's.
pub const DISTANCE: f32 = 2.0;
/// The shortest and longest distance an action may have (m).
pub const NEAREST: f32 = 0.5;
pub const FARTHEST: f32 = 10.0;
/// The largest sphere (m).
pub const MOST_RADIUS: f32 = 50.0;
/// What the server adds to a distance before it refuses a pick: a player's
/// last place is a moment old, and a car's place is its middle.
pub const SLACK: f32 = 2.0;
/// How often one player's picks are heard.
pub const SELECT_EVERY: Duration = Duration::from_millis(250);
/// Most bytes of a label, of an icon's name.
pub const MOST_LABEL: usize = 60;
pub const MOST_ICON: usize = 40;
/// Most players an action may be shown to by name (`can_see`).
pub const MOST_CAN_SEE: usize = 1024;
/// Furthest from 0 a place may be, on each axis (m).
pub const FURTHEST: f32 = 100_000.;

/// What an action is on.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// The server's person of this id (`npc.create`).
    Npc(u64),
    /// This shared car, or every shared car.
    Car(Option<u32>),
    /// This player, or every other player.
    Player(Option<u32>),
    /// Every object of this 64-bit model.
    Model(u64),
    /// A sphere of the world.
    Zone { at: [f32; 3], radius: f32 },
}

impl Kind {
    pub fn name(&self) -> &'static str {
        match self {
            Kind::Npc(_) => "npc",
            Kind::Car(_) => "car",
            Kind::Player(_) => "player",
            Kind::Model(_) => "model",
            Kind::Zone { .. } => "zone",
        }
    }
}

/// One action.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub label: String,
    /// A name for the scripts' own lists (ox_target's `icon`); the game's list
    /// shows none.
    pub icon: Option<String>,
    /// How far from the thing the player may be (m).
    pub distance: f32,
    pub kind: Kind,
    /// Only in this zone; every zone when none.
    pub zone: Option<u32>,
    /// Only for these players; everyone when none.
    pub can_see: Option<BTreeSet<u32>>,
}

fn finite(at: &[f32; 3]) -> bool {
    at.iter().all(|v| v.is_finite() && v.abs() <= FURTHEST)
}

impl Target {
    /// `label` on `kind`, `DISTANCE` away, in every zone, for everyone.
    pub fn new(label: &str, kind: Kind) -> Target {
        Target {
            label: label.to_owned(),
            icon: None,
            distance: DISTANCE,
            kind,
            zone: None,
            can_see: None,
        }
    }

    /// Why it can't be, if it can't.
    pub fn check(&self) -> Result<(), String> {
        if self.label.trim().is_empty() || self.label.len() > MOST_LABEL {
            return Err(format!("a label is 1 to {MOST_LABEL} bytes of words"));
        }
        if self.icon.as_ref().is_some_and(|i| i.len() > MOST_ICON) {
            return Err(format!("an icon is up to {MOST_ICON} bytes"));
        }
        if !(NEAREST..=FARTHEST).contains(&self.distance) {
            return Err(format!("a distance is {NEAREST} to {FARTHEST} m"));
        }
        match &self.kind {
            Kind::Model(0) => return Err("a model is 1 to 16 hex digits, not 0".into()),
            Kind::Zone { at, radius } => {
                if !finite(at) {
                    return Err(format!(
                        "a place is a number within {FURTHEST} of 0 on each axis"
                    ));
                }
                if !(radius.is_finite() && *radius > 0. && *radius <= MOST_RADIUS) {
                    return Err(format!("a radius is above 0, at most {MOST_RADIUS} m"));
                }
            }
            _ => {}
        }
        if self
            .can_see
            .as_ref()
            .is_some_and(|c| c.len() > MOST_CAN_SEE)
        {
            return Err(format!("can_see names at most {MOST_CAN_SEE} players"));
        }
        Ok(())
    }

    /// Whether player `id` in `zone` is shown it.
    fn for_player(&self, id: u32, zone: u32) -> bool {
        self.zone.is_none_or(|z| z == zone) && self.can_see.as_ref().is_none_or(|c| c.contains(&id))
    }
}

/// What a player picked an action on, as their game says.
#[derive(Clone, Debug, PartialEq)]
pub enum Thing {
    Npc(u64),
    Car(u32),
    Player(u32),
    /// An object of this model, where the game says it is.
    Model(u64, [f32; 3]),
    Zone,
}

fn three(o: &serde_json::Map<String, Json>) -> Option<[f32; 3]> {
    let f = |k: &str| {
        o.get(k)?
            .as_f64()
            .map(|v| v as f32)
            .filter(|v| v.is_finite() && v.abs() <= FURTHEST)
    };
    Some([f("x")?, f("y")?, f("z")?])
}

fn model_of(v: &Json) -> Option<u64> {
    let s = v.as_str()?;
    let hex = s.strip_prefix("0x").unwrap_or(s);
    (!hex.is_empty() && hex.len() <= 16)
        .then(|| u64::from_str_radix(hex, 16).ok())
        .flatten()
        .filter(|m| *m != 0)
}

impl Thing {
    /// The `what` a game sends: `{kind, npc?|car?|player?|model?, x, y, z}`.
    pub fn read(what: &Json) -> Option<Thing> {
        let o = what.as_object()?;
        let id = |k: &str| o.get(k).and_then(Json::as_u64);
        Some(match o.get("kind")?.as_str()? {
            "npc" => Thing::Npc(id("npc")?),
            "car" => Thing::Car(u32::try_from(id("car")?).ok()?),
            "player" => Thing::Player(u32::try_from(id("player")?).ok()?),
            "model" => Thing::Model(model_of(o.get("model")?)?, three(o)?),
            "zone" => Thing::Zone,
            _ => return None,
        })
    }
}

/// Why a pick is not heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    NoSuchTarget,
    NotForYou,
    OtherZone,
    /// Not the thing the action is on.
    NotIt,
    /// The thing is not there (any more).
    Gone,
    TooFar,
    TooOften,
}

/// A pick the resource hears: the resource copy, its name, the action's
/// `data`, and what it was on as the scripts read it.
#[derive(Clone, Debug, PartialEq)]
pub struct Selected {
    pub owner: u64,
    pub resource: String,
    pub data: Json,
    pub what: Json,
}

struct Row {
    /// The running copy of the resource that added it (a restart is a new one).
    owner: u64,
    resource: String,
    target: Target,
    /// The script's own value, kept here, handed back with each pick.
    data: Json,
    /// Changed each time the games are to be told it again.
    version: u64,
}

/// What a game was told: of which zone, and which actions at which version.
struct Told {
    zone: u32,
    ids: BTreeMap<u64, u64>,
}

#[derive(Default)]
pub struct Targets {
    last: u64,
    rows: BTreeMap<u64, Row>,
    told: BTreeMap<u32, Told>,
    out: Vec<Out>,
    /// Something changed since the games were last brought up to date.
    dirty: bool,
    /// When each resource last added or changed one, for [`RATE`].
    asked: BTreeMap<u64, VecDeque<Instant>>,
    /// When each player's last pick was heard.
    chosen: BTreeMap<u32, Instant>,
    /// The players whose game said [`READY`].
    ready: BTreeSet<u32>,
}

/// An action as its game is told it.
fn set_args(id: u64, t: &Target) -> Vec<Json> {
    let mut o = serde_json::Map::new();
    o.insert("kind".into(), Json::from(t.kind.name()));
    o.insert("label".into(), Json::from(t.label.as_str()));
    if let Some(i) = &t.icon {
        o.insert("icon".into(), Json::from(i.as_str()));
    }
    o.insert("distance".into(), Json::from(f64::from(t.distance)));
    match &t.kind {
        Kind::Npc(n) => {
            o.insert("npc".into(), Json::from(*n));
        }
        Kind::Car(c) => {
            if let Some(c) = c {
                o.insert("car".into(), Json::from(*c));
            }
        }
        Kind::Player(p) => {
            if let Some(p) = p {
                o.insert("player".into(), Json::from(*p));
            }
        }
        Kind::Model(m) => {
            o.insert("model".into(), Json::from(format!("{m:016x}")));
        }
        Kind::Zone { at, radius } => {
            for (k, v) in ["x", "y", "z"].iter().zip(at) {
                o.insert((*k).into(), Json::from(f64::from(*v)));
            }
            o.insert("radius".into(), Json::from(f64::from(*radius)));
        }
    }
    vec![Json::from("target"), Json::from(id), Json::Object(o)]
}

fn gone_args(id: u64) -> Vec<Json> {
    vec![Json::from("target_gone"), Json::from(id)]
}

fn gap(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b) * (a - b))
        .sum::<f32>()
        .sqrt()
}

impl Targets {
    /// Whether there is nothing to keep up: no action, and no game told of any.
    pub fn idle(&self) -> bool {
        self.rows.is_empty() && self.told.is_empty() && self.out.is_empty()
    }

    /// A rate check for resource copy `owner`, counted when it passes.
    fn may(&mut self, owner: u64, now: Instant) -> Result<(), String> {
        let asked = self.asked.entry(owner).or_default();
        while asked
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= RATE_WINDOW)
        {
            asked.pop_front();
        }
        if asked.len() >= RATE {
            return Err(format!("at most {RATE} actions added or changed a second"));
        }
        asked.push_back(now);
        Ok(())
    }

    /// Adds `target` for resource copy `owner` (of resource `resource`),
    /// with the script's `data`: its id.
    pub fn add(
        &mut self,
        owner: u64,
        resource: &str,
        target: Target,
        data: Json,
        now: Instant,
    ) -> Result<u64, String> {
        target.check()?;
        if self.rows.values().filter(|r| r.owner == owner).count() >= MOST_PER_RESOURCE {
            return Err(format!(
                "a resource keeps at most {MOST_PER_RESOURCE} actions"
            ));
        }
        if self.rows.len() >= MOST {
            return Err(format!("the server keeps at most {MOST} actions"));
        }
        self.may(owner, now)?;
        self.last += 1;
        let id = self.last;
        self.rows.insert(
            id,
            Row {
                owner,
                resource: resource.to_owned(),
                target,
                data,
                version: 0,
            },
        );
        self.dirty = true;
        Ok(id)
    }

    /// Shows action `id` to these players only, or (none) to everyone, if
    /// resource copy `owner` added it.
    pub fn can_see(
        &mut self,
        owner: u64,
        id: u64,
        who: Option<BTreeSet<u32>>,
        now: Instant,
    ) -> Result<(), String> {
        let Some(row) = self.rows.get(&id) else {
            return Err("no such action".into());
        };
        if row.owner != owner {
            return Err("another resource's action".into());
        }
        if who.as_ref().is_some_and(|c| c.len() > MOST_CAN_SEE) {
            return Err(format!("can_see names at most {MOST_CAN_SEE} players"));
        }
        if row.target.can_see == who {
            return Ok(());
        }
        self.may(owner, now)?;
        if let Some(row) = self.rows.get_mut(&id) {
            row.target.can_see = who;
        }
        self.dirty = true;
        Ok(())
    }

    /// Takes action `id` away, if resource copy `owner` added it.
    pub fn remove(&mut self, owner: u64, id: u64) -> bool {
        if self.rows.get(&id).is_none_or(|r| r.owner != owner) {
            return false;
        }
        self.rows.remove(&id);
        self.dirty = true;
        true
    }

    /// Resource copy `owner` stopped (or was started again): its actions go.
    pub fn stopped(&mut self, owner: u64) {
        self.asked.remove(&owner);
        let before = self.rows.len();
        self.rows.retain(|_, r| r.owner != owner);
        if self.rows.len() != before {
            self.dirty = true;
        }
    }

    /// Player `id` left: nothing more for their game.
    pub fn left(&mut self, id: u32) {
        self.ready.remove(&id);
        self.told.remove(&id);
        self.chosen.remove(&id);
        self.out.retain(|o| o.to != id);
    }

    /// Player `id`'s game said [`READY`]: it takes [`EVENT`].
    pub fn ready(&mut self, id: u32) {
        self.ready.insert(id);
        self.dirty = true;
    }

    /// Whether player `id`'s game said [`READY`].
    pub fn takes(&self, id: u32) -> bool {
        self.ready.contains(&id)
    }

    /// Brings each game up to the actions it may show: one that comes in, or
    /// whose zone changed, is told every one (after a reset, for one told of
    /// another zone before); after a change, each game is told what changed
    /// for it. `players` is everyone in now.
    pub fn sync(&mut self, players: &[Seen]) {
        let taking: std::collections::BTreeSet<u32> = players.iter().filter(|p| p.takes).map(|p| p.id).collect();
        self.told.retain(|id, _| taking.contains(id));
        if self.rows.is_empty() && !self.dirty {
            // Nothing to keep up: a game told of nothing needs nothing more.
            self.told.retain(|_, t| !t.ids.is_empty());
            if self.told.is_empty() {
                return;
            }
        }
        for p in players.iter().filter(|p| p.takes) {
            let before = self.told.get(&p.id).map(|t| t.zone);
            if !self.dirty && before == Some(p.zone) {
                continue;
            }
            let mut told = match self.told.remove(&p.id) {
                Some(t) if t.zone == p.zone => t,
                Some(_) => {
                    self.out.push(Out {
                        to: p.id,
                        args: vec![Json::from("target_reset")],
                    });
                    Told {
                        zone: p.zone,
                        ids: BTreeMap::new(),
                    }
                }
                None => Told {
                    zone: p.zone,
                    ids: BTreeMap::new(),
                },
            };
            let gone: Vec<u64> = told
                .ids
                .keys()
                .filter(|id| {
                    self.rows
                        .get(id)
                        .is_none_or(|r| !r.target.for_player(p.id, p.zone))
                })
                .copied()
                .collect();
            for id in gone {
                told.ids.remove(&id);
                self.out.push(Out {
                    to: p.id,
                    args: gone_args(id),
                });
            }
            for (&id, r) in &self.rows {
                if r.target.for_player(p.id, p.zone) && told.ids.get(&id) != Some(&r.version) {
                    told.ids.insert(id, r.version);
                    self.out.push(Out {
                        to: p.id,
                        args: set_args(id, &r.target),
                    });
                }
            }
            self.told.insert(p.id, told);
        }
        self.dirty = false;
    }

    /// Whether something changed or waits to be sent.
    pub fn pending(&self) -> bool {
        self.dirty || !self.out.is_empty()
    }

    /// What to send since the last time.
    pub fn take(&mut self) -> Vec<Out> {
        std::mem::take(&mut self.out)
    }

    /// Player `player`, in `zone` and last at `me`, picked action `id` on
    /// `thing`: whether its resource hears it, and what. `place` says where
    /// a person, a car or a player is and in which zone, when the server
    /// knows them.
    pub fn select(
        &mut self,
        player: u32,
        id: u64,
        thing: &Thing,
        zone: u32,
        me: Option<[f32; 3]>,
        place: impl Fn(&Thing) -> Option<(u32, [f32; 3])>,
        now: Instant,
    ) -> Result<Selected, Refused> {
        let row = self.rows.get(&id).ok_or(Refused::NoSuchTarget)?;
        let t = &row.target;
        if t.can_see.as_ref().is_some_and(|c| !c.contains(&player)) {
            return Err(Refused::NotForYou);
        }
        if t.zone.is_some_and(|z| z != zone) {
            return Err(Refused::OtherZone);
        }
        let it = match (&t.kind, thing) {
            (Kind::Npc(a), Thing::Npc(b)) => a == b,
            (Kind::Car(a), Thing::Car(b)) => a.is_none_or(|a| a == *b),
            (Kind::Player(a), Thing::Player(b)) => *b != player && a.is_none_or(|a| a == *b),
            (Kind::Model(a), Thing::Model(b, _)) => a == b,
            (Kind::Zone { .. }, Thing::Zone) => true,
            _ => false,
        };
        if !it {
            return Err(Refused::NotIt);
        }
        let (at, reach, mut what) = match (&t.kind, thing) {
            (Kind::Zone { at, radius }, _) => (
                *at,
                t.distance + radius + SLACK,
                serde_json::json!({"kind": "zone"}),
            ),
            (_, Thing::Model(m, at)) => (
                *at,
                t.distance + SLACK,
                serde_json::json!({"kind": "model", "model": format!("{m:016x}")}),
            ),
            _ => {
                let (z, at) = place(thing).ok_or(Refused::Gone)?;
                if z != zone {
                    return Err(Refused::OtherZone);
                }
                let what = match thing {
                    Thing::Npc(n) => serde_json::json!({"kind": "npc", "npc": n}),
                    Thing::Car(c) => serde_json::json!({"kind": "car", "car": c}),
                    Thing::Player(p) => serde_json::json!({"kind": "player", "player": p}),
                    _ => unreachable!("models and zones are above"),
                };
                (at, t.distance + SLACK, what)
            }
        };
        if !me.is_some_and(|me| gap(me, at) <= reach) {
            return Err(Refused::TooFar);
        }
        if self
            .chosen
            .get(&player)
            .is_some_and(|t| now.saturating_duration_since(*t) < SELECT_EVERY)
        {
            return Err(Refused::TooOften);
        }
        self.chosen.insert(player, now);
        what["x"] = Json::from(f64::from(at[0]));
        what["y"] = Json::from(f64::from(at[1]));
        what["z"] = Json::from(f64::from(at[2]));
        Ok(Selected {
            owner: row.owner,
            resource: row.resource.clone(),
            data: row.data.clone(),
            what,
        })
    }

    pub fn get(&self, id: u64) -> Option<(&str, &Target)> {
        self.rows.get(&id).map(|r| (r.resource.as_str(), &r.target))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SHOP: u64 = 1;
    const CREW: u64 = 2;

    fn seen(id: u32, zone: u32) -> Seen {
        Seen {
            id,
            zone,
            takes: true,
        }
    }

    fn kinds(out: &[Out], to: u32) -> Vec<String> {
        out.iter()
            .filter(|o| o.to == to)
            .map(|o| match o.args[0].as_str() {
                Some("target_reset") => "reset".to_owned(),
                Some(kind) => format!("{kind} {}", o.args[1]),
                None => "?".to_owned(),
            })
            .collect()
    }

    fn talk() -> Target {
        Target::new("Talk", Kind::Npc(7))
    }

    fn add(t: &mut Targets, owner: u64, target: Target) -> u64 {
        t.add(
            owner,
            if owner == SHOP { "shop" } else { "crew" },
            target,
            Json::Null,
            Instant::now(),
        )
        .unwrap()
    }

    #[test]
    fn what_a_game_is_sent() {
        let t = Target {
            icon: Some("comments".into()),
            distance: 3.,
            ..talk()
        };
        assert_eq!(
            set_args(4, &t),
            vec![
                json!("target"),
                json!(4),
                json!({"kind": "npc", "label": "Talk", "icon": "comments", "distance": 3.0, "npc": 7})
            ]
        );
        let zone = Target::new(
            "Rest",
            Kind::Zone {
                at: [1., 2., 3.],
                radius: 1.5,
            },
        );
        assert_eq!(
            set_args(5, &zone)[2],
            json!({"kind": "zone", "label": "Rest", "distance": 2.0, "x": 1.0, "y": 2.0, "z": 3.0, "radius": 1.5})
        );
        assert_eq!(
            set_args(6, &Target::new("Search", Kind::Car(None)))[2],
            json!({"kind": "car", "label": "Search", "distance": 2.0})
        );
        assert_eq!(
            set_args(6, &Target::new("Wave", Kind::Player(Some(3))))[2]["player"],
            json!(3)
        );
        assert_eq!(
            set_args(6, &Target::new("Use", Kind::Model(0xab)))[2]["model"],
            json!("00000000000000ab")
        );
        assert_eq!(gone_args(4), vec![json!("target_gone"), json!(4)]);
    }

    #[test]
    fn what_a_game_says_it_picked() {
        assert_eq!(
            Thing::read(&json!({"kind": "npc", "npc": 7, "x": 0, "y": 0, "z": 0})),
            Some(Thing::Npc(7))
        );
        assert_eq!(
            Thing::read(&json!({"kind": "car", "car": 12})),
            Some(Thing::Car(12))
        );
        assert_eq!(
            Thing::read(&json!({"kind": "player", "player": 3})),
            Some(Thing::Player(3))
        );
        assert_eq!(
            Thing::read(
                &json!({"kind": "model", "model": "00000000000000ab", "x": 1, "y": 2, "z": 3})
            ),
            Some(Thing::Model(0xab, [1., 2., 3.]))
        );
        assert_eq!(
            Thing::read(&json!({"kind": "zone", "x": 1, "y": 2, "z": 3})),
            Some(Thing::Zone)
        );
        for bad in [
            json!({"kind": "car"}),
            json!({"kind": "car", "car": -1}),
            json!({"kind": "model", "model": "0", "x": 1, "y": 2, "z": 3}),
            json!({"kind": "model", "model": "ab"}),
            json!({"kind": "dog"}),
            json!(3),
        ] {
            assert_eq!(Thing::read(&bad), None, "{bad}");
        }
    }

    #[test]
    fn limits() {
        let mut t = Targets::default();
        let now = Instant::now();
        let bad = [
            Target::new("", Kind::Car(None)),
            Target::new(&"x".repeat(61), Kind::Car(None)),
            Target {
                icon: Some("i".repeat(41)),
                ..talk()
            },
            Target {
                distance: 0.1,
                ..talk()
            },
            Target {
                distance: 11.,
                ..talk()
            },
            Target {
                distance: f32::NAN,
                ..talk()
            },
            Target::new("Use", Kind::Model(0)),
            Target::new(
                "Rest",
                Kind::Zone {
                    at: [f32::NAN, 0., 0.],
                    radius: 1.,
                },
            ),
            Target::new(
                "Rest",
                Kind::Zone {
                    at: [0., 0., 0.],
                    radius: 51.,
                },
            ),
            Target::new(
                "Rest",
                Kind::Zone {
                    at: [0., 0., 0.],
                    radius: 0.,
                },
            ),
        ];
        for b in bad {
            assert!(
                t.add(SHOP, "shop", b.clone(), Json::Null, now).is_err(),
                "{b:?}"
            );
        }
        for _ in 0..RATE {
            t.add(SHOP, "shop", talk(), Json::Null, now).unwrap();
        }
        assert!(
            t.add(SHOP, "shop", talk(), Json::Null, now)
                .unwrap_err()
                .contains("a second")
        );
        assert!(
            t.add(CREW, "crew", talk(), Json::Null, now).is_ok(),
            "each resource its own rate"
        );
        let mut at = now;
        while t.rows.values().filter(|r| r.owner == SHOP).count() < MOST_PER_RESOURCE {
            at += RATE_WINDOW;
            for _ in 0..RATE {
                if t.add(SHOP, "shop", talk(), Json::Null, at).is_err() {
                    break;
                }
            }
        }
        assert!(
            t.add(SHOP, "shop", talk(), Json::Null, at + RATE_WINDOW)
                .unwrap_err()
                .contains("at most 512")
        );
    }

    /// A game coming in is told the actions of its zone and of every zone,
    /// and only those for it; a game that doesn't take the targets' event is
    /// told nothing; a change reaches the games it is for.
    #[test]
    fn a_game_is_told_the_actions_for_it() {
        let mut t = Targets::default();
        let everywhere = add(&mut t, SHOP, talk());
        let here = add(
            &mut t,
            SHOP,
            Target {
                zone: Some(5),
                ..talk()
            },
        );
        let mine = add(
            &mut t,
            CREW,
            Target {
                can_see: Some([1].into()),
                ..Target::new("Wave", Kind::Player(None))
            },
        );
        assert!(t.take().is_empty(), "no game told yet");
        t.sync(&[
            seen(1, 0),
            seen(2, 5),
            Seen {
                id: 3,
                zone: 0,
                takes: false,
            },
        ]);
        let out = t.take();
        assert_eq!(
            kinds(&out, 1),
            [format!("target {everywhere}"), format!("target {mine}")]
        );
        assert_eq!(
            kinds(&out, 2),
            [format!("target {everywhere}"), format!("target {here}")]
        );
        assert!(kinds(&out, 3).is_empty(), "an old game");
        t.sync(&[seen(1, 0), seen(2, 5)]);
        assert!(t.take().is_empty(), "told once");
        // Who sees it changes: the one who no longer does is told it went.
        t.can_see(CREW, mine, Some([2].into()), Instant::now())
            .unwrap();
        t.sync(&[seen(1, 0), seen(2, 5)]);
        let out = t.take();
        assert_eq!(kinds(&out, 1), [format!("target_gone {mine}")]);
        assert_eq!(kinds(&out, 2), [format!("target {mine}")]);
        assert_eq!(
            t.can_see(SHOP, mine, None, Instant::now()),
            Err("another resource's action".into())
        );
        assert_eq!(
            t.can_see(SHOP, 99, None, Instant::now()),
            Err("no such action".into())
        );
        // A change of zone: a reset, then the new zone's.
        t.sync(&[seen(1, 5), seen(2, 5)]);
        assert_eq!(
            kinds(&t.take(), 1),
            [
                "reset".to_owned(),
                format!("target {everywhere}"),
                format!("target {here}")
            ]
        );
        // A player who left is told nothing more, and all again if back.
        t.left(2);
        assert!(t.remove(SHOP, here));
        t.sync(&[seen(1, 5)]);
        assert_eq!(kinds(&t.take(), 1), [format!("target_gone {here}")]);
        t.sync(&[seen(1, 5), seen(2, 0)]);
        assert_eq!(
            kinds(&t.take(), 2),
            [format!("target {everywhere}"), format!("target {mine}")]
        );
    }

    /// Only the resource that added an action takes it away; its stop takes
    /// all of its actions away from every game.
    #[test]
    fn an_action_is_its_resources() {
        let mut t = Targets::default();
        let a = add(&mut t, SHOP, talk());
        let b = add(&mut t, CREW, talk());
        t.sync(&[seen(1, 0)]);
        t.take();
        assert!(!t.remove(CREW, a));
        assert_eq!(t.get(a).map(|(r, _)| r), Some("shop"));
        t.stopped(SHOP);
        t.sync(&[seen(1, 0)]);
        assert_eq!(kinds(&t.take(), 1), [format!("target_gone {a}")]);
        assert!(t.get(a).is_none() && t.get(b).is_some());
        t.stopped(CREW);
        t.sync(&[seen(1, 0)]);
        assert_eq!(kinds(&t.take(), 1), [format!("target_gone {b}")]);
        t.sync(&[seen(1, 0)]);
        assert!(t.idle());
    }

    /// A pick is heard on the thing the action is on, from a player it is for,
    /// in its zone, within its distance (and the slack), a few times a second
    /// at most; the resource gets its data and what it was on.
    #[test]
    fn picks() {
        let mut t = Targets::default();
        let now = Instant::now();
        let clerk = t
            .add(SHOP, "shop", talk(), json!({"shop": "24/7"}), now)
            .unwrap();
        let search = add(
            &mut t,
            CREW,
            Target {
                can_see: Some([1, 2].into()),
                zone: Some(0),
                ..Target::new("Search", Kind::Car(None))
            },
        );
        let wave = add(&mut t, CREW, Target::new("Wave", Kind::Player(None)));
        let atm = add(&mut t, SHOP, Target::new("Use", Kind::Model(0xab)));
        let bench = add(
            &mut t,
            SHOP,
            Target::new(
                "Sit",
                Kind::Zone {
                    at: [50., 0., 0.],
                    radius: 3.,
                },
            ),
        );
        // Where the server has them: person 7 and car 12 at 10,0,0; player 3 at 11,0,0; car 13 in zone 4.
        let place = |th: &Thing| match th {
            Thing::Npc(7) | Thing::Car(12) => Some((0, [10., 0., 0.])),
            Thing::Car(13) => Some((4, [10., 0., 0.])),
            Thing::Player(3) => Some((0, [11., 0., 0.])),
            _ => None,
        };
        let me = Some([11., 0., 0.]);
        let mut at = now;
        let mut pick =
            |t: &mut Targets, who: u32, id: u64, th: Thing, zone: u32, me: Option<[f32; 3]>| {
                at += SELECT_EVERY;
                t.select(who, id, &th, zone, me, place, at)
            };
        assert_eq!(
            pick(&mut t, 1, 99, Thing::Npc(7), 0, me),
            Err(Refused::NoSuchTarget)
        );
        assert_eq!(
            pick(&mut t, 3, search, Thing::Car(12), 0, me),
            Err(Refused::NotForYou)
        );
        assert_eq!(
            pick(&mut t, 1, search, Thing::Car(12), 2, me),
            Err(Refused::OtherZone)
        );
        assert_eq!(
            pick(&mut t, 1, search, Thing::Car(13), 0, me),
            Err(Refused::OtherZone),
            "the car's own zone"
        );
        assert_eq!(
            pick(&mut t, 1, clerk, Thing::Npc(8), 0, me),
            Err(Refused::NotIt)
        );
        assert_eq!(
            pick(&mut t, 1, clerk, Thing::Car(12), 0, me),
            Err(Refused::NotIt)
        );
        assert_eq!(
            pick(&mut t, 3, wave, Thing::Player(3), 0, me),
            Err(Refused::NotIt),
            "not on oneself"
        );
        assert_eq!(
            pick(&mut t, 1, wave, Thing::Player(4), 0, me),
            Err(Refused::Gone)
        );
        assert_eq!(
            pick(&mut t, 1, clerk, Thing::Npc(7), 0, Some([15., 0., 0.])),
            Err(Refused::TooFar),
            "past 2 m and the slack"
        );
        assert_eq!(
            pick(&mut t, 1, clerk, Thing::Npc(7), 0, None),
            Err(Refused::TooFar),
            "nowhere yet"
        );
        let heard = pick(&mut t, 1, clerk, Thing::Npc(7), 0, me).unwrap();
        assert_eq!(
            heard,
            Selected {
                owner: SHOP,
                resource: "shop".into(),
                data: json!({"shop": "24/7"}),
                what: json!({"kind": "npc", "npc": 7, "x": 10.0, "y": 0.0, "z": 0.0}),
            }
        );
        assert_eq!(
            pick(&mut t, 1, search, Thing::Car(12), 0, me).unwrap().what["car"],
            json!(12)
        );
        assert_eq!(
            pick(&mut t, 1, wave, Thing::Player(3), 0, me)
                .unwrap()
                .what["player"],
            json!(3)
        );
        let used = pick(&mut t, 1, atm, Thing::Model(0xab, [12., 0., 0.]), 0, me).unwrap();
        assert_eq!(
            used.what,
            json!({"kind": "model", "model": "00000000000000ab", "x": 12.0, "y": 0.0, "z": 0.0})
        );
        assert_eq!(
            pick(&mut t, 1, atm, Thing::Model(0xab, [30., 0., 0.]), 0, me),
            Err(Refused::TooFar),
            "an object said to be far"
        );
        assert_eq!(
            pick(&mut t, 1, bench, Thing::Zone, 0, Some([56., 0., 0.]))
                .unwrap()
                .what["x"],
            json!(50.0),
            "within 3 + 2 + 2"
        );
        assert_eq!(
            pick(&mut t, 1, bench, Thing::Zone, 0, Some([58., 0., 0.])),
            Err(Refused::TooFar)
        );
        // Twice within a quarter of a second: the second isn't heard.
        let soon = at + SELECT_EVERY;
        assert!(
            t.select(2, clerk, &Thing::Npc(7), 0, me, place, soon)
                .is_ok()
        );
        assert_eq!(
            t.select(
                2,
                clerk,
                &Thing::Npc(7),
                0,
                me,
                place,
                soon + Duration::from_millis(100)
            ),
            Err(Refused::TooOften)
        );
        assert!(
            t.select(
                1,
                clerk,
                &Thing::Npc(7),
                0,
                me,
                place,
                soon + Duration::from_millis(100)
            )
            .is_ok(),
            "each player their own"
        );
    }
}
