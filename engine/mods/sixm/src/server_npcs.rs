//! People the server's scripts stand for everyone (`npc.create` there), as
//! this game is told in the server's event [`EVENT`], which it asks for by
//! saying [`READY`] once connected (a server from before them hands it to
//! its scripts, which pass over it): `("npc", id, model, [x, y, z], heading,
//! {preset?, scenario?, anim?, invincible, frozen, interact?})` (`anim =
//! {dict, clip, loop}`, by names), `("npc_gone", id)` and `("npc_reset")`.
//! The server tells this game of the people of its player's zone only.
//!
//! They are stood with the machinery of `peds.place` (`race_organizers`): one
//! more set of placed people, [`OWNER`]'s, which shares the game's 64 with the
//! race and the resources. Only the nearest [`NEAR_MOST`] within 160 m are in
//! it; each is made within 120 m of the player, held still, unhurt and deaf to
//! the world. Those with `interact` carry the game's interaction with those
//! words; a press is sent back to the server as event [`PRESS`] `(id)`.
//!
//! What a placed person does beyond standing ([`Extras`]: a scenario or an
//! animation clip, not held still, not unhurt) is done here, on the people of every set: the
//! server's, and those a resource placed with a `scenario`.
//!
//! Forgotten when the connection ends: the server tells them again.
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, natives as n};
use serde_json::Value as Json;

use crate::race_organizers::Want;

/// The event the server tells this game of its people in; resources never
/// hear it.
pub const EVENT: &str = "sixm:npcs";
/// Said once a connection is up: this game takes [`EVENT`].
pub const READY: &str = "sixm:npcs:ok";
/// The set of placed people the server's are: no resource has this name.
pub const OWNER: &str = "\u{0}server";
/// What this game sends when its player presses the interaction on one.
pub const PRESS: &str = "sixm:npc";
/// Most in the set at once: the nearest.
pub const NEAR_MOST: usize = 24;
/// Considered within this many metres of the player: they are made within
/// 120 m, and taken away past 160 m.
const WITHIN: f32 = 160.0;
/// Most kept: the server keeps fewer; this only bounds a wrong server.
const MOST: usize = 4096;
/// How long a scenario is given to start before it is started again.
const SCENARIO_AGAIN: Duration = Duration::from_secs(5);
/// How long a looping clip is given to play before it is played again.
const CLIP_AGAIN: Duration = Duration::from_secs(5);
/// How long a clip's dictionary may take to load before it is no longer
/// asked for, as for the people a resource placed.
const LOAD_WITHIN: Duration = Duration::from_secs(5);
/// One 16-byte aligned play block, as the game reads it.
type Block = Box<crate::anim::PlayBlock>;

/// An animation clip a placed person plays, by the hashes of its
/// dictionary's and its own names (as `anim.play` hashes them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clip {
    pub dict: u32,
    pub clip: u32,
    /// Played again at its end; otherwise once, and then the person stands.
    pub looped: bool,
}

/// What a placed person does beyond standing held, unhurt and deaf.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extras {
    /// One of the game's scenarios, by its hash.
    pub scenario: Option<u32>,
    /// A clip; with a scenario too, the clip plays and the scenario doesn't.
    pub anim: Option<Clip>,
    pub frozen: bool,
    pub invincible: bool,
    /// Treated by the game as the player's companion (`peds.place`'s `friend`):
    /// in the group the player likes, with the companion flag, safe from
    /// blows and not knocked over by the player, so the game's lock-on and
    /// melee pass them by (see [`crate::world::make_fightable`] for the
    /// opposite, measured 2026-12-07).
    pub friend: bool,
}

impl Extras {
    /// As every placed person is made: held still and unhurt.
    pub const PLACED: Extras = Extras {
        scenario: None,
        anim: None,
        frozen: true,
        invincible: true,
        friend: false,
    };
}

impl Default for Extras {
    fn default() -> Self {
        Extras::PLACED
    }
}

/// One of the server's people.
#[derive(Clone, Debug, PartialEq)]
pub struct Npc {
    pub model: u64,
    pub at: [f32; 3],
    /// Degrees, 0 north, counter-clockwise.
    pub heading: f32,
    pub preset: Option<u32>,
    pub extras: Extras,
    /// The words of the game's interaction on them.
    pub interact: Option<String>,
}

static KNOWN: Mutex<BTreeMap<u64, Npc>> = Mutex::new(BTreeMap::new());

fn known() -> std::sync::MutexGuard<'static, BTreeMap<u64, Npc>> {
    KNOWN.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, PartialEq)]
enum Said {
    Set(u64, Npc),
    Gone(u64),
    Reset,
}

fn three(v: &Json) -> Option<[f32; 3]> {
    let a = v.as_array().filter(|a| a.len() == 3)?;
    let f = |i: usize| a[i].as_f64().map(|x| x as f32).filter(|x| x.is_finite());
    Some([f(0)?, f(1)?, f(2)?])
}

fn hex8(v: Option<&Json>) -> Option<Option<u32>> {
    match v {
        None | Some(Json::Null) => Some(None),
        Some(v) => {
            let s = v.as_str().filter(|s| s.len() == 8)?;
            Some(Some(u32::from_str_radix(s, 16).ok()?))
        }
    }
}

/// A clip as the server sends it: `{dict, clip, loop?}` by names, which
/// `anim.play` would take; it loops unless `loop` is false. `Some(None)`:
/// none; `None`: unreadable.
fn clip_of(v: Option<&Json>) -> Option<Option<Clip>> {
    let o = match v {
        None | Some(Json::Null) => return Some(None),
        Some(v) => v.as_object()?,
    };
    let name = |k: &str| {
        o.get(k)
            .and_then(Json::as_str)
            .and_then(crate::anim::name_hash)
    };
    Some(Some(Clip {
        dict: name("dict")?,
        clip: name("clip")?,
        looped: o.get("loop").and_then(Json::as_bool).unwrap_or(true),
    }))
}

/// What one event of these kinds says. `None`: not one of them, or not one
/// this game can read.
fn read(args: &[Json]) -> Option<Said> {
    match (args.first()?.as_str()?, args.len()) {
        ("npc_reset", 1) => Some(Said::Reset),
        ("npc_gone", 2) => Some(Said::Gone(args[1].as_u64()?)),
        ("npc", 6) => {
            let id = args[1].as_u64()?;
            let model = u64::from_str_radix(args[2].as_str()?, 16)
                .ok()
                .filter(|m| *m != 0)?;
            let heading = args[4]
                .as_f64()
                .map(|h| h as f32)
                .filter(|h| h.is_finite())?;
            let opts = args[5].as_object()?;
            // Held still and unhurt whatever the server says: a copy moved or
            // hurt in this game alone would differ from every other game's,
            // and that isn't synced yet (servers refuse `false` too).
            let interact = opts
                .get("interact")
                .and_then(Json::as_str)
                .filter(|w| !w.trim().is_empty())
                .map(str::to_owned);
            Some(Said::Set(
                id,
                Npc {
                    model,
                    at: three(&args[3])?,
                    heading: heading.rem_euclid(360.0),
                    preset: hex8(opts.get("preset"))?,
                    extras: Extras {
                        scenario: hex8(opts.get("scenario"))?.filter(|h| *h != 0),
                        anim: clip_of(opts.get("anim"))?,
                        frozen: true,
                        invincible: true,
                        friend: false,
                    },
                    interact,
                },
            ))
        }
        _ => None,
    }
}

/// Takes one [`EVENT`] from the server; one this game can't read is passed
/// over.
pub fn apply(args: &[Json]) {
    let mut k = known();
    match read(args) {
        Some(Said::Reset) => k.clear(),
        Some(Said::Gone(id)) => {
            k.remove(&id);
        }
        Some(Said::Set(id, npc)) if k.len() < MOST || k.contains_key(&id) => {
            k.insert(id, npc);
        }
        _ => {}
    }
}

/// A scenario's hash as a script writes it: 1 to 8 hex digits (`0x`
/// allowed), not 0.
pub fn scenario_text(text: &str) -> Option<u32> {
    let hex = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    if hex.is_empty() || hex.len() > 8 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok().filter(|h| *h != 0)
}

/// The same, given as a whole number from 1.
pub fn scenario_number(n: f64) -> Option<u32> {
    (n.fract() == 0. && (1. ..=f64::from(u32::MAX)).contains(&n)).then_some(n as u32)
}

/// The connection ended.
pub fn clear() {
    known().clear();
}

/// How many are known.
pub fn count() -> usize {
    known().len()
}

/// The server's people to stand now, in the order of their ids: the
/// [`NEAR_MOST`] nearest to `me` within [`WITHIN`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Near {
    pub ids: Vec<u64>,
    pub wants: Vec<Want>,
    pub words: Vec<Option<String>>,
    pub extras: Vec<Extras>,
}

fn choose(all: &BTreeMap<u64, Npc>, me: [f32; 3]) -> Near {
    let gap = |n: &Npc| {
        n.at.iter()
            .zip(me)
            .map(|(a, b)| (a - b) * (a - b))
            .sum::<f32>()
    };
    let mut close: Vec<(f32, u64, &Npc)> = all
        .iter()
        .map(|(id, n)| (gap(n), *id, n))
        .filter(|(d, _, _)| *d <= WITHIN * WITHIN)
        .collect();
    close.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    close.truncate(NEAR_MOST);
    // By id: the same people keep their places as the player moves.
    close.sort_by_key(|c| c.1);
    let mut near = Near::default();
    for (_, id, n) in close {
        near.ids.push(id);
        near.wants.push(Want {
            at: n.at,
            heading: n.heading,
            model: n.model,
            preset: n.preset,
            dressed: false,
            look: None,
        });
        near.words.push(n.interact.clone());
        near.extras.push(n.extras);
    }
    near
}

/// The people to stand for a player at `me`.
pub fn near(me: [f32; 3]) -> Near {
    choose(&known(), me)
}

/// Puts the server's people near the player in the placed people's lists, as
/// [`OWNER`]'s set; none takes the set away.
pub fn feed(
    near: &Near,
    peds: &mut BTreeMap<String, Vec<Want>>,
    clothes: &mut BTreeMap<String, Vec<Option<crate::outfit::Look>>>,
    prompts: &mut BTreeMap<String, Vec<Option<String>>>,
    extras: &mut BTreeMap<String, Vec<Extras>>,
) {
    if near.ids.is_empty() {
        peds.remove(OWNER);
        clothes.remove(OWNER);
        prompts.remove(OWNER);
        extras.remove(OWNER);
        return;
    }
    peds.insert(OWNER.to_owned(), near.wants.clone());
    clothes.insert(OWNER.to_owned(), vec![None; near.ids.len()]);
    prompts.insert(OWNER.to_owned(), near.words.clone());
    extras.insert(OWNER.to_owned(), near.extras.clone());
}

/// A native call [`Applied::step`] decides on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Freeze(Guid, bool),
    Invincible(Guid, bool),
    /// Made the player's companion (true), or not.
    Friend(Guid, bool),
    Clear(Guid),
    Start(Guid, u32),
    /// Load a clip's dictionary.
    Load(u32),
    Play(Guid, Clip),
    Stop(Guid, Clip),
    /// The clip's dictionary didn't load in time: no longer asked for, for
    /// this person and clip.
    GiveUp(Guid, Clip),
}

/// What [`Applied::step`] asks the game.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Query {
    /// Whether a person runs a scenario.
    Uses(Guid, u32),
    /// Whether a dictionary is in.
    Loaded(u32),
    /// Whether a person plays a clip.
    Plays(Guid, Clip),
}

/// What was done on one person.
#[derive(Clone, Copy, Debug)]
struct Done {
    extras: Extras,
    /// When its scenario was last started.
    started: Option<Instant>,
    /// When its clip was last played (none: waiting for its dictionary).
    played: Option<Instant>,
    /// Since when its clip's dictionary has been asked for, not yet in.
    loading: Option<Instant>,
    /// Its clip's dictionary never came: not asked for again.
    given_up: bool,
}

/// What was done on each placed person beyond standing.
#[derive(Default)]
pub struct Applied {
    by_ped: HashMap<Guid, Done>,
    /// The play blocks the game may still read.
    blocks: Blocks,
}

/// The play blocks handed to the game, kept as `crate::placed_acts` keeps
/// its own: each person's latest while it is theirs, then a spent one at
/// least [`crate::placed_acts::KEEP_BLOCK`] and until the game says its
/// person is gone or no longer plays its clip. Never freed on unload. The
/// carried clips (`crate::player_attach`, `crate::native_carry`) keep theirs
/// here too.
#[derive(Default)]
pub(crate) struct Blocks {
    by_ped: HashMap<Guid, (Clip, Block)>,
    spent: Vec<(Instant, Guid, Clip, Block)>,
}

impl Blocks {
    /// `ped` now plays `clip` from `block`: the one it played before is spent.
    pub(crate) fn played(&mut self, now: Instant, ped: Guid, clip: Clip, block: Block) {
        if let Some((c, b)) = self.by_ped.insert(ped, (clip, block)) {
            self.spent.push((now, ped, c, b));
        }
    }

    /// `ped`'s clip was stopped or the person forgotten: its block is spent.
    pub(crate) fn retire(&mut self, now: Instant, ped: Guid) {
        if let Some((c, b)) = self.by_ped.remove(&ped) {
            self.spent.push((now, ped, c, b));
        }
    }

    /// Retires the blocks of the people not `here`.
    pub(crate) fn keep(&mut self, now: Instant, here: impl Fn(Guid) -> bool) {
        let gone: Vec<Guid> = self.by_ped.keys().copied().filter(|p| !here(*p)).collect();
        for ped in gone {
            self.retire(now, ped);
        }
    }

    /// Frees the spent blocks the game is done with. `exists` (`None`: the
    /// read failed, kept) and `plays` ask the game.
    pub(crate) fn free(
        &mut self,
        now: Instant,
        mut exists: impl FnMut(Guid) -> Option<bool>,
        mut plays: impl FnMut(Guid, Clip) -> bool,
    ) {
        self.spent.retain(|(since, ped, clip, _)| {
            if now.saturating_duration_since(*since) < crate::placed_acts::KEEP_BLOCK {
                return true;
            }
            match exists(*ped) {
                Some(false) => false,
                Some(true) => plays(*ped, *clip),
                None => true,
            }
        });
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.by_ped.is_empty() && self.spent.is_empty()
    }

    /// Frees what the game is done with, asking the game (`m`).
    pub(crate) fn free_in(&mut self, m: &Mod, now: Instant) {
        if self.spent.is_empty() {
            return;
        }
        self.free(now, |ped| crate::world::existence(m, ped), |ped, c| crate::anim::plays(m, ped, c.dict, c.clip));
    }

    /// How many blocks are kept, the latest and the spent.
    #[cfg(test)]
    pub(crate) fn kept(&self) -> (usize, usize) {
        (self.by_ped.len(), self.spent.len())
    }

    /// FasterMP unloading: every block is left to the game.
    pub(crate) fn unload(&mut self) {
        for (_, (_, b)) in self.by_ped.drain() {
            std::mem::forget(b);
        }
        for (_, _, _, b) in self.spent.drain(..) {
            std::mem::forget(b);
        }
    }
}

impl Applied {
    /// One turn without the game: `here` are the people standing and held,
    /// with what each is to do. A person is made held still and unhurt;
    /// what differs is changed, a scenario the game doesn't run (a few
    /// seconds after it was started) is started again, and the people no
    /// longer here are forgotten. A clip (which wins over a scenario) is
    /// played once its dictionary is in, played again when a loop no longer
    /// plays a few seconds on, and stopped when changed or taken away; a new
    /// copy of a person is a new ped, so it plays there again. A dictionary
    /// not in [`LOAD_WITHIN`] after it was first asked for is given up, for
    /// that person and clip.
    fn step(
        &mut self,
        here: &[(Guid, Extras)],
        ask: impl Fn(Query) -> bool,
        now: Instant,
    ) -> Vec<Act> {
        let mut acts = Vec::new();
        let mut kept = HashMap::with_capacity(here.len());
        for &(ped, want) in here {
            let want = Extras {
                scenario: want.scenario.filter(|_| want.anim.is_none()),
                ..want
            };
            let mut done = self.by_ped.get(&ped).copied().unwrap_or(Done {
                extras: Extras::PLACED,
                started: None,
                played: None,
                loading: None,
                given_up: false,
            });
            // A clip that goes stops before anything else starts.
            if want.anim != done.extras.anim {
                if let (Some(old), Some(_)) = (done.extras.anim, done.played) {
                    acts.push(Act::Stop(ped, old));
                }
                done.played = None;
                done.loading = None;
                done.given_up = false;
            }
            if want.frozen != done.extras.frozen {
                acts.push(Act::Freeze(ped, want.frozen));
            }
            if want.invincible != done.extras.invincible {
                acts.push(Act::Invincible(ped, want.invincible));
            }
            if want.friend != done.extras.friend {
                acts.push(Act::Friend(ped, want.friend));
            }
            let again = match (want.scenario, done.started) {
                (Some(h), Some(at)) if want.scenario == done.extras.scenario => {
                    now.saturating_duration_since(at) >= SCENARIO_AGAIN && !ask(Query::Uses(ped, h))
                }
                _ => false,
            };
            if want.scenario != done.extras.scenario || again {
                if done.extras.scenario.is_some() || again {
                    acts.push(Act::Clear(ped));
                }
                done.started = None;
                if let Some(h) = want.scenario {
                    acts.push(Act::Start(ped, h));
                    done.started = Some(now);
                }
            }
            if let Some(c) = want.anim {
                let again = c.looped
                    && done.played.is_some_and(|at| {
                        now.saturating_duration_since(at) >= CLIP_AGAIN
                            && !ask(Query::Plays(ped, c))
                    });
                if !done.given_up && (done.played.is_none() || again) {
                    let since = *done.loading.get_or_insert(now);
                    if now.saturating_duration_since(since) > LOAD_WITHIN
                        && !ask(Query::Loaded(c.dict))
                    {
                        acts.push(Act::GiveUp(ped, c));
                        done.given_up = true;
                        done.loading = None;
                    } else {
                        acts.push(Act::Load(c.dict));
                        if ask(Query::Loaded(c.dict)) {
                            acts.push(Act::Play(ped, c));
                            done.played = Some(now);
                            done.loading = None;
                        }
                    }
                }
            }
            done.extras = want;
            kept.insert(ped, done);
        }
        self.by_ped = kept;
        acts
    }

    /// One turn in the game.
    pub fn tick(&mut self, m: &Mod, here: &[(Guid, Extras)]) {
        if here.is_empty() && self.by_ped.is_empty() && self.blocks.is_empty() {
            return;
        }
        let now = Instant::now();
        let ask = |q: Query| match q {
            Query::Uses(ped, hash) => m
                .call(
                    n::IS_PED_USING_SCENARIO_HASH,
                    &Args::new().guid(ped).hash(hash),
                )
                .is_some_and(|r| r.bool()),
            Query::Loaded(dict) => crate::anim::loaded(m, dict),
            Query::Plays(ped, c) => crate::anim::plays(m, ped, c.dict, c.clip),
        };
        for act in self.step(here, ask, now) {
            match act {
                Act::Freeze(ped, on) => {
                    m.call(n::FREEZE_ENTITY_POSITION, &Args::new().guid(ped).bool(on));
                }
                Act::Invincible(ped, on) => {
                    let _ = larp_mod_api::game::set_invincible(m, ped, on);
                }
                Act::Friend(ped, on) => {
                    // As a friendly companion (the group the player likes and the
                    // companion flag): the game's lock-on and melee pass them by.
                    // Off: the group a placed person starts in is that one too, so
                    // only the blows and the bumps come back.
                    if on {
                        crate::world::set_occupant(m, ped, crate::world::OccupantRelation::Entry);
                    }
                    let _ = crate::world::blow_proof(m, ped, on);
                    m.call(
                        n::SET_PED_CAN_RAGDOLL_FROM_PLAYER_IMPACT,
                        &Args::new().guid(ped).int(i32::from(!on)),
                    );
                }
                Act::Clear(ped) => {
                    m.call(
                        n::CLEAR_PED_TASKS,
                        &Args::new().guid(ped).bool(true).bool(false),
                    );
                }
                // Looped, entered at once, as a placed person stands.
                Act::Start(ped, hash) => {
                    m.call(
                        n::TASK_START_SCENARIO_IN_PLACE_HASH,
                        &Args::new()
                            .guid(ped)
                            .hash(hash)
                            .int(-1)
                            .bool(true)
                            .uint(0)
                            .float(-1.)
                            .bool(false),
                    );
                }
                // As `anim.play` plays one on our own ped.
                Act::Load(dict) => crate::anim::load(m, dict),
                Act::Play(ped, c) => {
                    let clip = crate::placed_acts::Clip { dict: c.dict, clip: c.clip, once: !c.looped, duration: None };
                    if let Some(block) = crate::anim::play_on(m, ped, &clip) {
                        self.blocks.played(now, ped, c, block);
                    }
                }
                Act::Stop(ped, c) => {
                    crate::anim::stop_on(m, ped, c.dict, c.clip, 1.);
                    self.blocks.retire(now, ped);
                }
                Act::GiveUp(_, c) => m.log(&format!(
                    "people: a server person's clip {:08X}/{:08X} not loaded within {} s",
                    c.dict,
                    c.clip,
                    LOAD_WITHIN.as_secs()
                )),
            }
        }
        self.blocks.keep(now, |p| self.by_ped.contains_key(&p));
        self.blocks.free(
            now,
            |ped| crate::world::existence(m, ped),
            |ped, c| crate::anim::plays(m, ped, c.dict, c.clip),
        );
    }

    /// FasterMP unloading: the play blocks the game may still read are left
    /// to it.
    pub fn unload(&mut self) {
        self.blocks.unload();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Tests that use the one list of known people take turns.
    static TESTS: Mutex<()> = Mutex::new(());

    fn clerk(at: [f32; 3]) -> Npc {
        Npc {
            model: 0x0c61_2b03_bf8b_de40,
            at,
            heading: 90.,
            preset: None,
            extras: Extras::PLACED,
            interact: Some("Talk".into()),
        }
    }

    #[test]
    fn reads_what_the_server_sends() {
        let set = [
            json!("npc"),
            json!(7),
            json!("0c612b03bf8bde40"),
            json!([1.0, 2.0, 3.0]),
            json!(450.0),
            json!({"preset": "c3cf4581", "scenario": "03f4c5c7", "invincible": false, "frozen": true, "interact": "Talk"}),
        ];
        assert_eq!(
            read(&set),
            Some(Said::Set(
                7,
                Npc {
                    model: 0x0c61_2b03_bf8b_de40,
                    at: [1., 2., 3.],
                    heading: 90.,
                    preset: Some(0xc3cf_4581),
                    extras: Extras {
                        scenario: Some(0x03f4_c5c7),
                        // `false` from the server is not taken: not synced.
                        anim: None,
                        frozen: true,
                        invincible: true,
                        friend: false
                    },
                    interact: Some("Talk".into()),
                }
            ))
        );
        // Fields left out are as a placed person is.
        let plain = [
            json!("npc"),
            json!(8),
            json!("ab"),
            json!([0, 0, 0]),
            json!(0),
            json!({}),
        ];
        let Some(Said::Set(8, n)) = read(&plain) else {
            panic!("{:?}", read(&plain))
        };
        assert_eq!(
            (n.extras, n.preset, n.interact),
            (Extras::PLACED, None, None)
        );
        assert_eq!(read(&[json!("npc_gone"), json!(7)]), Some(Said::Gone(7)));
        assert_eq!(read(&[json!("npc_reset")]), Some(Said::Reset));
        for bad in [
            vec![
                json!("npc"),
                json!(7),
                json!("0"),
                json!([0, 0, 0]),
                json!(0),
                json!({}),
            ],
            vec![
                json!("npc"),
                json!(7),
                json!("ab"),
                json!([0, 0]),
                json!(0),
                json!({}),
            ],
            vec![
                json!("npc"),
                json!(7),
                json!("ab"),
                json!([0, 0, 0]),
                json!(0),
                json!({"preset": "123"}),
            ],
            vec![
                json!("npc"),
                json!(7),
                json!("ab"),
                json!([0, 0, 0]),
                json!(0),
            ],
            vec![json!("npc_gone"), json!("x")],
        ] {
            assert_eq!(read(&bad), None, "{bad:?}");
        }
    }

    /// What the server says is kept; a reset forgets everyone.
    #[test]
    fn the_server_says_who_stands() {
        let _turn = TESTS.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        let one = vec![
            json!("npc"),
            json!(1),
            json!("ab"),
            json!([0, 0, 0]),
            json!(0),
            json!({}),
        ];
        let two = vec![
            json!("npc"),
            json!(2),
            json!("ab"),
            json!([5, 0, 0]),
            json!(0),
            json!({}),
        ];
        apply(&one);
        apply(&two);
        assert_eq!(count(), 2);
        apply(&[json!("npc_gone"), json!(1)]);
        assert_eq!(near([0.; 3]).ids, [2]);
        apply(&[json!("npc"), json!("bad")]);
        assert_eq!(count(), 1, "an unreadable one is passed over");
        apply(&[json!("npc_reset")]);
        assert_eq!(count(), 0);
        clear();
    }

    #[test]
    fn a_scenario_is_its_hash() {
        assert_eq!(scenario_text("03f4c5c7"), Some(0x03f4_c5c7));
        assert_eq!(scenario_text("0x7"), Some(7));
        for bad in ["", "0", "xyz", "123456789", "0x"] {
            assert_eq!(scenario_text(bad), None, "{bad}");
        }
        assert_eq!(scenario_number(7.0), Some(7));
        for bad in [0.0, -1.0, 1.5, 5e9] {
            assert_eq!(scenario_number(bad), None, "{bad}");
        }
    }

    /// The nearest within 160 m, at most [`NEAR_MOST`], in the order of their
    /// ids, with their words and what they do.
    #[test]
    fn the_nearest_are_stood() {
        let mut all = BTreeMap::new();
        for i in 0..40u64 {
            all.insert(100 - i, clerk([i as f32 * 5., 0., 0.]));
        }
        all.insert(500, clerk([0., 170., 0.]));
        all.insert(
            501,
            Npc {
                interact: None,
                extras: Extras {
                    scenario: Some(9),
                    ..Extras::PLACED
                },
                ..clerk([0., 1., 0.])
            },
        );
        let near = choose(&all, [0.; 3]);
        assert_eq!(near.ids.len(), NEAR_MOST);
        assert!(near.ids.windows(2).all(|w| w[0] < w[1]), "by id");
        assert!(near.ids.contains(&501) && near.ids.contains(&100) && !near.ids.contains(&500));
        assert!(
            !near.ids.contains(&(100 - 23)),
            "the 25th nearest is left out"
        );
        let i = near.ids.iter().position(|id| *id == 501).unwrap();
        assert_eq!(
            (near.words[i].as_deref(), near.extras[i].scenario),
            (None, Some(9))
        );
        assert_eq!(near.wants[i].at, [0., 1., 0.]);
        assert_eq!(near.wants[i].heading, 90.);
        let j = near.ids.iter().position(|id| *id == 100).unwrap();
        assert_eq!(near.words[j].as_deref(), Some("Talk"));
        assert!(choose(&all, [1e4, 0., 0.]).ids.is_empty());
    }

    #[test]
    fn fed_as_the_servers_set() {
        let mut all = BTreeMap::new();
        all.insert(3, clerk([1., 0., 0.]));
        let near = choose(&all, [0.; 3]);
        let (mut peds, mut clothes, mut prompts, mut extras) = Default::default();
        feed(&near, &mut peds, &mut clothes, &mut prompts, &mut extras);
        assert_eq!(peds[OWNER].len(), 1);
        assert_eq!(clothes[OWNER], vec![None]);
        assert_eq!(prompts[OWNER], vec![Some("Talk".to_owned())]);
        assert_eq!(extras[OWNER], vec![Extras::PLACED]);
        feed(
            &Near::default(),
            &mut peds,
            &mut clothes,
            &mut prompts,
            &mut extras,
        );
        assert!(peds.is_empty() && clothes.is_empty() && prompts.is_empty() && extras.is_empty());
    }

    const A: Guid = Guid { low: 1, high: 0 };
    const B: Guid = Guid { low: 2, high: 0 };

    /// A friend (`peds.place`'s `friend`) is made the player's companion once,
    /// not every turn; asked no longer, once undone; a new copy is made one again.
    #[test]
    fn a_friend_is_made_the_players_companion_once() {
        let t = Instant::now();
        let mut a = Applied::default();
        let friend = Extras { friend: true, ..Extras::PLACED };
        assert_eq!(a.step(&[(A, friend)], |_| false, t), [Act::Friend(A, true)]);
        assert_eq!(a.step(&[(A, friend)], |_| false, t), [], "already so");
        assert_eq!(a.step(&[(A, Extras::PLACED)], |_| false, t), [Act::Friend(A, false)]);
        assert_eq!(a.step(&[(B, friend)], |_| false, t), [Act::Friend(B, true)], "another copy: made one again");
    }

    /// A person made as placed needs nothing; one not held still or not
    /// unhurt is changed once; a scenario starts, starts again when the game
    /// doesn't run it a few seconds later, and is cleared when no longer
    /// asked for.
    #[test]
    fn what_a_person_does_beyond_standing() {
        let mut a = Applied::default();
        let t = Instant::now();
        assert!(a.step(&[(A, Extras::PLACED)], |_| false, t).is_empty());
        let loose = Extras {
            frozen: false,
            invincible: false,
            ..Extras::PLACED
        };
        assert_eq!(
            a.step(&[(A, loose)], |_| false, t),
            [Act::Freeze(A, false), Act::Invincible(A, false)]
        );
        assert!(a.step(&[(A, loose)], |_| false, t).is_empty(), "once");
        let smoking = Extras {
            scenario: Some(7),
            ..Extras::PLACED
        };
        assert_eq!(
            a.step(&[(B, smoking)], |_| false, t),
            [Act::Start(B, 7)],
            "A gone, B new"
        );
        assert!(
            a.step(
                &[(B, smoking)],
                |q| matches!(q, Query::Uses(..)),
                t + SCENARIO_AGAIN
            )
            .is_empty(),
            "running"
        );
        assert!(
            a.step(&[(B, smoking)], |_| false, t + Duration::from_secs(1))
                .is_empty(),
            "not yet"
        );
        assert_eq!(
            a.step(&[(B, smoking)], |_| false, t + SCENARIO_AGAIN),
            [Act::Clear(B), Act::Start(B, 7)]
        );
        let other = Extras {
            scenario: Some(8),
            ..Extras::PLACED
        };
        assert_eq!(
            a.step(
                &[(B, other)],
                |q| matches!(q, Query::Uses(..)),
                t + SCENARIO_AGAIN
            ),
            [Act::Clear(B), Act::Start(B, 8)]
        );
        assert_eq!(
            a.step(
                &[(B, Extras::PLACED)],
                |q| matches!(q, Query::Uses(..)),
                t + SCENARIO_AGAIN
            ),
            [Act::Clear(B)]
        );
        // Made again (another ped), it starts again.
        assert_eq!(a.step(&[(A, smoking)], |_| false, t), [Act::Start(A, 7)]);
    }

    /// A clip comes by its names, hashed as `anim.play` hashes them (any
    /// case); it loops unless told not to; a name `anim.play` refuses makes
    /// the event unreadable, and options this game doesn't know are passed
    /// over.
    #[test]
    fn reads_a_clip() {
        let with = |anim: Json| {
            [
                json!("npc"),
                json!(9),
                json!("ab"),
                json!([0, 0, 0]),
                json!(0),
                json!({"anim": anim, "frozen": true, "later": {"x": 1}}),
            ]
        };
        let dict = "amb@world_human_leaning@male@wall@back@idle_a";
        let Some(Said::Set(9, n)) = read(&with(
            json!({"dict": "Amb@World_Human_Leaning@Male@Wall@Back@Idle_A", "clip": "IDLE", "loop": false}),
        )) else {
            panic!()
        };
        let leaning = Clip {
            dict: crate::script_markers::joaat(dict),
            clip: crate::script_markers::joaat("idle"),
            looped: false,
        };
        assert_eq!(n.extras.anim, Some(leaning));
        let Some(Said::Set(9, n)) = read(&with(json!({"dict": dict, "clip": "idle"}))) else {
            panic!()
        };
        assert_eq!(
            n.extras.anim,
            Some(Clip {
                looped: true,
                ..leaning
            }),
            "loops by default"
        );
        for bad in [
            json!({"dict": "a dict", "clip": "idle"}),
            json!({"dict": dict}),
            json!({"dict": "", "clip": "idle"}),
            json!("idle"),
        ] {
            assert_eq!(read(&with(bad.clone())), None, "{bad}");
        }
        let Some(Said::Set(9, n)) = read(&with(Json::Null)) else {
            panic!()
        };
        assert_eq!(n.extras.anim, None);
    }

    const KNEEL: Clip = Clip {
        dict: 11,
        clip: 12,
        looped: true,
    };

    /// A clip loads, then plays; a loop the game no longer plays a few
    /// seconds on plays again, a one-shot doesn't; a new copy plays it again;
    /// taken away or changed, it stops on the copy; it wins over a scenario.
    #[test]
    fn a_clip_on_a_person() {
        let mut a = Applied::default();
        let t = Instant::now();
        let kneeling = Extras {
            anim: Some(KNEEL),
            ..Extras::PLACED
        };
        // Not loaded yet: asked for, nothing played.
        assert_eq!(a.step(&[(A, kneeling)], |_| false, t), [Act::Load(11)]);
        let loaded = |q: Query| matches!(q, Query::Loaded(11));
        assert_eq!(
            a.step(&[(A, kneeling)], loaded, t),
            [Act::Load(11), Act::Play(A, KNEEL)]
        );
        let running = |q: Query| matches!(q, Query::Loaded(_) | Query::Plays(..));
        assert!(
            a.step(&[(A, kneeling)], running, t + CLIP_AGAIN).is_empty(),
            "running"
        );
        assert!(
            a.step(&[(A, kneeling)], loaded, t + Duration::from_secs(1))
                .is_empty(),
            "not yet looked at"
        );
        assert_eq!(
            a.step(&[(A, kneeling)], loaded, t + CLIP_AGAIN),
            [Act::Load(11), Act::Play(A, KNEEL)],
            "a loop the game gave up plays again"
        );
        // A one-shot is played once.
        let once = Extras {
            anim: Some(Clip {
                looped: false,
                ..KNEEL
            }),
            ..Extras::PLACED
        };
        assert_eq!(
            a.step(&[(A, once)], loaded, t),
            [
                Act::Stop(A, KNEEL),
                Act::Load(11),
                Act::Play(
                    A,
                    Clip {
                        looped: false,
                        ..KNEEL
                    }
                )
            ]
        );
        assert!(a.step(&[(A, once)], loaded, t + CLIP_AGAIN * 3).is_empty());
        // A new copy (another ped) plays it again.
        assert_eq!(
            a.step(&[(B, kneeling)], loaded, t),
            [Act::Load(11), Act::Play(B, KNEEL)]
        );
        // Taken away: stopped on the copy.
        assert_eq!(
            a.step(&[(B, Extras::PLACED)], loaded, t),
            [Act::Stop(B, KNEEL)]
        );
        assert!(a.step(&[(B, Extras::PLACED)], loaded, t).is_empty());
        // With a scenario too, the clip plays and the scenario doesn't.
        let both = Extras {
            scenario: Some(7),
            ..kneeling
        };
        assert_eq!(
            a.step(&[(B, both)], loaded, t),
            [Act::Load(11), Act::Play(B, KNEEL)]
        );
        // From a scenario to a clip: the scenario is cleared first.
        let smoking = Extras {
            scenario: Some(7),
            ..Extras::PLACED
        };
        assert_eq!(a.step(&[(A, smoking)], loaded, t), [Act::Start(A, 7)]);
        assert_eq!(
            a.step(&[(A, kneeling)], loaded, t),
            [Act::Clear(A), Act::Load(11), Act::Play(A, KNEEL)]
        );
        // From a clip to a scenario: the clip stops before it starts.
        assert_eq!(
            a.step(&[(A, smoking)], loaded, t),
            [Act::Stop(A, KNEEL), Act::Start(A, 7)]
        );
    }

    /// A dictionary that doesn't come within a few seconds is no longer
    /// asked for, said once; another clip, or a new copy, asks again.
    #[test]
    fn a_dictionary_that_never_loads_is_given_up() {
        let mut a = Applied::default();
        let t = Instant::now();
        let kneeling = Extras {
            anim: Some(KNEEL),
            ..Extras::PLACED
        };
        let never = |_: Query| false;
        assert_eq!(a.step(&[(A, kneeling)], never, t), [Act::Load(11)]);
        assert_eq!(
            a.step(&[(A, kneeling)], never, t + Duration::from_secs(3)),
            [Act::Load(11)]
        );
        assert_eq!(
            a.step(&[(A, kneeling)], never, t + LOAD_WITHIN + Duration::from_secs(1)),
            [Act::GiveUp(A, KNEEL)]
        );
        for later in [10, 30, 120] {
            assert!(
                a.step(&[(A, kneeling)], never, t + Duration::from_secs(later)).is_empty(),
                "not asked again at {later} s"
            );
        }
        // Another clip asks for its own.
        let other = Extras {
            anim: Some(Clip { dict: 21, ..KNEEL }),
            ..Extras::PLACED
        };
        assert_eq!(a.step(&[(A, other)], never, t + Duration::from_secs(130)), [Act::Load(21)]);
        // A new copy asks again.
        assert_eq!(a.step(&[(B, kneeling)], never, t + Duration::from_secs(130)), [Act::Load(11)]);
        // One that comes in time plays.
        let loaded = |q: Query| matches!(q, Query::Loaded(11));
        assert_eq!(
            a.step(&[(B, kneeling)], loaded, t + Duration::from_secs(134)),
            [Act::Load(11), Act::Play(B, KNEEL)]
        );
    }

    fn block(n: u8) -> Block {
        Box::new(crate::anim::PlayBlock([n; 0x200]))
    }

    /// A play block stays with its person while it is theirs, however many
    /// others play; a spent one (played again, stopped, or its person gone)
    /// is kept at least `KEEP_BLOCK`, then until the game says its person is
    /// gone or no longer plays it.
    #[test]
    fn play_blocks_stay_with_their_person() {
        use crate::placed_acts::KEEP_BLOCK;
        let t = Instant::now();
        let mut b = Blocks::default();
        let ped = |i: u64| Guid { low: 100 + i, high: 0 };
        // Many more than the old shared 32: none is freed while it plays.
        for i in 0..64 {
            b.played(t, ped(i), KNEEL, block(i as u8));
        }
        b.free(t + KEEP_BLOCK * 10, |_| Some(true), |_, _| false);
        assert_eq!(b.by_ped.len(), 64);
        assert!(b.spent.is_empty());
        assert!((0..64).all(|i| b.by_ped[&ped(i)].1[0] == i as u8));
        // Played again: the old block is spent, kept while young.
        b.played(t, ped(0), KNEEL, block(200));
        assert_eq!(b.by_ped[&ped(0)].1[0], 200);
        assert_eq!(b.spent.len(), 1);
        b.free(t + KEEP_BLOCK - Duration::from_secs(1), |_| Some(false), |_, _| false);
        assert_eq!(b.spent.len(), 1, "young: kept whatever the game says");
        // Old: kept while the person plays it or the read fails.
        b.free(t + KEEP_BLOCK, |_| Some(true), |_, _| true);
        b.free(t + KEEP_BLOCK, |_| None, |_, _| false);
        assert_eq!(b.spent.len(), 1);
        b.free(t + KEEP_BLOCK, |_| Some(true), |_, _| false);
        assert!(b.spent.is_empty(), "no longer played: freed");
        // Stopped, or the person no longer here: spent.
        b.retire(t, ped(1));
        b.keep(t, |p| p != ped(2));
        assert_eq!(b.spent.len(), 2);
        assert!(!b.by_ped.contains_key(&ped(1)) && !b.by_ped.contains_key(&ped(2)));
        b.free(t + KEEP_BLOCK, |_| Some(false), |_, _| true);
        assert!(b.spent.is_empty(), "person gone: freed");
        // Unload leaves them all to the game.
        b.retire(t, ped(3));
        b.unload();
        assert!(b.is_empty());
    }

    /// The live turn's bookkeeping: a clip's block is kept for its person,
    /// and retired when the clip stops or the person is forgotten.
    #[test]
    fn a_stop_or_a_forgotten_person_retires_the_block() {
        let mut a = Applied::default();
        let t = Instant::now();
        let kneeling = Extras {
            anim: Some(KNEEL),
            ..Extras::PLACED
        };
        let loaded = |q: Query| matches!(q, Query::Loaded(11));
        for act in a.step(&[(A, kneeling), (B, kneeling)], loaded, t) {
            if let Act::Play(ped, c) = act {
                a.blocks.played(t, ped, c, block(1));
            }
        }
        assert_eq!(a.blocks.by_ped.len(), 2);
        for act in a.step(&[(A, Extras::PLACED)], loaded, t) {
            if let Act::Stop(ped, _) = act {
                a.blocks.retire(t, ped);
            }
        }
        a.blocks.keep(t, |p| a.by_ped.contains_key(&p));
        assert!(a.blocks.by_ped.is_empty());
        assert_eq!(a.blocks.spent.len(), 2);
        a.blocks.unload();
    }
}
