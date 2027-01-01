//! Map objects a server resource places and removes (`prop.place`, `prop.set`, `prop.remove`,
//! `prop.clear`).
//!
//! Built on the client's `map_objects` placer (#644 / #668 / #681): every entry belongs
//! to the resource load that placed it, is checked on the server (model hash or named
//! model declared by that resource, finite coordinates/rotation/distance, per-resource
//! and server-wide caps), replicates to connected games that offered
//! [`larp_net::world::SCRIPT_PROPS`] (plus late-joiners and zone changes), and is
//! removed automatically when the resource stops, restarts, or fails to start.
//!
//! A prop may carry the game's own interaction with a script's words (`interact`, the item's
//! `"i"`; a game from before it passes the field over). Each game puts it on its own copy; a
//! press comes back as the game's event [`PRESS`] `(id)`, checked here (the zone, the distance
//! from the place the server put the prop, how often) before the owning resource hears
//! `prop_interact` with the prop's `data`, which never leaves the server.
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

use larp_net::server::{Handle, MapViewer};
use mlua::{Table, Value};
use serde_json::json;
use sixm_script::{Json, Vm};

pub(super) const EVENT: &str = "sixm:props1";
pub(super) const PER_RESOURCE: usize = 512;
pub(super) const ALL: usize = 2048;

const DEFAULT_DISTANCE: f64 = 150.0;
const REACH: f64 = 100_000.0;
const SNAPSHOT_CHUNK: usize = 256;
const DEL_CHUNK: usize = 256;

/// What a game sends when its player presses the interaction on a prop; scripts never hear
/// it as such.
pub(super) const PRESS: &str = "sixm:prop";
/// Most bytes of an interaction's words, as on a person.
pub(super) const MOST_WORDS: usize = 60;
/// Furthest a player's last place may be from a prop they press (m): the game shows the
/// interaction close by, and a state is a moment old.
pub(super) const PRESS_REACH: f32 = 4.0;
/// How often one player's presses are heard.
pub(super) const PRESS_EVERY: Duration = Duration::from_millis(250);
/// Most `prop.set` one resource may ask for in [`SET_WINDOW`].
pub(super) const SET_RATE: usize = 100;
const SET_WINDOW: Duration = Duration::from_secs(1);

/// The words of an interaction: 1 to [`MOST_WORDS`] bytes, not only blanks.
pub(super) fn check_words(w: &str) -> Result<(), String> {
    if w.len() > MOST_WORDS || w.trim().is_empty() {
        return Err(format!("interact is up to {MOST_WORDS} bytes of words"));
    }
    Ok(())
}

/// Why a press is not heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refused {
    NoSuchProp,
    NoInteraction,
    OtherZone,
    TooFar,
    TooOften,
}

/// A press the scripts hear: the resource that placed the prop and its data.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Pressed {
    pub owner: u64,
    pub resource: String,
    pub data: Json,
}

/// What `prop.set` changes: each field given replaces the one there.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Change {
    /// `Some(None)`: the interaction taken away.
    pub interact: Option<Option<String>>,
    pub data: Option<Json>,
    /// NextM: where it goes, each axis by itself; the games move the object they have.
    pub pos: [Option<f64>; 3],
    pub rotation: [Option<f64>; 3],
    /// NextM: `Some(None)`: every zone.
    pub zone: Option<Option<u32>>,
}

fn clean_zero(v: f32) -> f32 {
    if v == 0.0 { 0.0 } else { v }
}

/// Validates `raw` as either one of the calling resource's `#668` named models
/// (`picks`) or a nonzero `"0x" + 16 hex digit` stock model hash, matching `maps.rs`.
/// Returns `(model_hash, from_named_model)`.
pub(super) fn resolve_model(
    raw: &str,
    picks: &BTreeMap<String, u64>,
) -> Result<(u64, bool), &'static str> {
    if let Some(&key) = picks.get(raw)
        && key != 0
    {
        return Ok((key, true));
    }
    let hash = raw
        .strip_prefix("0x")
        .filter(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|s| u64::from_str_radix(s, 16).ok());
    match hash {
        Some(h) if h != 0 && (h >> 48) != 0x5a5a => Ok((h, false)),
        Some(h) if h != 0 => Err(
            "keyed custom models must be passed by name from this resource, not as a raw 0x5a5a hash",
        ),
        _ => Err(
            "model must be a nonzero 0x + 16 hex digit string, or a model name of this resource",
        ),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PropSpec {
    pub model: u64,
    pub pos: [f32; 3],
    pub rotation: [f32; 3],
    pub solid: bool,
    pub frozen: bool,
    pub distance: f32,
    pub zone: Option<u32>,
    /// The words of the game's interaction on it; none, no interaction.
    pub interact: Option<String>,
}

impl PropSpec {
    pub(super) fn new(
        model: u64,
        pos: [f64; 3],
        rotation: [f64; 3],
        solid: bool,
        frozen: bool,
        distance: f64,
        zone: Option<u32>,
    ) -> Result<Self, &'static str> {
        if model == 0 {
            return Err(
                "model must be a nonzero 0x + 16 hex digit string, or a model name of this resource",
            );
        }
        if !pos.iter().all(|v| v.is_finite() && v.abs() <= REACH) {
            return Err("pos components must be within +/-100000 m");
        }
        if !rotation.iter().all(|v| v.is_finite() && v.abs() <= 360.0) {
            return Err("rotation must be within +/-360 degrees");
        }
        if !distance.is_finite() || !(1.0..=1000.0).contains(&distance) {
            return Err("distance must be 1..1000 m");
        }
        Ok(Self {
            model,
            pos: pos.map(|v| clean_zero(v as f32)),
            rotation: rotation.map(|v| clean_zero(v as f32)),
            solid,
            frozen,
            distance: clean_zero(distance as f32),
            zone,
            interact: None,
        })
    }

    fn visible_in(&self, zone: u32) -> bool {
        self.zone.is_none_or(|z| z == zone)
    }
}

#[derive(Clone, Debug)]
struct Entry {
    id: u64,
    owner: u64,
    resource: String,
    named: bool,
    spec: PropSpec,
    /// The script's own, handed back with each press; never sent to a game.
    data: Json,
}

impl Entry {
    fn visible_to(&self, zone: u32, bits: u32) -> bool {
        let named_bits = larp_net::world::BIG_BUNDLES | larp_net::world::KEYED_MODELS;
        self.spec.visible_in(zone) && (!self.named || (bits & named_bits) == named_bits)
    }

    fn to_wire(&self) -> Json {
        let mut o = json!({
            "id": self.id,
            "r": self.resource,
            "m": format!("0x{:016x}", self.spec.model),
            "p": self.spec.pos,
            "rot": self.spec.rotation,
            "s": self.spec.solid,
            "f": self.spec.frozen,
            "d": self.spec.distance,
        });
        if let Some(w) = &self.spec.interact {
            o["i"] = Json::from(w.as_str());
        }
        o
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ViewerState {
    session: u64,
    /// `Some(zone)` once synced for that zone; `None` when a send failed mid-session
    /// so the next tick forces a full reset snapshot (even if the new zone is empty).
    zone: Option<u32>,
}

pub(super) struct Props {
    next_id: u64,
    entries: BTreeMap<u64, Entry>,
    /// IDs that have already been sent to at least one client, so removing them must
    /// emit a `del` delta. Removing an entry that was never flushed (e.g. from a
    /// failed resource start) sends nothing.
    flushed: BTreeSet<u64>,
    pending_sets: BTreeSet<u64>,
    pending_dels: BTreeMap<u64, (Option<u32>, bool)>,
    viewers: HashMap<u32, ViewerState>,
    /// When each player's last heard press was.
    pressed: HashMap<u32, Instant>,
    /// Each resource load's recent `prop.set` calls.
    sets: HashMap<u64, VecDeque<Instant>>,
}

impl Default for Props {
    fn default() -> Self {
        Self {
            next_id: 1,
            entries: BTreeMap::new(),
            flushed: BTreeSet::new(),
            pending_sets: BTreeSet::new(),
            pending_dels: BTreeMap::new(),
            viewers: HashMap::new(),
            pressed: HashMap::new(),
            sets: HashMap::new(),
        }
    }
}

impl Props {
    pub(super) fn place(
        &mut self,
        owner: u64,
        resource: &str,
        named: bool,
        spec: PropSpec,
    ) -> Result<u64, String> {
        self.place_with(owner, resource, named, spec, Json::Null)
    }

    pub(super) fn place_with(
        &mut self,
        owner: u64,
        resource: &str,
        named: bool,
        spec: PropSpec,
        data: Json,
    ) -> Result<u64, String> {
        if let Some(w) = &spec.interact {
            check_words(w)?;
        }
        let mine = self.entries.values().filter(|e| e.owner == owner).count();
        if mine >= PER_RESOURCE {
            return Err(format!("at most {PER_RESOURCE} props per resource"));
        }
        // Exclude any superseded load of the same resource during `restart` so a
        // resource near the global ceiling can reload cleanly before the old copy stops.
        let active_total = self
            .entries
            .values()
            .filter(|e| e.resource != resource || e.owner == owner)
            .count();
        if active_total >= ALL {
            return Err(format!("at most {ALL} server props across all resources"));
        }
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| "prop id space exhausted".to_owned())?;
        self.entries.insert(
            id,
            Entry {
                id,
                owner,
                resource: resource.to_owned(),
                named,
                spec,
                data,
            },
        );
        self.pending_sets.insert(id);
        Ok(id)
    }

    /// Changes prop `id`'s interaction or data. `Ok(false)` for no such prop; an error for
    /// another resource's prop, bad words, or more than [`SET_RATE`] changes a second.
    pub(super) fn set(
        &mut self,
        owner: u64,
        id: u64,
        change: Change,
        now: Instant,
    ) -> Result<bool, String> {
        let Some(e) = self.entries.get(&id) else {
            return Ok(false);
        };
        if e.owner != owner {
            return Err("another resource owns this prop".into());
        }
        if let Some(Some(w)) = &change.interact {
            check_words(w)?;
        }
        let recent = self.sets.entry(owner).or_default();
        while recent
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= SET_WINDOW)
        {
            recent.pop_front();
        }
        if recent.len() >= SET_RATE {
            return Err(format!("at most {SET_RATE} props changed a second"));
        }
        recent.push_back(now);
        let had = self.entries[&id].spec.clone();
        let axis = |had: [f32; 3], new: [Option<f64>; 3]| std::array::from_fn(|i| new[i].unwrap_or(f64::from(had[i])));
        let zone = change.zone.unwrap_or(had.zone);
        let mut moved = PropSpec::new(had.model, axis(had.pos, change.pos), axis(had.rotation, change.rotation),
            had.solid, had.frozen, f64::from(had.distance), zone)?;
        moved.interact = had.interact.clone();
        if moved != had {
            // Those of its old zone let it go; the ones who see it now are told below.
            if zone != had.zone && self.flushed.contains(&id) {
                let named = self.entries[&id].named;
                self.note_gone(id, had.zone, named);
            }
            self.entries.get_mut(&id).expect("looked up above").spec = moved;
            self.pending_sets.insert(id);
        }
        let e = self.entries.get_mut(&id).expect("looked up above");
        if let Some(w) = change.interact
            && w != e.spec.interact
        {
            e.spec.interact = w;
            // Sent again as a `set`: a game keeps its object (the place is the same) and
            // changes only the interaction.
            self.pending_sets.insert(id);
        }
        if let Some(d) = change.data {
            e.data = d;
        }
        Ok(true)
    }

    /// The games of `zone` are told that `id` is gone; of every zone, if another still is to be.
    fn note_gone(&mut self, id: u64, zone: Option<u32>, named: bool) {
        self.pending_dels.entry(id)
            .and_modify(|(z, n)| { if *z != zone { *z = None; } *n &= named; })
            .or_insert((zone, named));
    }

    /// Player `player`, in `zone` and last at `at`, pressed the interaction on prop `id`:
    /// who hears it, if anyone. The distance is from the place the server put the prop.
    pub(super) fn press(
        &mut self,
        player: u32,
        id: u64,
        zone: u32,
        at: Option<[f32; 3]>,
        now: Instant,
    ) -> Result<Pressed, Refused> {
        let e = self.entries.get(&id).ok_or(Refused::NoSuchProp)?;
        if e.spec.interact.is_none() {
            return Err(Refused::NoInteraction);
        }
        if !e.spec.visible_in(zone) {
            return Err(Refused::OtherZone);
        }
        let near = at.is_some_and(|a| {
            let d: f32 = a
                .iter()
                .zip(&e.spec.pos)
                .map(|(a, b)| (a - b) * (a - b))
                .sum();
            d <= PRESS_REACH * PRESS_REACH
        });
        if !near {
            return Err(Refused::TooFar);
        }
        // Only the timers still running are kept: a player who left leaves nothing behind.
        self.pressed
            .retain(|_, t| now.saturating_duration_since(*t) < PRESS_EVERY);
        if self.pressed.contains_key(&player) {
            return Err(Refused::TooOften);
        }
        self.pressed.insert(player, now);
        Ok(Pressed {
            owner: e.owner,
            resource: e.resource.clone(),
            data: e.data.clone(),
        })
    }

    pub(super) fn remove(&mut self, owner: u64, id: u64) -> Result<bool, &'static str> {
        let Some(existing) = self.entries.get(&id) else {
            return Ok(false);
        };
        if existing.owner != owner {
            return Err("another resource owns this prop");
        }
        let zone = existing.spec.zone;
        let named = existing.named;
        self.entries.remove(&id);
        self.pending_sets.remove(&id);
        if self.flushed.remove(&id) {
            self.note_gone(id, zone, named);
        }
        Ok(true)
    }

    pub(super) fn remove_all(&mut self, owner: u64) -> bool {
        let gone: Vec<(u64, Option<u32>, bool)> = self
            .entries
            .iter()
            .filter(|(_, e)| e.owner == owner)
            .map(|(&id, e)| (id, e.spec.zone, e.named))
            .collect();
        if gone.is_empty() {
            return false;
        }
        for (id, zone, named) in gone {
            self.entries.remove(&id);
            self.pending_sets.remove(&id);
            if self.flushed.remove(&id) {
                self.note_gone(id, zone, named);
            }
        }
        true
    }

    pub(super) fn stopped(&mut self, owner: u64) {
        self.remove_all(owner);
        self.sets.remove(&owner);
    }

    /// Whether adds or removals wait to be sent.
    pub(super) fn pending(&self) -> bool {
        !self.pending_sets.is_empty() || !self.pending_dels.is_empty()
    }

    /// Replicates pending adds/removals to synced players and sends full chunked
    /// snapshots to late-joiners, reconnects, and players who changed zone.
    pub(super) fn sync(&mut self, h: &Handle) {
        let live = h.map_viewers();
        self.sync_with(&live, |viewer, payload| emit_to(h, viewer, payload));
    }

    fn sync_with(
        &mut self,
        live: &[MapViewer],
        mut send: impl FnMut(MapViewer, Json) -> bool,
    ) {
        let live_ids: BTreeSet<u32> = live.iter().map(|v| v.id).collect();
        self.viewers.retain(|id, _| live_ids.contains(id));

        let pending_sets: Vec<u64> = std::mem::take(&mut self.pending_sets)
            .into_iter()
            .filter(|id| self.entries.contains_key(id))
            .collect();
        let pending_dels = std::mem::take(&mut self.pending_dels);

        let mut sent_ids: Vec<u64> = Vec::new();
        for viewer in live {
            if viewer.bits & larp_net::world::SCRIPT_PROPS == 0 {
                continue;
            }
            let now_state = ViewerState {
                session: viewer.session,
                zone: Some(viewer.zone),
            };
            let prev = self.viewers.get(&viewer.id).copied();
            if prev != Some(now_state) {
                let same_session = prev.is_some_and(|p| p.session == viewer.session);
                let visible: Vec<&Entry> = self
                    .entries
                    .values()
                    .filter(|e| e.visible_to(viewer.zone, viewer.bits))
                    .collect();
                if visible.is_empty() {
                    if same_session {
                        if send(
                            *viewer,
                            json!({ "op": "snap", "reset": true, "done": true, "items": [] }),
                        ) {
                            self.viewers.insert(viewer.id, now_state);
                        } else {
                            // Keep session recorded with `zone: None` so the next tick still
                            // sends an empty reset snapshot if this session stays in an empty zone.
                            self.viewers.insert(
                                viewer.id,
                                ViewerState {
                                    session: viewer.session,
                                    zone: None,
                                },
                            );
                        }
                    } else {
                        self.viewers.insert(viewer.id, now_state);
                    }
                    continue;
                }
                let total_chunks = visible.len().div_ceil(SNAPSHOT_CHUNK);
                let mut all_ok = true;
                let mut emitted_any = false;
                for (i, chunk) in visible.chunks(SNAPSHOT_CHUNK).enumerate() {
                    let items: Vec<Json> = chunk.iter().map(|e| e.to_wire()).collect();
                    if !send(
                        *viewer,
                        json!({
                            "op": "snap",
                            "reset": i == 0,
                            "done": i + 1 == total_chunks,
                            "items": items,
                        }),
                    ) {
                        all_ok = false;
                        break;
                    }
                    emitted_any = true;
                    for e in chunk {
                        sent_ids.push(e.id);
                    }
                }
                if all_ok {
                    self.viewers.insert(viewer.id, now_state);
                } else if same_session || emitted_any {
                    // Client may hold a partial `server_snap` or previous-zone props on this
                    // session: force a full reset snapshot (even if empty) on the next tick.
                    self.viewers.insert(
                        viewer.id,
                        ViewerState {
                            session: viewer.session,
                            zone: None,
                        },
                    );
                } else {
                    self.viewers.remove(&viewer.id);
                }
                continue;
            }

            let mut viewer_ok = true;
            if !pending_dels.is_empty() {
                let dels: Vec<u64> = pending_dels
                    .iter()
                    .filter(|(_, (zone, named))| {
                        let named_bits = larp_net::world::BIG_BUNDLES | larp_net::world::KEYED_MODELS;
                        zone.is_none_or(|z| z == viewer.zone)
                            && (!named || (viewer.bits & named_bits) == named_bits)
                    })
                    .map(|(&id, _)| id)
                    .collect();
                for chunk in dels.chunks(DEL_CHUNK) {
                    if !send(*viewer, json!({ "op": "del", "ids": chunk })) {
                        viewer_ok = false;
                        break;
                    }
                }
            }
            if viewer_ok && !pending_sets.is_empty() {
                let sets: Vec<&Entry> = pending_sets
                    .iter()
                    .filter_map(|id| self.entries.get(id))
                    .filter(|e| e.visible_to(viewer.zone, viewer.bits))
                    .collect();
                for chunk in sets.chunks(SNAPSHOT_CHUNK) {
                    let items: Vec<Json> = chunk.iter().map(|e| e.to_wire()).collect();
                    if !send(*viewer, json!({ "op": "set", "items": items })) {
                        viewer_ok = false;
                        break;
                    }
                    for e in chunk {
                        sent_ids.push(e.id);
                    }
                }
            }
            if !viewer_ok {
                self.viewers.insert(
                    viewer.id,
                    ViewerState {
                        session: viewer.session,
                        zone: None,
                    },
                );
            }
        }
        for id in sent_ids {
            self.flushed.insert(id);
        }
    }
}

fn emit_to(h: &Handle, viewer: MapViewer, payload: Json) -> bool {
    h.emit_to_viewer(viewer, larp_net::world::SCRIPT_PROPS, EVENT, vec![payload])
}

fn table_number(t: &Table, caller: &str, key: &str, default: Option<f64>) -> mlua::Result<f64> {
    match t.get::<Value>(key)? {
        Value::Integer(n) => Ok(n as f64),
        Value::Number(n) => Ok(n),
        Value::Nil => {
            default.ok_or_else(|| mlua::Error::runtime(format!("{caller}: {key} is missing")))
        }
        _ => Err(mlua::Error::runtime(format!("{caller}: {key} is a number"))),
    }
}

fn table_opt_number(t: &Table, caller: &str, key: &str) -> mlua::Result<Option<f64>> {
    match t.get::<Value>(key)? {
        Value::Integer(n) => Ok(Some(n as f64)),
        Value::Number(n) => Ok(Some(n)),
        Value::Nil => Ok(None),
        _ => Err(mlua::Error::runtime(format!("{caller}: {key} is a number"))),
    }
}

fn table_bool(t: &Table, caller: &str, key: &str, default: bool) -> mlua::Result<bool> {
    match t.get::<Value>(key)? {
        Value::Boolean(b) => Ok(b),
        Value::Nil => Ok(default),
        _ => Err(mlua::Error::runtime(format!(
            "{caller}: {key} is a boolean"
        ))),
    }
}

fn whole_u64(v: &Value) -> Option<u64> {
    match *v {
        Value::Integer(n) if n >= 0 => Some(n as u64),
        Value::Number(n)
            if n.is_finite() && n >= 0.0 && n.fract() == 0.0 && n <= (1u64 << 53) as f64 =>
        {
            Some(n as u64)
        }
        _ => None,
    }
}

fn table_opt_zone(t: &Table, caller: &str) -> mlua::Result<Option<u32>> {
    let val = t.get::<Value>("zone")?;
    if val.is_nil() {
        return Ok(None);
    }
    whole_u64(&val)
        .and_then(|z| u32::try_from(z).ok())
        .map(Some)
        .ok_or_else(|| {
            mlua::Error::runtime(format!("{caller}: zone is a non-negative whole number"))
        })
}

/// `interact` as a script gives it: words, `false` for none (`prop.set` only), or nil (not
/// given). `Some(None)` takes the interaction away.
fn table_words(t: &Table, caller: &str, removable: bool) -> mlua::Result<Option<Option<String>>> {
    match t.get::<Value>("interact")? {
        Value::Nil => Ok(None),
        Value::Boolean(false) if removable => Ok(Some(None)),
        Value::String(s) => {
            let w = s
                .to_str()
                .map_err(|_| mlua::Error::runtime(format!("{caller}: interact is UTF-8 text")))?
                .to_owned();
            check_words(&w).map_err(|e| mlua::Error::runtime(format!("{caller}: {e}")))?;
            Ok(Some(Some(w)))
        }
        _ => Err(mlua::Error::runtime(format!(
            "{caller}: interact is up to {MOST_WORDS} bytes of words{}",
            if removable { ", or false for none" } else { "" }
        ))),
    }
}

/// `data` as a script gives it, kept on the server; nil when not given.
fn table_data(lua: &mlua::Lua, t: &Table, caller: &str) -> mlua::Result<Option<Json>> {
    match t.get::<Value>("data")? {
        Value::Nil => Ok(None),
        v => Ok(Some(
            sixm_script::to_json(lua, mlua::Variadic::from_iter([v]))
                .map_err(|e| mlua::Error::runtime(format!("{caller}: data: {e}")))?
                .pop()
                .unwrap_or_default(),
        )),
    }
}

/// Exposes `prop.place(spec)`, `prop.set(id, change)`, `prop.remove(id)`, and `prop.clear()`
/// to a server resource VM.
pub(super) fn bind(
    vm: &Vm,
    props: Rc<RefCell<Props>>,
    owner: u64,
    picks: BTreeMap<String, u64>,
) -> Result<(), String> {
    let resource = vm.name().to_owned();
    let p = props.clone();
    vm.function("prop", "place", move |lua, t: Table| {
        let c = "prop.place";
        let raw_model = match t.get::<Value>("model")? {
            Value::String(s) => s
                .to_str()
                .map_err(|_| mlua::Error::runtime(format!("{c}: model is UTF-8 text")))?
                .to_owned(),
            Value::Nil => return Err(mlua::Error::runtime(format!("{c}: model is missing"))),
            _ => {
                return Err(mlua::Error::runtime(format!(
                    "{c}: model must be a nonzero 0x + 16 hex digit string, or a model name of this resource"
                )));
            }
        };
        let (model, named) = resolve_model(&raw_model, &picks)
            .map_err(|e| mlua::Error::runtime(format!("{c}: {e}")))?;
        let pos = [
            table_number(&t, c, "x", None)?,
            table_number(&t, c, "y", None)?,
            table_number(&t, c, "z", None)?,
        ];
        let rx = table_number(&t, c, "rx", Some(0.0))?;
        let ry = table_number(&t, c, "ry", Some(0.0))?;
        let rz_opt = table_opt_number(&t, c, "rz")?;
        let heading_opt = table_opt_number(&t, c, "heading")?;
        let rz = match (rz_opt, heading_opt) {
            (Some(_), Some(_)) => {
                return Err(mlua::Error::runtime(format!(
                    "{c}: pass either rz or heading, not both"
                )));
            }
            (Some(v), None) | (None, Some(v)) => v,
            (None, None) => 0.0,
        };
        let solid = table_bool(&t, c, "solid", true)?;
        let frozen = table_bool(&t, c, "frozen", true)?;
        let distance = table_number(&t, c, "distance", Some(DEFAULT_DISTANCE))?;
        let zone = table_opt_zone(&t, c)?;
        let mut spec = PropSpec::new(model, pos, [rx, ry, rz], solid, frozen, distance, zone)
            .map_err(|e| mlua::Error::runtime(format!("{c}: {e}")))?;
        spec.interact = table_words(&t, c, false)?.flatten();
        let data = table_data(lua, &t, c)?.unwrap_or(Json::Null);
        let id = p
            .borrow_mut()
            .place_with(owner, &resource, named, spec, data)
            .map_err(|e| mlua::Error::runtime(format!("{c}: {e}")))?;
        Ok(id as i64)
    })?;

    let p_set = props.clone();
    vm.function("prop", "set", move |lua, (id, t): (Value, Table)| {
        let c = "prop.set";
        let Some(num) = whole_u64(&id).filter(|&n| n > 0) else {
            return Err(mlua::Error::runtime(format!(
                "{c}: id is a positive whole number"
            )));
        };
        let (rz, heading) = (table_opt_number(&t, c, "rz")?, table_opt_number(&t, c, "heading")?);
        if rz.is_some() && heading.is_some() {
            return Err(mlua::Error::runtime(format!("{c}: pass either rz or heading, not both")));
        }
        let change = Change {
            interact: table_words(&t, c, true)?,
            data: table_data(lua, &t, c)?,
            pos: [table_opt_number(&t, c, "x")?, table_opt_number(&t, c, "y")?, table_opt_number(&t, c, "z")?],
            rotation: [table_opt_number(&t, c, "rx")?, table_opt_number(&t, c, "ry")?, rz.or(heading)],
            zone: if matches!(t.get::<Value>("zone")?, Value::Boolean(false)) { Some(None) } else { table_opt_zone(&t, c)?.map(Some) },
        };
        p_set
            .borrow_mut()
            .set(owner, num, change, Instant::now())
            .map_err(|e| mlua::Error::runtime(format!("{c}: {e}")))
    })?;

    // NextM: what any resource may know of a prop, by its number.
    let row = |lua: &mlua::Lua, e: &Entry| -> mlua::Result<Table> {
        let (t, s) = (lua.create_table()?, &e.spec);
        t.raw_set("id", e.id as i64)?;
        t.raw_set("resource", e.resource.as_str())?;
        t.raw_set("model", format!("0x{:016x}", s.model))?;
        for (k, v) in ["x", "y", "z"].into_iter().zip(s.pos).chain(["rx", "ry", "rz"].into_iter().zip(s.rotation)) { t.raw_set(k, v)?; }
        t.raw_set("solid", s.solid)?;
        t.raw_set("frozen", s.frozen)?;
        t.raw_set("distance", s.distance)?;
        t.raw_set("zone", s.zone)?;
        t.raw_set("interact", s.interact.as_deref())?;
        Ok(t)
    };
    let p_get = props.clone();
    vm.function("prop", "get", move |lua, id: Value| {
        let p = p_get.borrow();
        whole_u64(&id).and_then(|id| p.entries.get(&id)).map(|e| row(lua, e)).transpose()
    })?;
    let p_list = props.clone();
    vm.function("prop", "list", move |lua, zone: Option<u32>| {
        let p = p_list.borrow();
        let out = lua.create_table()?;
        for e in p.entries.values().filter(|e| zone.is_none_or(|z| e.spec.visible_in(z))) { out.raw_push(row(lua, e)?)?; }
        Ok(out)
    })?;

    let p_rem = props.clone();
    vm.function("prop", "remove", move |_, id: Value| {
        let Some(num) = whole_u64(&id).filter(|&n| n > 0) else {
            return Err(mlua::Error::runtime(
                "prop.remove: id is a positive whole number (use prop.clear() to remove all of this resource's props)",
            ));
        };
        p_rem
            .borrow_mut()
            .remove(owner, num)
            .map_err(|e| mlua::Error::runtime(format!("prop.remove: {e}")))
    })?;

    vm.function("prop", "clear", move |_, ()| {
        Ok(props.borrow_mut().remove_all(owner))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(model: u64, zone: Option<u32>) -> PropSpec {
        PropSpec::new(
            model,
            [10.0, 20.0, 30.0],
            [0.0, 0.0, 90.0],
            true,
            true,
            150.0,
            zone,
        )
        .unwrap()
    }

    #[test]
    fn resolves_hex_and_named_models_strictly() {
        let picks = BTreeMap::from([("road_cone".to_owned(), 0x5a5a_0000_0000_00b2u64)]);
        assert_eq!(resolve_model("road_cone", &picks), Ok((0x5a5a_0000_0000_00b2, true)));
        assert_eq!(
            resolve_model("0x0123456789ABCDEF", &picks),
            Ok((0x0123_4567_89ab_cdef, false))
        );
        assert!(resolve_model("0x5a5a0000000000b2", &picks).is_err());
        assert!(resolve_model("0x0000000000000000", &picks).is_err());
        assert!(resolve_model("0123456789abcdef", &picks).is_err());
        assert!(resolve_model("unknown_cone", &picks).is_err());
        assert!(resolve_model("0x1234", &picks).is_err());
    }

    #[test]
    fn spec_bounds_and_ownership_and_caps() {
        assert!(
            PropSpec::new(1, [100_001.0, 0.0, 0.0], [0.0; 3], true, true, 150.0, None).is_err()
        );
        assert!(PropSpec::new(1, [f64::NAN, 0.0, 0.0], [0.0; 3], true, true, 150.0, None).is_err());
        assert!(PropSpec::new(1, [0.0; 3], [0.0, 0.0, 361.0], true, true, 150.0, None).is_err());
        assert!(PropSpec::new(1, [0.0; 3], [0.0; 3], true, true, 0.5, None).is_err());
        assert!(PropSpec::new(1, [0.0; 3], [0.0; 3], true, true, 1001.0, None).is_err());

        let mut p = Props::default();
        let mut ids = Vec::new();
        for _ in 0..PER_RESOURCE {
            ids.push(p.place(1, "res_a", false, sample(0x11, None)).unwrap());
        }
        assert!(
            p.place(1, "res_a", false, sample(0x11, None))
                .unwrap_err()
                .contains("per resource")
        );
        // Another resource cannot delete res_a's prop.
        assert_eq!(p.remove(2, ids[0]), Err("another resource owns this prop"));
        assert_eq!(p.remove(1, ids[0]), Ok(true));
        assert_eq!(p.remove(1, ids[0]), Ok(false));
        // Restarting res_a with a new owner id gets a fresh per-resource budget.
        let new_id = p.place(2, "res_a", false, sample(0x22, None)).unwrap();
        assert_ne!(new_id, ids[0]);
        p.stopped(1);
        assert_eq!(p.entries.len(), 1);
        assert!(p.entries.contains_key(&new_id));
    }

    /// NextM: a prop moves under its number, and one that changes zone is taken from
    /// those who no longer see it, before the others hear of it.
    #[test]
    fn a_moved_prop_keeps_its_number_and_leaves_its_old_zone() {
        let mut p = Props::default();
        let id = p.place(1, "res", false, sample(0x11, Some(0))).unwrap();
        let viewer = |id: u32, zone: u32| MapViewer { id, session: u64::from(id), zone, bits: larp_net::world::SCRIPT_PROPS, view: 0, pos: None, driving: false, walking: false };
        let live = [viewer(1, 0), viewer(2, 5)];
        let step = |p: &mut Props| {
            let mut said = Vec::new();
            p.sync_with(&live, |v, j| { said.push((v.id, j["op"].as_str().unwrap().to_owned(), j)); true });
            said
        };
        assert_eq!(step(&mut p).iter().map(|s| (s.0, s.1.as_str())).collect::<Vec<_>>(), [(1, "snap")]);
        let now = Instant::now();
        let go = |x| Change { pos: [Some(x), None, None], ..Change::default() };
        assert_eq!(p.set(1, id, go(50.), now), Ok(true));
        let said = step(&mut p);
        assert_eq!((said.len(), said[0].0, said[0].1.as_str()), (1, 1, "set"));
        assert_eq!((&said[0].2["items"][0]["id"], &said[0].2["items"][0]["p"]), (&json!(id), &json!([50.0, 20.0, 30.0])));
        assert_eq!(p.set(1, id, go(50.), now), Ok(true));
        assert!(!p.pending(), "nothing changed, nothing said");
        assert!(p.set(1, id, go(f64::NAN), now).is_err() && p.set(2, id, go(1.), now).is_err());
        assert_eq!(p.entries[&id].spec.pos, [50.0, 20.0, 30.0]);
        // To another zone, and on to a third before anyone was told.
        p.set(1, id, Change { zone: Some(Some(5)), ..Change::default() }, now).unwrap();
        assert_eq!(step(&mut p).iter().map(|s| (s.0, s.1.as_str())).collect::<Vec<_>>(), [(1, "del"), (2, "set")]);
        p.set(1, id, Change { zone: Some(Some(0)), ..Change::default() }, now).unwrap();
        p.set(1, id, Change { zone: Some(Some(9)), ..Change::default() }, now).unwrap();
        assert!(step(&mut p).iter().any(|s| s.0 == 2 && s.1 == "del"));
        // Moved to a zone and removed at once: the old one still hears it.
        let other = p.place(1, "res", false, sample(0x11, Some(5))).unwrap();
        step(&mut p);
        p.set(1, other, Change { zone: Some(Some(0)), ..Change::default() }, now).unwrap();
        p.remove(1, other).unwrap();
        assert!(step(&mut p).iter().any(|s| s.0 == 2 && s.1 == "del"));
    }

    fn with_words(words: &str) -> PropSpec {
        let mut s = sample(0x11, Some(0));
        s.interact = Some(words.into());
        s
    }

    #[test]
    fn interaction_words_are_checked_and_sent_only_when_given() {
        let mut p = Props::default();
        assert!(
            p.place(1, "res", false, with_words(&"x".repeat(61)))
                .unwrap_err()
                .contains("60 bytes")
        );
        assert!(p.place(1, "res", false, with_words("  ")).is_err());
        let id = p
            .place(1, "res", false, with_words(&"x".repeat(60)))
            .unwrap();
        let plain = p.place(1, "res", false, sample(0x11, None)).unwrap();
        assert_eq!(p.entries[&id].to_wire()["i"], json!("x".repeat(60)));
        assert!(
            p.entries[&plain].to_wire().get("i").is_none(),
            "no words, no field: as before"
        );
    }

    #[test]
    fn set_changes_words_and_data_for_the_owner_only_and_is_rate_limited() {
        let mut p = Props::default();
        let t0 = Instant::now();
        let id = p
            .place_with(
                1,
                "res",
                false,
                sample(0x11, Some(0)),
                json!({"item": "bag"}),
            )
            .unwrap();
        p.sync_with(&[], |_, _| true);
        p.pending_sets.clear();
        let words = |w: Option<&str>| Change {
            interact: Some(w.map(str::to_owned)),
            data: None, ..Change::default() };
        assert_eq!(
            p.set(2, id, words(Some("Search")), t0),
            Err("another resource owns this prop".into())
        );
        assert_eq!(p.set(1, 999, words(Some("Search")), t0), Ok(false));
        assert!(p.set(1, id, words(Some(&"x".repeat(61))), t0).is_err());
        assert_eq!(p.set(1, id, words(Some("Search")), t0), Ok(true));
        assert!(p.pending_sets.contains(&id), "new words are sent again");
        p.pending_sets.clear();
        // The same words, or only data: nothing to send.
        assert_eq!(p.set(1, id, words(Some("Search")), t0), Ok(true));
        assert_eq!(
            p.set(
                1,
                id,
                Change {
                    interact: None,
                    data: Some(json!(7)), ..Change::default() },
                t0
            ),
            Ok(true)
        );
        assert!(p.pending_sets.is_empty());
        assert_eq!(p.entries[&id].data, json!(7));
        assert_eq!(
            p.set(
                1,
                id,
                Change {
                    interact: None,
                    data: Some(json!({"secret": 1})), ..Change::default() },
                t0
            ),
            Ok(true)
        );
        assert!(
            !p.entries[&id].to_wire().to_string().contains("secret"),
            "data never goes to a game"
        );
        // `false` takes the words away.
        assert_eq!(p.set(1, id, words(None), t0), Ok(true));
        assert_eq!(p.entries[&id].spec.interact, None);
        // At most SET_RATE a second (five calls made above).
        for _ in 5..SET_RATE {
            assert_eq!(p.set(1, id, Change::default(), t0), Ok(true));
        }
        assert!(
            p.set(1, id, Change::default(), t0)
                .unwrap_err()
                .contains("a second")
        );
        assert_eq!(p.set(1, id, Change::default(), t0 + SET_WINDOW), Ok(true));
    }

    #[test]
    fn a_press_is_checked_against_the_place_the_server_gave_the_prop() {
        let mut p = Props::default();
        let t0 = Instant::now();
        let mut spec = with_words("Search");
        spec.zone = Some(0);
        let id = p
            .place_with(1, "stash", false, spec, json!({"loot": 3}))
            .unwrap();
        let plain = p.place(1, "stash", false, sample(0x11, None)).unwrap();
        let here = Some([10.5, 20.0, 30.0]);
        assert_eq!(p.press(5, 999, 0, here, t0), Err(Refused::NoSuchProp));
        assert_eq!(p.press(5, plain, 0, here, t0), Err(Refused::NoInteraction));
        assert_eq!(p.press(5, id, 7, here, t0), Err(Refused::OtherZone));
        assert_eq!(
            p.press(5, id, 0, Some([15.0, 20.0, 30.0]), t0),
            Err(Refused::TooFar)
        );
        assert_eq!(
            p.press(5, id, 0, None, t0),
            Err(Refused::TooFar),
            "no known place, no press"
        );
        assert_eq!(
            p.press(5, id, 0, here, t0),
            Ok(Pressed {
                owner: 1,
                resource: "stash".into(),
                data: json!({"loot": 3})
            })
        );
        assert_eq!(
            p.press(5, id, 0, here, t0 + PRESS_EVERY / 2),
            Err(Refused::TooOften)
        );
        assert!(
            p.press(6, id, 0, here, t0 + PRESS_EVERY / 2).is_ok(),
            "each player has their own timer"
        );
        assert!(p.press(5, id, 0, here, t0 + PRESS_EVERY).is_ok());
        // A prop without a zone is pressed from any zone.
        let everywhere = p.place(1, "stash", false, with_words("Open")).unwrap();
        p.entries.get_mut(&everywhere).unwrap().spec.zone = None;
        assert!(p.press(7, everywhere, 42, here, t0).is_ok());
    }

    #[test]
    fn unflushed_failed_start_generates_no_deletes() {
        let mut p = Props::default();
        let _ = p.place(1, "broken", false, sample(0xaa, None)).unwrap();
        p.stopped(1);
        assert!(p.entries.is_empty());
        assert!(p.pending_sets.is_empty());
        assert!(p.pending_dels.is_empty());
    }

    #[test]
    fn failed_partial_snap_or_delta_forces_empty_reset_on_next_sync() {
        let viewer = |session: u64, zone: u32| MapViewer {
            id: 1,
            session,
            view: 0,
            zone,
            bits: larp_net::world::SCRIPT_PROPS,
            pos: None,
            driving: false,
            walking: false,
        };
        // Trace A: 2-chunk snap (>256 props) fails on chunk 1 due to concurrent zone switch to empty zone 7.
        let mut p = Props::default();
        for i in 0..(SNAPSHOT_CHUNK + 2) {
            p.place(1, "big", false, sample(0x100 + i as u64, Some(0))).unwrap();
        }
        let mut sent = Vec::new();
        let mut calls = 0usize;
        p.sync_with(&[viewer(10, 0)], |_, payload| {
            calls += 1;
            if calls == 1 {
                sent.push(payload);
                true
            } else {
                false
            }
        });
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["reset"], true);
        assert_eq!(sent[0]["done"], false);

        // Next tick: same session is now in empty zone 7 -> MUST send empty reset snap to un-wedge `server_snap`.
        sent.clear();
        p.sync_with(&[viewer(10, 7)], |_, payload| {
            sent.push(payload);
            true
        });
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0], json!({ "op": "snap", "reset": true, "done": true, "items": [] }));

        // Trace B: synced viewer in zone 0 has its `del` fail due to zone move to empty zone 7 -> next tick resets.
        let mut p2 = Props::default();
        let id = p2.place(1, "res", false, sample(0x200, Some(0))).unwrap();
        p2.sync_with(&[viewer(20, 0)], |_, _| true);
        assert!(p2.remove(1, id).unwrap());
        p2.sync_with(&[viewer(20, 0)], |_, _| false);

        sent.clear();
        p2.sync_with(&[viewer(20, 7)], |_, payload| {
            sent.push(payload);
            true
        });
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0], json!({ "op": "snap", "reset": true, "done": true, "items": [] }));
    }
}
