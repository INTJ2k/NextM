//! Looking at something to pick an action on it (FiveM's ox_target and
//! qb-target): the player holds the target key (Left Alt unless they bound
//! another; on a pad a press of its button turns it on until a pick or B),
//! turns the camera onto a server person, a car, another player, an object of
//! a model or a sphere of the world, and picks one of the actions on it from
//! the game's own list menu ([`crate::list_menu`]) with the wheel, Tab, the
//! arrows or the D-pad, and a click, F (the game's use key), Enter or A. Where
//! that list cannot open (see [`Shown`]), the actions show in sixm's own
//! panel, or else in a notice that stays while the list is open.
//!
//! The actions come from two places:
//! - the server's (`target.add` there), as this game was told in [`EVENT`]
//!   once it said [`READY`]: `("target", id, {kind, label, icon?, distance,
//!   npc?|car?|player?|model?|x, y, z, radius})`, `("target_gone", id)` and
//!   `("target_reset")`. A pick goes back as event [`SELECT`] `(id, what)`;
//!   the server checks it before its resource hears it.
//! - this game's resources' own (`target.add` in a client script), kept per
//!   resource until it removes them or stops. A pick fires `target_selected
//!   (id, what)` in that resource alone; it may hide one first by answering
//!   `target_check(id, what)` with `false`.
//!
//! What is looked at is found as the scripts' shape tests find it: from where
//! things stand, not from their shapes. Each thing near the line from the
//! camera counts, the nearest along it first: a person within 0.6 m of the
//! line, a car within 1.8 m, an object within 0.6 m, a sphere within its
//! radius.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, Vector3, natives as n, pad, vk};
use serde_json::{Value as Json, json};

/// The server's event with the actions this game may show.
pub const EVENT: &str = "sixm:targets";
/// What this game sends on each connection: it takes [`EVENT`].
pub const READY: &str = "sixm:targets:ok";
/// What this game sends when its player picks one of the server's actions.
pub const SELECT: &str = "sixm:target";
/// Most of the server's kept: the server keeps fewer; this only bounds a wrong one.
const MOST: usize = 8192;
/// Most actions one resource of this game keeps.
pub const MOST_LOCAL: usize = 256;
/// Most bytes of a label, of an icon's name.
pub const MOST_LABEL: usize = 60;
pub const MOST_ICON: usize = 40;
/// The distance an action has when not given, and the shortest and longest (m).
pub const DISTANCE: f32 = 2.0;
pub const NEAREST: f32 = 0.5;
pub const FARTHEST: f32 = 10.0;
/// The largest sphere (m).
pub const MOST_RADIUS: f32 = 50.0;
/// How far along the camera's line things count (m): the camera is a few
/// metres behind the player.
const LINE: f32 = 30.0;
/// How often what is looked at is found again while the key is held.
const LOOK_EVERY: Duration = Duration::from_millis(120);
/// How near the camera's line each thing counts, and how much is added to an
/// action's distance for its size (m).
const PERSON: f32 = 0.6;
const CAR: f32 = 1.8;
const OBJECT: f32 = 0.6;
/// The low 53 bits of a model: all a FiveM script's number holds.
const MODEL_BITS: u64 = (1 << 53) - 1;

/// What an action is on.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// The server's person of this id.
    Npc(u64),
    /// This shared car; with none, every car (the server's actions: every
    /// shared car).
    Car(Option<u32>),
    /// This player, or every other player.
    Player(Option<u32>),
    /// Every object of this model.
    Model(u64),
    /// A sphere of the world.
    Zone { at: [f32; 3], radius: f32 },
}

/// One action.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub label: String,
    pub distance: f32,
    pub kind: Kind,
}

impl Action {
    /// Why it can't be, if it can't.
    pub fn check(&self) -> Result<(), String> {
        if self.label.trim().is_empty() || self.label.len() > MOST_LABEL {
            return Err(format!("a label is 1 to {MOST_LABEL} bytes of words"));
        }
        if !(NEAREST..=FARTHEST).contains(&self.distance) {
            return Err(format!("a distance is {NEAREST} to {FARTHEST} m"));
        }
        match &self.kind {
            Kind::Model(0) => Err("a model is 1 to 16 hex digits, not 0".into()),
            Kind::Zone { at, radius }
                if !at.iter().all(|v| v.is_finite())
                    || !(radius.is_finite() && *radius > 0. && *radius <= MOST_RADIUS) =>
            {
                Err(format!(
                    "a zone is {{x, y, z, radius}}, the radius above 0 and at most {MOST_RADIUS} m"
                ))
            }
            _ => Ok(()),
        }
    }
}

/// Whose an action is: the server's, or a resource of this game's.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Key {
    Server(u64),
    Local(String, u64),
}

/// What is looked at.
#[derive(Clone, Debug, PartialEq)]
pub enum Thing {
    Npc(u64),
    /// A car: the shared car's id, or none for one of the street's.
    Car(Option<u32>),
    Player(u32),
    /// An object of this model.
    Object(u64),
    /// A sphere: its middle and radius.
    Zone([f32; 3], f32),
}

/// A thing near the player, where it stands, and how near the camera's line
/// it counts (and what is added to a distance for its size).
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub thing: Thing,
    pub at: [f32; 3],
    pub size: f32,
}

impl Seen {
    /// What it is as a script (and the server) reads it: `{kind,
    /// npc?|car?|player?|model?, x, y, z}`.
    pub fn what(&self) -> Json {
        let mut o = match &self.thing {
            Thing::Npc(id) => json!({"kind": "npc", "npc": id}),
            Thing::Car(Some(id)) => json!({"kind": "car", "car": id}),
            Thing::Car(None) => json!({"kind": "car"}),
            Thing::Player(id) => json!({"kind": "player", "player": id}),
            Thing::Object(m) => json!({"kind": "model", "model": format!("{m:016x}")}),
            Thing::Zone(..) => json!({"kind": "zone"}),
        };
        o["x"] = json!(self.at[0]);
        o["y"] = json!(self.at[1]);
        o["z"] = json!(self.at[2]);
        o
    }
}

/// Whether an action (the server's when `server`) is on `thing`.
fn fits(kind: &Kind, server: bool, thing: &Thing) -> bool {
    match (kind, thing) {
        (Kind::Npc(a), Thing::Npc(b)) => a == b,
        (Kind::Car(Some(a)), Thing::Car(b)) => Some(*a) == *b,
        // The server knows only the shared cars.
        (Kind::Car(None), Thing::Car(b)) => !server || b.is_some(),
        (Kind::Player(a), Thing::Player(b)) => a.is_none_or(|a| a == *b),
        (Kind::Model(a), Thing::Object(b)) => model_fits(*a, *b),
        (Kind::Zone { at, radius }, Thing::Zone(b, r)) => at == b && radius == r,
        _ => false,
    }
}

/// Whether an action's model `want` is the game's model `have`: the same,
/// or a FiveM script's number, its low 53 bits.
fn model_fits(want: u64, have: u64) -> bool {
    want == have || want <= MODEL_BITS && want == have & MODEL_BITS
}

fn gap(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b) * (a - b))
        .sum::<f32>()
        .sqrt()
}

/// What the player at `me` looks at along the camera's line (from `eye`,
/// along the unit `dir`) that has actions for them, and those actions: the
/// nearest thing along the line within its size of it, with an action on it
/// whose distance (and the thing's size) reaches the player and that `allow`
/// lets through.
pub fn pick<'a>(
    eye: [f32; 3],
    dir: [f32; 3],
    me: [f32; 3],
    seen: &[Seen],
    actions: impl Iterator<Item = (Key, &'a Action)> + Clone,
    mut allow: impl FnMut(&Key, &Seen) -> bool,
) -> Option<(Seen, Vec<Key>)> {
    let mut near: Vec<(f32, &Seen)> = seen
        .iter()
        .filter_map(|s| {
            let w = [s.at[0] - eye[0], s.at[1] - eye[1], s.at[2] - eye[2]];
            let along = w[0] * dir[0] + w[1] * dir[1] + w[2] * dir[2];
            let off = gap(w, [dir[0] * along, dir[1] * along, dir[2] * along]);
            (along > 0. && along <= LINE && off <= s.size).then_some((along, s))
        })
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, s) in near {
        let keys: Vec<Key> = actions
            .clone()
            .filter(|(k, a)| {
                fits(&a.kind, matches!(k, Key::Server(_)), &s.thing)
                    && gap(me, s.at) <= a.distance + s.size
            })
            .map(|(k, _)| k)
            .filter(|k| allow(k, s))
            .collect();
        if !keys.is_empty() {
            return Some((s.clone(), keys));
        }
    }
    None
}

// --- the server's actions ---------------------------------------------------

static KNOWN: Mutex<BTreeMap<u64, Action>> = Mutex::new(BTreeMap::new());

fn known() -> std::sync::MutexGuard<'static, BTreeMap<u64, Action>> {
    KNOWN.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, PartialEq)]
enum Said {
    Set(u64, Action),
    Gone(u64),
    Reset,
}

fn hex64(v: &Json) -> Option<u64> {
    let s = v.as_str()?;
    (!s.is_empty() && s.len() <= 16)
        .then(|| u64::from_str_radix(s, 16).ok())
        .flatten()
        .filter(|m| *m != 0)
}

/// What one event of these kinds says. `None`: not one of them, or not one
/// this game can read.
fn read(args: &[Json]) -> Option<Said> {
    match (args.first()?.as_str()?, args.len()) {
        ("target_reset", 1) => Some(Said::Reset),
        ("target_gone", 2) => Some(Said::Gone(args[1].as_u64()?)),
        ("target", 3) => {
            let id = args[1].as_u64()?;
            let o = args[2].as_object()?;
            let f = |k: &str| {
                o.get(k)
                    .and_then(Json::as_f64)
                    .map(|v| v as f32)
                    .filter(|v| v.is_finite())
            };
            let id32 = |k: &str| {
                o.get(k)
                    .and_then(Json::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
            };
            let kind = match o.get("kind")?.as_str()? {
                "npc" => Kind::Npc(o.get("npc")?.as_u64()?),
                "car" => Kind::Car(if o.contains_key("car") {
                    Some(id32("car")?)
                } else {
                    None
                }),
                "player" => Kind::Player(if o.contains_key("player") {
                    Some(id32("player")?)
                } else {
                    None
                }),
                "model" => Kind::Model(hex64(o.get("model")?)?),
                "zone" => Kind::Zone {
                    at: [f("x")?, f("y")?, f("z")?],
                    radius: f("radius")?,
                },
                _ => return None,
            };
            let a = Action {
                label: o.get("label")?.as_str()?.to_owned(),
                distance: f("distance").unwrap_or(DISTANCE),
                kind,
            };
            a.check().ok()?;
            Some(Said::Set(id, a))
        }
        _ => None,
    }
}

/// Whether `args` is of the actions' kinds, and if so takes it.
pub fn apply(args: &[Json]) -> bool {
    let ours = args
        .first()
        .and_then(Json::as_str)
        .is_some_and(|k| matches!(k, "target" | "target_gone" | "target_reset"));
    if !ours {
        return false;
    }
    let mut k = known();
    match read(args) {
        Some(Said::Reset) => k.clear(),
        Some(Said::Gone(id)) => {
            k.remove(&id);
        }
        Some(Said::Set(id, a)) if k.len() < MOST || k.contains_key(&id) => {
            k.insert(id, a);
        }
        _ => {}
    }
    true
}

/// The connection ended.
pub fn clear() {
    known().clear();
}

/// How many of the server's are known.
pub fn count() -> usize {
    known().len()
}

/// Every action that may show now, the server's and this game's resources',
/// copied: no lock or borrow is held while a resource's `target_check` runs
/// in Lua (it may add or remove its own, and the server's may change).
fn actions_now(local: &Local) -> Vec<(Key, Action)> {
    let server = known();
    server
        .iter()
        .map(|(id, a)| (Key::Server(*id), a.clone()))
        .chain(local.all().map(|(k, a)| (k, a.clone())))
        .collect()
}

// --- this game's resources' actions ------------------------------------------

/// The actions this game's resources added, by resource.
#[derive(Clone, Default)]
pub struct Local {
    last: u64,
    by: BTreeMap<String, BTreeMap<u64, Action>>,
}

impl Local {
    /// Adds `action` for resource `owner`: its id.
    pub fn add(&mut self, owner: &str, action: Action) -> Result<u64, String> {
        action.check()?;
        let mine = self.by.entry(owner.to_owned()).or_default();
        if mine.len() >= MOST_LOCAL {
            return Err(format!("a resource keeps at most {MOST_LOCAL} actions"));
        }
        self.last += 1;
        mine.insert(self.last, action);
        Ok(self.last)
    }

    /// Takes `owner`'s action `id` away.
    pub fn remove(&mut self, owner: &str, id: u64) -> bool {
        let Some(mine) = self.by.get_mut(owner) else {
            return false;
        };
        let had = mine.remove(&id).is_some();
        if mine.is_empty() {
            self.by.remove(owner);
        }
        had
    }

    /// Resource `owner` stopped: its actions go.
    pub fn release(&mut self, owner: &str) {
        self.by.remove(owner);
    }

    pub fn is_empty(&self) -> bool {
        self.by.is_empty()
    }

    fn all(&self) -> impl Iterator<Item = (Key, &Action)> + Clone {
        self.by
            .iter()
            .flat_map(|(o, m)| m.iter().map(move |(id, a)| (Key::Local(o.clone(), *id), a)))
    }
}

/// An action as a client script gives it (`target.add`).
pub fn action_of(t: &mlua::Table) -> mlua::Result<Action> {
    use mlua::Value;
    let fail = |why: String| mlua::Error::runtime(why);
    let text = |k: &str| -> mlua::Result<Option<String>> {
        match t.raw_get::<Value>(k)? {
            Value::Nil => Ok(None),
            Value::String(s) => Ok(Some(s.to_str()?.to_owned())),
            _ => Err(fail(format!("{k} is text"))),
        }
    };
    let number = |v: Value, k: &str| -> mlua::Result<f64> {
        match v {
            Value::Integer(n) => Ok(n as f64),
            Value::Number(n) => Ok(n),
            _ => Err(fail(format!("{k} is a number"))),
        }
    };
    let whole = |k: &str| -> mlua::Result<Option<u64>> {
        match t.raw_get::<Value>(k)? {
            Value::Nil => Ok(None),
            v => {
                let n = number(v, k)?;
                (n >= 0. && n.fract() == 0. && n <= u64::MAX as f64)
                    .then_some(Some(n as u64))
                    .ok_or_else(|| fail(format!("{k} is a whole number from 0")))
            }
        }
    };
    let id32 = |k: &str| -> mlua::Result<Option<u32>> {
        whole(k)?
            .map(|n| {
                u32::try_from(n)
                    .map_err(|_| fail(format!("{k} is a whole number up to 0xFFFFFFFF")))
            })
            .transpose()
    };
    let label = text("label")?.ok_or_else(|| fail("a label is needed".into()))?;
    if text("icon")?.is_some_and(|i| i.len() > MOST_ICON) {
        return Err(fail(format!("an icon is up to {MOST_ICON} bytes")));
    }
    let kind = match text("kind")?.as_deref() {
        Some("npc") => Kind::Npc(
            whole("npc")?.ok_or_else(|| fail("a kind npc needs npc, the person's id".into()))?,
        ),
        Some("car") => Kind::Car(id32("car")?),
        Some("player") => Kind::Player(id32("player")?),
        Some("model") => {
            let m = match t.raw_get::<Value>("model")? {
                Value::String(s) => {
                    let s = s.to_string_lossy();
                    hex64(&Json::from(s.strip_prefix("0x").unwrap_or(&s)))
                }
                // A FiveM script's number: the low 53 bits.
                v @ (Value::Integer(_) | Value::Number(_)) => {
                    let n = number(v, "model")?;
                    (n.fract() == 0.)
                        .then(|| (n as i64 as u64) & MODEL_BITS)
                        .filter(|m| *m != 0)
                }
                _ => None,
            };
            Kind::Model(
                m.ok_or_else(|| fail("a kind model needs model, 1 to 16 hex digits".into()))?,
            )
        }
        Some("zone") => {
            let Value::Table(z) = t.raw_get::<Value>("zone")? else {
                return Err(fail("a kind zone needs zone = {x, y, z, radius}".into()));
            };
            let n = |k: &str| -> mlua::Result<f32> {
                Ok(number(z.raw_get(k)?, &format!("zone.{k}"))? as f32)
            };
            Kind::Zone {
                at: [n("x")?, n("y")?, n("z")?],
                radius: n("radius")?,
            }
        }
        Some(other) => {
            return Err(fail(format!(
                "no kind {other}: npc, car, player, model or zone"
            )));
        }
        None => {
            return Err(fail(
                "a kind is needed: npc, car, player, model or zone".into(),
            ));
        }
    };
    let distance = match t.raw_get::<Value>("distance")? {
        Value::Nil => DISTANCE,
        v => number(v, "distance")? as f32,
    };
    Ok(Action {
        label,
        distance,
        kind,
    })
}

/// `target.add` and `target.remove` for a client resource.
pub fn api(
    vm: &sixm_script::Vm,
    local: &std::rc::Rc<std::cell::RefCell<Local>>,
) -> Result<(), String> {
    let (state, owner) = (local.clone(), vm.name().to_owned());
    vm.function("target", "add", move |_, t: mlua::Table| {
        let a = action_of(&t).map_err(|e| mlua::Error::runtime(format!("target.add: {e}")))?;
        Ok(match state.borrow_mut().add(&owner, a) {
            Ok(id) => (Some(id), None),
            Err(why) => (None, Some(why)),
        })
    })?;
    let (state, owner) = (local.clone(), vm.name().to_owned());
    vm.function("target", "remove", move |_, id: u64| {
        Ok(state.borrow_mut().remove(&owner, id))
    })?;
    Ok(())
}

// --- the list ----------------------------------------------------------------

/// What the list asks of the game.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Open(Vec<String>, usize),
    Highlight(usize),
    Close,
    /// The player picked this action on this thing.
    Pick(Key, Seen),
}

/// The list as shown: its rows, on what, and the row chosen.
#[derive(Default)]
pub struct Menu {
    rows: Vec<(Key, String)>,
    on: Option<Seen>,
    selected: usize,
}

impl Menu {
    pub fn is_open(&self) -> bool {
        !self.rows.is_empty()
    }

    /// One turn: what is looked at and its rows now (none: nothing, or the
    /// key let go), the wheel or arrows turned (up positive), and whether a
    /// pick was asked for.
    pub fn step(
        &mut self,
        found: Option<(Seen, Vec<(Key, String)>)>,
        scroll: i32,
        confirm: bool,
    ) -> Vec<Act> {
        let Some((on, rows)) = found.filter(|(_, r)| !r.is_empty()) else {
            let open = self.is_open();
            *self = Menu::default();
            return if open { vec![Act::Close] } else { Vec::new() };
        };
        let mut acts = Vec::new();
        if rows != self.rows || self.on.as_ref().is_none_or(|o| o.thing != on.thing) {
            // The same row stays chosen when the list changes under it.
            let chosen = self.rows.get(self.selected).map(|r| &r.0);
            self.selected = chosen
                .and_then(|k| rows.iter().position(|r| &r.0 == k))
                .unwrap_or(0);
            acts.push(Act::Open(
                rows.iter().map(|r| r.1.clone()).collect(),
                self.selected,
            ));
            self.rows = rows;
        }
        self.on = Some(on);
        if scroll != 0 {
            self.selected = (self.selected as i32 - scroll.signum())
                .rem_euclid(self.rows.len() as i32) as usize;
            acts.push(Act::Highlight(self.selected));
        }
        if confirm {
            let key = self.rows[self.selected].0.clone();
            let on = self.on.take().expect("set above");
            *self = Menu::default();
            acts.push(Act::Pick(key, on));
            acts.push(Act::Close);
        }
        acts
    }
}

/// How the list is shown: the player always sees the actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// The game's own list menu.
    Game,
    /// The mod's own panel ([`crate::ui::target_list`]), drawn as the
    /// notices are, where the game's list did not open.
    Panel,
    /// Where neither draws: the chosen row and its place in a notice, said
    /// again until the list closes.
    Notice,
}

impl Shown {
    fn word(self) -> &'static str {
        match self {
            Shown::Game => "the game's list",
            Shown::Panel => "the panel",
            Shown::Notice => "the notice",
        }
    }

    /// Whether the keys are said in a notice of their own: the panel shows
    /// them, the notice says them in its own words.
    pub fn hint(self) -> bool {
        self == Shown::Game
    }
}

/// The game's list where it opened, else the panel where it is drawn, else
/// the notice.
pub fn shown_by(game_opened: bool, panel_drawn: bool) -> Shown {
    match (game_opened, panel_drawn) {
        (true, _) => Shown::Game,
        (false, true) => Shown::Panel,
        (false, false) => Shown::Notice,
    }
}

/// How long the list's notice lasts, and how often it is said again.
pub const NOTICE_MS: u32 = 1600;
pub const NOTICE_EVERY: Duration = Duration::from_millis(1000);

/// The notice for row `row` (from 0) of `rows`: "Buy  1/2" and the keys.
pub fn notice_line(rows: &[String], row: usize) -> String {
    let Some(last) = rows.len().checked_sub(1) else {
        return String::new();
    };
    let row = row.min(last);
    format!("{}  {}/{}  (Tab: next, F or Enter: pick)", rows[row], row + 1, rows.len())
}

/// The keys that pick, each down or not (or, as [`PickPress::step`]'s
/// `tapped`, pressed since the last tick).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PickKeys {
    /// F: the game's use key, as on its "F  TALK" prompts.
    pub f: bool,
    pub enter: bool,
    pub click: bool,
    /// The pad's A.
    pub pad: bool,
    /// The game's own list's accept (the key it shows by the chosen row,
    /// "Shift" on a keyboard), while that list is the one shown.
    pub accept: bool,
}

impl PickKeys {
    fn any(self) -> bool {
        self.f || self.enter || self.click || self.pad || self.accept
    }

    /// The first key set, by name: for the log.
    fn name(self) -> &'static str {
        [(self.f, "F"), (self.enter, "Enter"), (self.click, "a click"), (self.pad, "the pad's A"), (self.accept, "the list's accept")]
            .into_iter()
            .find(|k| k.0)
            .map_or("nothing", |k| k.1)
    }
}

/// Whether a pick is asked for: any of its keys, while the list is open.
pub fn picks(open: bool, keys: PickKeys) -> bool {
    open && keys.any()
}

/// How long every key that picks must stay up after a pick before another
/// press picks: one press read up for a tick or two (a key's state glitching,
/// the same press seen again as the pad's A or the game's accept) is still
/// the press that picked.
pub const PICK_REARM: Duration = Duration::from_millis(150);

/// One press, one pick: a key going down while the list is open picks, and
/// nothing picks again until every key that picks has been up for
/// [`PICK_REARM`]. A key already down when the list opens does not pick.
#[derive(Clone, Copy, Debug, Default)]
pub struct PickPress {
    was: PickKeys,
    /// A pick was made: the keys are not let go long enough yet.
    spent: bool,
    up_since: Option<Instant>,
}

impl PickPress {
    /// One tick: whether the list is open, the keys down now, and those the
    /// host says were pressed since the last tick (a press shorter than a
    /// tick). Gives the key that picked, if one did.
    pub fn step(&mut self, open: bool, held: PickKeys, tapped: PickKeys, now: Instant) -> Option<&'static str> {
        let went = PickKeys {
            f: held.f && !self.was.f || tapped.f,
            enter: held.enter && !self.was.enter || tapped.enter,
            click: held.click && !self.was.click || tapped.click,
            pad: held.pad && !self.was.pad || tapped.pad,
            accept: held.accept && !self.was.accept || tapped.accept,
        };
        self.was = held;
        if self.spent {
            if held.any() || tapped.any() {
                self.up_since = None;
                return None;
            }
            let since = *self.up_since.get_or_insert(now);
            if now.saturating_duration_since(since) < PICK_REARM {
                return None;
            }
            self.spent = false;
            self.up_since = None;
        }
        if !picks(open, went) {
            return None;
        }
        self.spent = true;
        Some(went.name())
    }
}

/// Whether the notice is said now: never said, other words, or the last one
/// is about to fade.
pub fn notice_due(last: Option<&(String, Instant)>, words: &str, now: Instant) -> bool {
    last.is_none_or(|(said, at)| said != words || now.saturating_duration_since(*at) >= NOTICE_EVERY)
}

// --- in the game -------------------------------------------------------------

/// A pick to hand on: one of the server's actions, or a resource's.
#[derive(Debug, PartialEq)]
pub enum Picked {
    Server(u64, Json),
    Local(String, u64, Json),
}

/// The target key's state and the list, from one tick to the next.
#[derive(Default)]
pub struct Ui {
    menu: Menu,
    /// The list's turn of the game's list menu, while ours is open.
    generation: Option<u64>,
    /// What was last found, and when.
    found: Option<(Seen, Vec<(Key, String)>)>,
    looked: Option<Instant>,
    /// Turned on by a press of the pad's button, until a pick or B.
    pad_on: bool,
    key_was: bool,
    /// The keys that pick: one press, one pick.
    press: PickPress,
    hinted: bool,
    /// How the open list is shown.
    shown: Option<Shown>,
    /// Why the game's list did not open was logged.
    said_why: bool,
    /// The list's notice last said, and when.
    noticed: Option<(String, Instant)>,
    /// Whether F is the list's (a person's prompt pressed then is dropped).
    f_gate: FGate,
}

/// What the player's game keeps from the game while they target: shooting and
/// aiming, and the weapon wheel's scroll (names not checked in the game; one
/// the game has no action for changes nothing).
const KEPT: &[&str] = &[
    "attack",
    "aim",
    "punch",
    "grapple",
    "input_select_next_weapon",
    "input_select_prev_weapon",
];

/// How long after F is let go a press of the game's own (a person's prompt,
/// "F  PARLER") is still the list's: the game may report it a few frames late.
pub const F_AFTER: Duration = Duration::from_millis(400);

/// Whether F belongs to the list: while it is open, and while F is still
/// held from a press made with the list open (a pick closes it at once),
/// until [`F_AFTER`] after it is let go. A person's prompt pressed then is
/// the same press of F, and is dropped.
#[derive(Clone, Copy, Debug, Default)]
pub struct FGate {
    /// F went down (or was down) while the list was open, and is still held
    /// or was let go at `up_since`.
    owned: bool,
    up_since: Option<Instant>,
}

impl FGate {
    /// One tick: the list open before this tick's keys, and F down.
    pub fn see(&mut self, open: bool, f_down: bool, now: Instant) {
        if f_down {
            self.owned |= open;
            self.up_since = None;
        } else if self.owned {
            let since = *self.up_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= F_AFTER {
                *self = FGate::default();
            }
        }
    }

    /// Whether the game's use (F) is the list's now: a person's prompt
    /// pressed is not the player's wish to use it.
    pub fn keeps_use(&self, open: bool, now: Instant) -> bool {
        open || (self.owned && self.up_since.is_none_or(|s| now.saturating_duration_since(s) < F_AFTER))
    }
}

/// What F does in the game, kept from it while F picks: the use button the
/// game's prompts and interactions are on (`INPUT_CONTEXT_A`, first) and
/// getting into a car.
const KEPT_FOR_F: &[&str] = &["input_context_a", "enter"];

/// What is kept from the game while targeting: [`KEPT`], and F's own actions
/// while the list is open or F is still down (from a pick, or pressed
/// while it opens), so one press of F never also gets into a car.
fn kept(open: bool, f_down: bool) -> Vec<&'static str> {
    let mut k = KEPT.to_vec();
    if open || f_down {
        k.extend_from_slice(KEPT_FOR_F);
    }
    k
}

fn coords(m: &Mod, g: Guid) -> Option<[f32; 3]> {
    larp_mod_api::game::coords(m, g).map(|v| [v.x, v.y, v.z])
}

/// The things near `me` that some action may be on.
fn scene(m: &Mod, me: [f32; 3], my_ped: Guid, npcs: &[(Guid, u64)], kinds: &[&Kind]) -> Vec<Seen> {
    let reach = FARTHEST + CAR + 2.;
    let close = |at: [f32; 3]| gap(at, me) <= reach;
    let mut out = Vec::new();
    if kinds.iter().any(|k| matches!(k, Kind::Npc(_))) {
        for &(g, id) in npcs {
            if let Some(at) = coords(m, g).filter(|a| close(*a)) {
                out.push(Seen {
                    thing: Thing::Npc(id),
                    at,
                    size: PERSON,
                });
            }
        }
    }
    if kinds.iter().any(|k| matches!(k, Kind::Player(_))) {
        for (id, g) in crate::puppets::plate_guids() {
            if g == my_ped {
                continue;
            }
            if let Some(at) = coords(m, g).filter(|a| close(*a)) {
                out.push(Seen {
                    thing: Thing::Player(id),
                    at,
                    size: PERSON,
                });
            }
        }
    }
    if kinds.iter().any(|k| matches!(k, Kind::Car(_))) {
        for g in crate::pool::vehicles().unwrap_or_default() {
            if let Some(at) = coords(m, g).filter(|a| close(*a)) {
                out.push(Seen {
                    thing: Thing::Car(crate::objects::object_id_for_vehicle(g)),
                    at,
                    size: CAR,
                });
            }
        }
    }
    let mut models: Vec<u64> = kinds
        .iter()
        .filter_map(|k| {
            if let Kind::Model(m) = k {
                Some(*m)
            } else {
                None
            }
        })
        .collect();
    models.sort_unstable();
    models.dedup();
    // A car of the model (a FiveM script's `addModel` of a car's name).
    if !models.is_empty() {
        for g in crate::pool::vehicles().unwrap_or_default() {
            let Some(at) = coords(m, g).filter(|a| close(*a)) else { continue };
            let Some(have) = crate::world::model_of(m, g) else { continue };
            if let Some(&model) = models.iter().find(|w| model_fits(**w, have)) {
                out.push(Seen { thing: Thing::Object(model), at, size: CAR });
            }
        }
    }
    // As `atm.near` finds an ATM: the nearest object of each model.
    for model in models.into_iter().take(32) {
        let args = Args::new()
            .vector(Vector3::new(me[0], me[1], me[2]))
            .float(FARTHEST + OBJECT)
            .u64(model)
            .bool(false)
            .bool(false)
            .bool(false);
        let Some(g) = m
            .call(n::GET_CLOSEST_OBJECT_OF_TYPE, &args)
            .map(|r| r.guid())
            .filter(|g| *g != Guid::NONE)
        else {
            continue;
        };
        if let Some(at) = coords(m, g) {
            out.push(Seen {
                thing: Thing::Object(model),
                at,
                size: OBJECT,
            });
        }
    }
    for k in kinds {
        if let Kind::Zone { at, radius } = k
            && !out.iter().any(|s| s.thing == Thing::Zone(*at, *radius))
        {
            out.push(Seen {
                thing: Thing::Zone(*at, *radius),
                at: *at,
                size: *radius,
            });
        }
    }
    out
}

impl Ui {
    /// Closes the list if it is ours, and forgets what was found.
    fn close(&mut self, m: &Mod) {
        if self
            .generation
            .take()
            .is_some_and(|g| crate::list_menu::generation() == Some(g))
        {
            crate::list_menu::close(m);
        }
        self.menu = Menu::default();
        self.found = None;
        self.looked = None;
        self.hide_own();
    }

    /// Takes the mod's own panel or notice away.
    fn hide_own(&mut self) {
        if self.shown.take() == Some(Shown::Panel) {
            crate::ui::show_target_list_off();
        }
        self.noticed = None;
    }

    /// The open list as the mod's own panel or notice, each tick: what is
    /// chosen now, and the notice said again before it fades.
    fn show_own(&mut self, m: &Mod) {
        if !self.menu.is_open() {
            return;
        }
        let rows: Vec<String> = self.menu.rows.iter().map(|r| r.1.clone()).collect();
        let selected = self.menu.selected;
        if self.shown == Some(Shown::Panel)
            && !crate::ui::show_target_list(m, Some(crate::ui::target_list::TargetList { rows: rows.clone(), selected }))
        {
            // egui stopped drawing: say it instead.
            self.shown = Some(Shown::Notice);
        }
        if self.shown == Some(Shown::Notice) {
            let words = notice_line(&rows, selected);
            let now = Instant::now();
            if notice_due(self.noticed.as_ref(), &words, now) {
                crate::ui::notify(m, &words, NOTICE_MS);
                self.noticed = Some((words, now));
            }
        }
    }

    /// One tick. `npcs`: the server's people standing here, by ped. `busy`:
    /// something else has the keys (the console, a page, a menu, chat).
    /// `check`: whether a resource's action may show on what is looked at
    /// (its `target_check`). Gives a pick, if one was made.
    pub fn tick(
        &mut self,
        m: &Mod,
        npcs: &[(Guid, u64)],
        local: &std::rc::Rc<std::cell::RefCell<Local>>,
        busy: bool,
        mut check: impl FnMut(&str, u64, &Json) -> bool,
    ) -> Option<Picked> {
        let f_down = crate::keys::down(m, u32::from(b'F'));
        let (held, tapped) = self.pick_keys(m, f_down);
        let now = Instant::now();
        // Nothing to pick: the key and its pad buttons are the game's.
        if known().is_empty() && local.borrow().is_empty() {
            if self.menu.is_open() || self.generation.is_some() {
                self.close(m);
            }
            self.pad_on = false;
            self.f_gate = FGate::default();
            self.press.step(false, held, tapped, now);
            return None;
        }
        self.f_gate.see(self.menu.is_open(), f_down, Instant::now());
        let key_held = crate::keys::target_held(m, self.key_was);
        self.key_was = key_held;
        if crate::keys::target_pad_pressed(m) {
            self.pad_on = !self.pad_on;
        }
        let me_ped = larp_mod_api::game::player_ped(m);
        let on_foot =
            me_ped.is_some_and(|p| larp_mod_api::game::in_any_vehicle(m, p) == Some(false));
        let theirs = crate::list_menu::is_open()
            && self
                .generation
                .is_none_or(|g| crate::list_menu::generation() != Some(g));
        let active = (key_held || self.pad_on)
            && on_foot
            && !busy
            && !theirs
            && crate::controller::foreground();
        let none = count() == 0 && local.borrow().is_empty();
        if !active || none {
            if self.menu.is_open() || self.generation.is_some() {
                self.close(m);
            }
            if !active {
                self.pad_on &= !busy && on_foot;
            }
            self.press.step(false, held, tapped, now);
            return None;
        }
        crate::control_actions::keep(m, &kept(self.menu.is_open(), f_down));
        if self
            .looked
            .is_none_or(|t| now.saturating_duration_since(t) >= LOOK_EVERY)
        {
            self.looked = Some(now);
            let actions = actions_now(&local.borrow());
            let kinds: Vec<&Kind> = actions.iter().map(|(_, a)| &a.kind).collect();
            let me_ped = me_ped.expect("on foot");
            let found = (|| {
                let me = coords(m, me_ped)?;
                let cam = crate::world::camera(m)?;
                let dir = crate::world::forward(cam.pitch, cam.heading);
                let seen = scene(m, me, me_ped, npcs, &kinds);
                let (on, keys) = pick(
                    [cam.at.x, cam.at.y, cam.at.z],
                    dir,
                    me,
                    &seen,
                    actions.iter().map(|(k, a)| (k.clone(), a)),
                    |k, s| match k {
                        Key::Server(_) => true,
                        Key::Local(owner, id) => check(owner, *id, &s.what()),
                    },
                )?;
                let rows = keys
                    .into_iter()
                    .filter_map(|k| {
                        let label = actions.iter().find(|(a, _)| *a == k)?.1.label.clone();
                        Some((k, label))
                    })
                    .take(crate::list_menu::MOST_ROWS)
                    .collect();
                Some((on, rows))
            })();
            self.found = found;
        }
        let open = self.menu.is_open();
        let wheel = if open {
            crate::ui::take_wheel_notches()
        } else {
            0
        };
        let up = m.key_pressed(vk::UP) || crate::pad_source::pressed(m, pad::UP);
        let down = m.key_pressed(vk::DOWN)
            || m.key_pressed(vk::TAB)
            || crate::pad_source::pressed(m, pad::DOWN);
        let scroll = if wheel != 0 {
            wheel
        } else {
            i32::from(up) - i32::from(down)
        };
        let by = self.press.step(open, held, tapped, now);
        if let Some(key) = by {
            m.log(&format!("target: picked with {key} ({})", self.shown.map_or("-", Shown::word)));
        }
        let confirm = by.is_some();
        if m.key_pressed(vk::BACK) || crate::pad_source::pressed(m, pad::B) {
            self.pad_on = false;
            self.close(m);
            return None;
        }
        let mut picked = None;
        for act in self.menu.step(self.found.clone(), scroll, confirm) {
            match act {
                Act::Open(rows, row) => {
                    let opened = match crate::list_menu::open(m, &rows, row, None) {
                        Ok(()) => {
                            self.generation = crate::list_menu::generation();
                            true
                        }
                        Err(why) => {
                            if !std::mem::replace(&mut self.said_why, true) {
                                m.log(&format!(
                                    "target: the game's list menu did not open: {why}; the actions show in sixm's own panel"
                                ));
                            }
                            self.generation = None;
                            false
                        }
                    };
                    let panel = !opened
                        && crate::ui::show_target_list(
                            m,
                            Some(crate::ui::target_list::TargetList { rows: rows.clone(), selected: row }),
                        );
                    if self.shown == Some(Shown::Panel) && !panel {
                        crate::ui::show_target_list_off();
                    }
                    let shown = shown_by(opened, panel);
                    if shown.hint() && !self.hinted {
                        self.hinted = true;
                        crate::ui::notify(m, "Wheel, Tab or arrows to choose. Click, F or Enter picks.", 3000);
                    }
                    self.shown = Some(shown);
                }
                Act::Highlight(row) => {
                    if self.shown == Some(Shown::Game) {
                        crate::list_menu::highlight(m, row);
                    }
                }
                Act::Close => {
                    if self
                        .generation
                        .take()
                        .is_some_and(|g| crate::list_menu::generation() == Some(g))
                    {
                        crate::list_menu::close(m);
                    }
                    self.hide_own();
                }
                Act::Pick(key, on) => {
                    self.pad_on = false;
                    self.found = None;
                    self.looked = None;
                    picked = Some(match key {
                        Key::Server(id) => Picked::Server(id, on.what()),
                        Key::Local(owner, id) => Picked::Local(owner, id, on.what()),
                    });
                }
            }
        }
        self.show_own(m);
        picked
    }

    /// The keys that pick: those down now, and those pressed since the last
    /// tick (the pad's A, the game's accept). The game's list's own accept
    /// counts while that list is ours and shown.
    fn pick_keys(&self, m: &Mod, f_down: bool) -> (PickKeys, PickKeys) {
        let ours = self.shown == Some(Shown::Game) && self.owns_game_list();
        let (accept_held, accept_tapped) = if ours { crate::list_menu::accept(m) } else { (false, false) };
        let held = PickKeys {
            f: f_down,
            enter: m.key_down(vk::ENTER),
            click: crate::keys::down(m, 0x01),
            pad: crate::pad_source::sample(m).is_some_and(|p| p.buttons & pad::A != 0),
            accept: accept_held,
        };
        let tapped = PickKeys {
            pad: crate::pad_source::pressed(m, pad::A),
            accept: accept_tapped,
            ..PickKeys::default()
        };
        (held, tapped)
    }

    /// Whether the game's list open now is the target's.
    pub fn owns_game_list(&self) -> bool {
        self.generation.is_some_and(|g| crate::list_menu::generation() == Some(g))
    }

    /// Whether F is the list's now: a press of a person's own prompt (the
    /// game's use, F) is then the same press as the pick, and is dropped.
    pub fn keeps_use(&self) -> bool {
        self.f_gate.keeps_use(self.menu.is_open(), Instant::now())
    }

    /// Everything goes (the resources stopped, the game is unloading).
    pub fn reset(&mut self, m: &Mod) {
        self.close(m);
        self.pad_on = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tests that use the one list of known actions take turns.
    static TESTS: Mutex<()> = Mutex::new(());

    fn act(kind: Kind) -> Action {
        Action {
            label: "Use".into(),
            distance: DISTANCE,
            kind,
        }
    }

    #[test]
    fn reads_what_the_server_sends() {
        let set = |o: Json| read(&[json!("target"), json!(4), o]);
        assert_eq!(
            set(
                json!({"kind": "npc", "npc": 7, "label": "Talk", "icon": "comments", "distance": 3.0})
            ),
            Some(Said::Set(
                4,
                Action {
                    label: "Talk".into(),
                    distance: 3.,
                    kind: Kind::Npc(7)
                }
            ))
        );
        assert_eq!(
            set(json!({"kind": "car", "label": "Search", "distance": 2.0})),
            Some(Said::Set(4, act_l("Search", Kind::Car(None))))
        );
        assert_eq!(
            set(json!({"kind": "car", "car": 12, "label": "Search"})),
            Some(Said::Set(4, act_l("Search", Kind::Car(Some(12)))))
        );
        assert_eq!(
            set(json!({"kind": "player", "label": "Wave"})),
            Some(Said::Set(4, act_l("Wave", Kind::Player(None))))
        );
        assert_eq!(
            set(json!({"kind": "model", "model": "00000000000000ab", "label": "Use"})),
            Some(Said::Set(4, act(Kind::Model(0xab))))
        );
        assert_eq!(
            set(json!({"kind": "zone", "x": 1, "y": 2, "z": 3, "radius": 1.5, "label": "Use"})),
            Some(Said::Set(
                4,
                act(Kind::Zone {
                    at: [1., 2., 3.],
                    radius: 1.5
                })
            ))
        );
        assert_eq!(read(&[json!("target_gone"), json!(4)]), Some(Said::Gone(4)));
        assert_eq!(read(&[json!("target_reset")]), Some(Said::Reset));
        for bad in [
            json!({"kind": "npc", "label": "Talk"}),
            json!({"kind": "car", "car": -1, "label": "Search"}),
            json!({"kind": "model", "model": "0", "label": "Use"}),
            json!({"kind": "zone", "x": 1, "y": 2, "radius": 1, "label": "Use"}),
            json!({"kind": "npc", "npc": 7, "label": ""}),
            json!({"kind": "npc", "npc": 7, "label": "Talk", "distance": 50}),
            json!({"kind": "dog", "label": "Pat"}),
        ] {
            assert_eq!(set(bad.clone()), None, "{bad}");
        }
    }

    fn act_l(label: &str, kind: Kind) -> Action {
        Action {
            label: label.into(),
            distance: DISTANCE,
            kind,
        }
    }

    /// The actions to look over are a copy: the server's list is not locked
    /// while a resource's `target_check` runs, so one may change it meanwhile.
    #[test]
    fn the_actions_looked_over_are_a_copy() {
        let _turn = TESTS.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        assert!(apply(&[
            json!("target"),
            json!(1),
            json!({"kind": "npc", "npc": 7, "label": "Talk"})
        ]));
        let mut local = Local::default();
        let mine = local.add("shop", act(Kind::Player(None))).unwrap();
        let actions = actions_now(&local);
        assert_eq!(
            actions,
            vec![
                (Key::Server(1), act_l("Talk", Kind::Npc(7))),
                (Key::Local("shop".into(), mine), act(Kind::Player(None))),
            ]
        );
        // What a `target_check` might do while the copy is looked over.
        assert!(KNOWN.try_lock().is_ok(), "the server's list is free");
        assert!(apply(&[json!("target_reset")]));
        assert!(local.remove("shop", mine));
        assert_eq!(actions.len(), 2, "the copy stands");
        clear();
    }

    /// The kinds are taken here and nowhere else; a reset forgets them all.
    #[test]
    fn the_server_says_what_can_be_picked() {
        let _turn = TESTS.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        assert!(apply(&[
            json!("target"),
            json!(1),
            json!({"kind": "npc", "npc": 7, "label": "Talk"})
        ]));
        assert!(apply(&[
            json!("target"),
            json!(2),
            json!({"kind": "player", "label": "Wave"})
        ]));
        assert_eq!(count(), 2);
        assert!(apply(&[json!("target_gone"), json!(1)]));
        assert_eq!(count(), 1);
        assert!(apply(&[json!("target_reset")]));
        assert_eq!(count(), 0);
        assert!(!apply(&[json!("npc"), json!(1)]), "a person's");
        assert!(!apply(&[json!("set"), json!(1)]), "a prop's");
        assert!(
            apply(&[json!("target"), json!("bad")]),
            "ours, though unreadable"
        );
        assert_eq!(count(), 0);
        clear();
    }

    /// What a script's action is: each kind, the distance, and what is wrong.
    #[test]
    fn a_scripts_action() {
        let lua = mlua::Lua::new();
        let read = |src: &str| -> Result<Action, String> {
            let t: mlua::Table = lua.load(src).eval().map_err(|e| e.to_string())?;
            action_of(&t).map_err(|e| e.to_string())
        };
        assert_eq!(
            read("return {kind = 'car', label = 'Lock'}"),
            Ok(act_l("Lock", Kind::Car(None)))
        );
        assert_eq!(
            read("return {kind = 'npc', npc = 3, label = 'Talk', distance = 3}")
                .map(|a| (a.kind, a.distance)),
            Ok((Kind::Npc(3), 3.))
        );
        assert_eq!(
            read("return {kind = 'player', player = 5, label = 'Wave'}").map(|a| a.kind),
            Ok(Kind::Player(Some(5)))
        );
        assert_eq!(
            read("return {kind = 'model', model = '0x00ab', label = 'Use'}").map(|a| a.kind),
            Ok(Kind::Model(0xab))
        );
        // A FiveM script's model number: its low 53 bits.
        assert_eq!(
            read("return {kind = 'model', model = -1, label = 'Use'}").map(|a| a.kind),
            Ok(Kind::Model(MODEL_BITS))
        );
        assert_eq!(
            read("return {kind = 'zone', zone = {x = 1, y = 2, z = 3, radius = 4}, label = 'Sit'}")
                .map(|a| a.kind),
            Ok(Kind::Zone {
                at: [1., 2., 3.],
                radius: 4.
            })
        );
        for bad in [
            "return {kind = 'car'}",
            "return {label = 'Use'}",
            "return {kind = 'dog', label = 'Pat'}",
            "return {kind = 'npc', label = 'Talk'}",
            "return {kind = 'model', model = 'zz', label = 'Use'}",
            "return {kind = 'zone', label = 'Sit'}",
            "return {kind = 'car', label = 'Lock', icon = string.rep('i', 41)}",
            "return {kind = 'car', label = 'Lock', car = -2}",
        ] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }

    /// A resource's actions are its own, at most 256, and go when it stops.
    #[test]
    fn a_resources_own_actions() {
        let mut l = Local::default();
        let a = l.add("shop", act(Kind::Car(None))).unwrap();
        let b = l.add("crew", act(Kind::Player(None))).unwrap();
        assert_ne!(a, b);
        assert!(
            l.add(
                "shop",
                Action {
                    distance: 20.,
                    ..act(Kind::Car(None))
                }
            )
            .is_err()
        );
        assert!(!l.remove("crew", a), "another's");
        assert!(l.remove("shop", a));
        l.release("crew");
        assert!(l.is_empty());
        for _ in 0..MOST_LOCAL {
            l.add("shop", act(Kind::Car(None))).unwrap();
        }
        assert!(
            l.add("shop", act(Kind::Car(None)))
                .unwrap_err()
                .contains("at most 256")
        );
    }

    /// `target.add` and `target.remove` in a client script.
    #[test]
    fn the_scripts_functions() {
        let vm = sixm_script::Vm::new("shop", sixm_script::Limits::SERVER, |_| {}).unwrap();
        let local = std::rc::Rc::new(std::cell::RefCell::new(Local::default()));
        api(&vm, &local).unwrap();
        assert_eq!(
            vm.eval("local id = target.add({kind = 'car', label = 'Lock'}) return id")
                .unwrap(),
            json!(1)
        );
        assert_eq!(
            vm.eval("return {target.add({kind = 'car', label = ''})}")
                .unwrap(),
            json!([null, "a label is 1 to 60 bytes of words"])
        );
        assert!(
            vm.eval("return target.add({kind = 'dog', label = 'Pat'})")
                .is_err()
        );
        assert_eq!(
            vm.eval("return {target.remove(1), target.remove(1)}")
                .unwrap(),
            json!([true, false])
        );
    }

    fn person(id: u64, at: [f32; 3]) -> Seen {
        Seen {
            thing: Thing::Npc(id),
            at,
            size: PERSON,
        }
    }

    /// The nearest thing along the line with an action in reach is picked,
    /// with every action on it in reach; one off the line, behind the camera,
    /// or out of reach isn't.
    #[test]
    fn what_is_looked_at() {
        let eye = [0., -4., 1.5];
        let dir = [0., 1., 0.];
        let me = [0., 0., 1.];
        let talk = Action {
            label: "Talk".into(),
            distance: 2.,
            kind: Kind::Npc(1),
        };
        let buy = Action {
            label: "Buy".into(),
            distance: 3.,
            kind: Kind::Npc(1),
        };
        let far = Action {
            label: "Wave".into(),
            distance: 2.,
            kind: Kind::Npc(2),
        };
        let actions = [
            (Key::Server(10), &talk),
            (Key::Local("shop".into(), 3), &buy),
            (Key::Server(11), &far),
        ];
        let all = || actions.iter().map(|(k, a)| (k.clone(), *a));
        let seen = [
            person(2, [0., 6., 1.]),
            person(1, [0.3, 1.5, 1.]),
            person(3, [0., 1., 1.]),
        ];
        let got = pick(eye, dir, me, &seen, all(), |_, _| true).unwrap();
        assert_eq!(
            got.0.thing,
            Thing::Npc(1),
            "person 3 has none, person 2 is out of reach"
        );
        assert_eq!(got.1, [Key::Server(10), Key::Local("shop".into(), 3)]);
        // A resource hides its own.
        let got = pick(eye, dir, me, &seen, all(), |k, _| {
            !matches!(k, Key::Local(..))
        })
        .unwrap();
        assert_eq!(got.1, [Key::Server(10)]);
        // Looking away, or the person behind the camera, or too far.
        assert!(pick(eye, [1., 0., 0.], me, &seen, all(), |_, _| true).is_none());
        assert!(
            pick(eye, dir, me, &[person(1, [0., -6., 1.])], all(), |_, _| {
                true
            })
            .is_none()
        );
        assert!(
            pick(
                eye,
                dir,
                [0., -2.0, 1.],
                &[person(1, [0., 3., 1.])],
                all(),
                |_, _| true
            )
            .is_none(),
            "5 m away"
        );
        // The nearer of two along the line.
        let both = [person(2, [0., 1.2, 1.]), person(1, [0., 1.5, 1.])];
        let near = Action {
            label: "Wave".into(),
            distance: 2.,
            kind: Kind::Npc(2),
        };
        let got = pick(
            eye,
            dir,
            me,
            &both,
            [(Key::Server(10), &talk), (Key::Server(11), &near)].into_iter(),
            |_, _| true,
        )
        .unwrap();
        assert_eq!(got.0.thing, Thing::Npc(2));
    }

    /// Which things each kind of action is on.
    #[test]
    fn kinds_fit_their_things() {
        assert!(
            fits(&Kind::Car(None), false, &Thing::Car(None)),
            "a resource's: every car"
        );
        assert!(
            !fits(&Kind::Car(None), true, &Thing::Car(None)),
            "the server's: shared cars only"
        );
        assert!(fits(&Kind::Car(None), true, &Thing::Car(Some(4))));
        assert!(
            fits(&Kind::Car(Some(4)), true, &Thing::Car(Some(4)))
                && !fits(&Kind::Car(Some(4)), true, &Thing::Car(Some(5)))
        );
        assert!(
            fits(&Kind::Player(None), true, &Thing::Player(3))
                && !fits(&Kind::Player(Some(2)), true, &Thing::Player(3))
        );
        assert!(fits(&Kind::Model(0xab), true, &Thing::Object(0xab)));
        assert!(
            fits(
                &Kind::Model(0x12a9_c71e_f5a2_36f6 & MODEL_BITS),
                false,
                &Thing::Object(0x12a9_c71e_f5a2_36f6)
            ),
            "a FiveM number"
        );
        assert!(!fits(&Kind::Model(0xab), true, &Thing::Npc(0xab)));
        let z = Kind::Zone {
            at: [1., 2., 3.],
            radius: 2.,
        };
        assert!(
            fits(&z, true, &Thing::Zone([1., 2., 3.], 2.))
                && !fits(&z, true, &Thing::Zone([1., 2., 3.], 3.))
        );
        // A sphere is looked at from inside it too, and reached from its edge.
        let s = Seen {
            thing: Thing::Zone([0., 3., 1.], 2.),
            at: [0., 3., 1.],
            size: 2.,
        };
        let sit = Action {
            label: "Sit".into(),
            distance: 1.,
            kind: Kind::Zone {
                at: [0., 3., 1.],
                radius: 2.,
            },
        };
        assert!(
            pick(
                [0., -4., 1.5],
                [0., 1., 0.],
                [0., 0., 1.],
                &[s],
                [(Key::Server(1), &sit)].into_iter(),
                |_, _| true
            )
            .is_some()
        );
    }

    #[test]
    fn what_a_pick_says() {
        let s = |thing| Seen {
            thing,
            at: [1., 2., 3.],
            size: 1.,
        };
        assert_eq!(
            s(Thing::Npc(7)).what(),
            json!({"kind": "npc", "npc": 7, "x": 1.0, "y": 2.0, "z": 3.0})
        );
        assert_eq!(s(Thing::Car(Some(12))).what()["car"], json!(12));
        assert_eq!(s(Thing::Car(None)).what().get("car"), None, "a street car");
        assert_eq!(s(Thing::Player(3)).what()["player"], json!(3));
        assert_eq!(
            s(Thing::Object(0xab)).what()["model"],
            json!("00000000000000ab")
        );
        assert_eq!(
            s(Thing::Zone([1., 2., 3.], 1.)).what()["kind"],
            json!("zone")
        );
    }

    /// The list opens on what is looked at, follows the wheel, keeps the row
    /// chosen when it changes under it, picks once, and closes when nothing
    /// is looked at.
    #[test]
    fn the_list() {
        let mut menu = Menu::default();
        let on = person(1, [0.; 3]);
        let rows = |keys: &[u64]| -> Vec<(Key, String)> {
            keys.iter()
                .map(|k| (Key::Server(*k), format!("Row {k}")))
                .collect()
        };
        let found = |keys: &[u64]| Some((on.clone(), rows(keys)));
        assert!(
            menu.step(None, 0, false).is_empty(),
            "closed: nothing to do"
        );
        assert_eq!(
            menu.step(found(&[1, 2, 3]), 0, false),
            [Act::Open(
                vec!["Row 1".into(), "Row 2".into(), "Row 3".into()],
                0
            )]
        );
        assert!(
            menu.step(found(&[1, 2, 3]), 0, false).is_empty(),
            "the same: nothing"
        );
        assert_eq!(
            menu.step(found(&[1, 2, 3]), -1, false),
            [Act::Highlight(1)],
            "down"
        );
        assert_eq!(
            menu.step(found(&[1, 2, 3]), 1, false),
            [Act::Highlight(0)],
            "up"
        );
        assert_eq!(
            menu.step(found(&[1, 2, 3]), 1, false),
            [Act::Highlight(2)],
            "round"
        );
        // Row 1 goes: row 3 stays chosen.
        assert_eq!(
            menu.step(found(&[2, 3]), 0, false),
            [Act::Open(vec!["Row 2".into(), "Row 3".into()], 1)]
        );
        assert_eq!(
            menu.step(found(&[2, 3]), 0, true),
            [Act::Pick(Key::Server(3), on.clone()), Act::Close]
        );
        assert!(!menu.is_open());
        assert_eq!(
            menu.step(found(&[2, 3]), 0, false)[0],
            Act::Open(vec!["Row 2".into(), "Row 3".into()], 0)
        );
        assert_eq!(menu.step(None, 0, false), [Act::Close]);
        assert_eq!(
            menu.step(Some((on, Vec::new())), 0, false),
            Vec::<Act>::new(),
            "no rows: closed"
        );
    }

    #[test]
    fn the_list_is_always_shown_one_way() {
        assert_eq!(shown_by(true, true), Shown::Game, "the game's list where it opened");
        assert_eq!(shown_by(true, false), Shown::Game);
        assert_eq!(shown_by(false, true), Shown::Panel, "else the mod's own panel");
        assert_eq!(shown_by(false, false), Shown::Notice, "else a notice that stays");
        // The separate hint is for the game's list alone: the panel shows its
        // keys, the notice says them in its own words (a second notice may
        // wait behind the first, or push it out).
        assert!(Shown::Game.hint());
        assert!(!Shown::Panel.hint());
        assert!(!Shown::Notice.hint());
    }

    #[test]
    fn the_notice_says_the_row_and_where_it_is() {
        let rows = vec!["Buy".to_owned(), "Sell".to_owned()];
        assert_eq!(notice_line(&rows, 0), "Buy  1/2  (Tab: next, F or Enter: pick)");
        assert_eq!(notice_line(&rows, 1), "Sell  2/2  (Tab: next, F or Enter: pick)");
        assert_eq!(notice_line(&rows, 7), "Sell  2/2  (Tab: next, F or Enter: pick)", "past the end: the last");
        assert_eq!(notice_line(&[], 0), "", "no rows: nothing");
    }

    #[test]
    fn the_notice_is_said_again_before_it_fades() {
        let t = Instant::now();
        let said = ("Buy  1/2".to_owned(), t);
        assert!(notice_due(None, "Buy  1/2", t), "never said: now");
        assert!(!notice_due(Some(&said), "Buy  1/2", t), "just said: not again");
        assert!(!notice_due(Some(&said), "Buy  1/2", t + NOTICE_EVERY - Duration::from_millis(1)));
        assert!(notice_due(Some(&said), "Buy  1/2", t + NOTICE_EVERY), "about to fade: again");
        assert!(notice_due(Some(&said), "Sell  2/2", t), "another row: at once");
        assert!(NOTICE_EVERY < Duration::from_millis(u64::from(NOTICE_MS)), "said again before it fades");
    }

    /// F (the game's use key, as on "F  TALK"), Enter, a click or the pad's
    /// A picks, only while the list is open.
    #[test]
    fn f_enter_a_click_or_a_picks() {
        let none = PickKeys::default();
        let f = PickKeys { f: true, ..none };
        let enter = PickKeys { enter: true, ..none };
        let click = PickKeys { click: true, ..none };
        let pad = PickKeys { pad: true, ..none };
        for keys in [f, enter, click, pad] {
            assert!(picks(true, keys), "{keys:?}");
            assert!(!picks(false, keys), "closed: {keys:?} picks nothing");
        }
        assert!(!picks(true, none), "no key: no pick");
    }

    /// In game, 2026-12-19 22:25:06, the game's own list open on a server
    /// person: one press of F sent `target_selected` twice (the server
    /// heard both: more than its 250 ms apart). The press read up for a
    /// tick while still held, or seen again as another key (the pad's A,
    /// the game's accept) a few ticks on, picked again.
    #[test]
    fn one_press_picks_once() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let none = PickKeys::default();
        let f = PickKeys { f: true, ..none };
        let mut p = PickPress::default();
        assert_eq!(p.step(true, none, none, at(0)), None);
        assert_eq!(p.step(true, f, none, at(16)), Some("F"), "F goes down on the list");
        // The list closes with the pick and opens again (the target key
        // still held); F, still down, reads up for a tick, then down again.
        assert_eq!(p.step(true, f, none, at(33)), None, "held: no pick");
        assert_eq!(p.step(true, none, none, at(50)), None);
        assert_eq!(p.step(true, f, none, at(66)), None, "the same press");
        assert_eq!(p.step(true, f, none, at(500)), None, "still held");
        // The same press seen as the pad's A or the game's accept.
        let a = PickKeys { pad: true, ..none };
        assert_eq!(p.step(true, f, a, at(516)), None, "the pad's A with F down");
        assert_eq!(p.step(true, none, PickKeys { accept: true, ..none }, at(533)), None, "the accept as F goes up");
        // Let go long enough: the next press picks, once.
        let up = 533 + PICK_REARM.as_millis() as u64;
        assert_eq!(p.step(true, none, none, at(540)), None);
        assert_eq!(p.step(true, none, none, at(up + 7)), None);
        assert_eq!(p.step(true, f, none, at(up + 20)), Some("F"), "a second press");
        assert_eq!(p.step(true, none, none, at(up + 40)), None);
    }

    /// The game's own accept (the key it shows by the row, "Shift") picks
    /// too, once, and a press of it seen held and tapped is one.
    #[test]
    fn the_games_accept_picks_once() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let none = PickKeys::default();
        let acc = PickKeys { accept: true, ..none };
        let mut p = PickPress::default();
        assert_eq!(p.step(true, acc, acc, at(0)), Some("the list's accept"));
        assert_eq!(p.step(true, acc, none, at(16)), None);
        // F and Enter (and the pad's A) of the same tick: one pick.
        let mut p = PickPress::default();
        let both = PickKeys { f: true, enter: true, pad: true, ..none };
        assert_eq!(p.step(true, both, both, at(0)), Some("F"));
        assert_eq!(p.step(true, none, none, at(16)), None);
    }

    /// A key down before the list opens, or pressed while it is closed,
    /// picks nothing, then or when it opens.
    #[test]
    fn a_key_down_before_the_list_opens_picks_nothing() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let none = PickKeys::default();
        let f = PickKeys { f: true, ..none };
        let mut p = PickPress::default();
        assert_eq!(p.step(false, f, none, at(0)), None, "closed");
        assert_eq!(p.step(true, f, none, at(16)), None, "opens with F already down");
        assert_eq!(p.step(true, none, none, at(33)), None);
        assert_eq!(p.step(true, f, none, at(50)), Some("F"), "pressed on the open list");
    }

    /// In game: the list open on a server person with `interact = "Parler"`,
    /// F picked (`target_selected`) and also pressed the person's own prompt
    /// (`npc_interact`). The person's press is dropped while the list is
    /// open, and while F is still held from the pick, and a moment after.
    #[test]
    fn f_on_the_list_never_also_presses_a_persons_prompt() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut g = FGate::default();
        g.see(false, false, at(0));
        assert!(!g.keeps_use(false, at(0)), "no list, no F: the person's prompt is the game's");
        g.see(true, false, at(10));
        assert!(g.keeps_use(true, at(20)), "the list is open: F is the list's");
        // F goes down on the list: the pick closes it this same tick.
        g.see(true, true, at(30));
        assert!(g.keeps_use(false, at(40)), "closed by the pick, F still down");
        g.see(false, true, at(200));
        assert!(g.keeps_use(false, at(200)), "still held");
        g.see(false, false, at(250));
        assert!(g.keeps_use(false, at(250 + F_AFTER.as_millis() as u64 - 1)), "just let go: the game's press may come late");
        g.see(false, false, at(250 + F_AFTER.as_millis() as u64));
        assert!(!g.keeps_use(false, at(250 + F_AFTER.as_millis() as u64)), "F let go long enough: the game's again");
        // F pressed with no list: the person's prompt works.
        g.see(false, true, at(2000));
        assert!(!g.keeps_use(false, at(2000)));
        g.see(false, false, at(2100));
        assert!(!g.keeps_use(false, at(2100)));
    }

    #[test]
    fn f_held_while_the_list_opens_is_the_lists() {
        let t0 = Instant::now();
        let mut g = FGate::default();
        g.see(false, true, t0);
        assert!(!g.keeps_use(false, t0));
        g.see(true, true, t0 + Duration::from_millis(50));
        g.see(false, true, t0 + Duration::from_millis(100));
        assert!(g.keeps_use(false, t0 + Duration::from_millis(100)), "the list was open while F was down");
        // A reset (no actions left) frees it.
        g = FGate::default();
        assert!(!g.keeps_use(false, t0));
    }

    /// While the list is open (or F is still down from a pick), the game's
    /// own F actions (use, getting into a car) are kept from it; otherwise F
    /// is the game's.
    #[test]
    fn f_is_kept_from_the_game_while_it_picks() {
        let shut = kept(false, false);
        assert_eq!(shut, KEPT, "closed, F up: only what targeting always keeps");
        for (open, f_down) in [(true, false), (true, true), (false, true)] {
            let k = kept(open, f_down);
            for name in KEPT.iter().chain(KEPT_FOR_F) {
                assert!(k.contains(name), "{name} when open={open} f_down={f_down}");
            }
        }
        assert!(KEPT_FOR_F.contains(&"enter"));
        // The use button is the one the game's prompts are put on.
        assert_eq!(
            crate::control_actions::action(KEPT_FOR_F[0]),
            Some(crate::game_prompt::USE)
        );
        for name in KEPT.iter().chain(KEPT_FOR_F) {
            assert!(crate::control_actions::action(name).is_some(), "{name}");
        }
    }
}
