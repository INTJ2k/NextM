//! The game's own interactions (its data-driven "player actions": pick up,
//! call a vehicle, rest on a bench, a car boot's loadout...) switched off,
//! everywhere or on one car, by a client script (`interaction.block`) or by
//! the `block_personal_vehicles` empty-world part once
//! [`PART_SWITCHES_ACTIONS`] is on (off for now).
//!
//! The engine runs these actions from its data; no script thread owns them.
//! The game's own scripts switch one with native 0x0F91BE31F8AE2B9E
//! `(player, action id, 0, on)`, and on one entity with 0x0658B9CA5C24C812
//! `(player, entity, action id, 0, on)`, passing `GET_PLAYER_INDEX()` as the
//! player and a player action's id (both seen in the game's script listings,
//! with both values of the last argument). Which value switches an action
//! off is not proven: [`OFF`] holds the one used, and the log says it once.
//! The switch is asked again every [`EVERY`] while held (in case the game or
//! its scripts switch it back). Only what the game took is given back when
//! let go, on the very entity it was switched on, and that stays to do
//! (tried again each [`EVERY`]) until the game takes it or the entity is
//! gone.
//!
//! Each resource holds its blocks by claim, as `input.block` does; a
//! resource's blocks go when it stops.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, natives as n};

/// The value the switch natives get to switch an action **off**. Not proven
/// in the game. If a blocked action still works (or one that was never
/// blocked goes away once let go), flip it.
pub(crate) const OFF: bool = false;
/// Whether the `block_personal_vehicles` part also switches the personal
/// vehicle's actions off. Off until [`OFF`] is confirmed in the game: if it is
/// the wrong way round, letting go on leaving (or on going to the story)
/// would switch the game's call, tow and boot prompts off for good, on every
/// empty-world server. Until then the part switches only the world system
/// `PlayerVehicles`, and a server that wants the prompts gone opts in with a
/// client script: `interaction.block("personal_vehicle", true)`.
pub(crate) const PART_SWITCHES_ACTIONS: bool = false;
/// How often a held block is asked again.
const EVERY: Duration = Duration::from_millis(500);
/// Actions (each one id, everywhere or on one car) one resource may block.
pub(crate) const PER_RESOURCE: usize = 32;
/// Actions all resources and the parts may block together.
pub(crate) const ALL: usize = 128;
/// Claims one resource may hold.
pub(crate) const CLAIMS_PER_RESOURCE: usize = 4 * PER_RESOURCE;
/// Native calls one look may make; the rest wait for the next.
const MOST_A_LOOK: usize = 48;
/// The owner of the parts' blocks.
const PARTS: &str = "\u{0}parts";
/// Times giving one back is tried before it is given up.
const RESTORE_TRIES: u8 = 20;

/// FasterMP's own game interaction (`game_interaction`): never one of ours.
const OWN_PLAIN: u32 = 0x8646_6347;

/// The game's player actions a server most often wants gone, by our own
/// neutral names. Ids are the game's own (its player-action data).
pub(crate) const PRESETS: &[(&str, &[u32])] = &[
    // Calling, finding and towing a personal vehicle.
    ("vehicle_call", &[0x00E7_5FEE, 0x9AF2_5B12, 0x7E51_FE40]),
    // A car boot's loadout, longarms, storage, stow, remove and clear.
    ("trunk", TRUNK),
    // Both of the above: the personal vehicle's actions.
    ("personal_vehicle", &[
        0x00E7_5FEE, 0x9AF2_5B12, 0x7E51_FE40, 0x1A3D_21D8, 0xE729_8C29, 0xC325_465F, 0x28CD_1AB0, 0x021B_BFDF,
        0x285D_ACD9, 0x3BEE_FFF5, 0x4633_C228, 0x8FD8_E928, 0x9810_824C, 0xAA94_2331, 0xD848_00EA, 0xE516_B758,
    ]),
    ("rob", &[0x65F8_B695, 0xB609_31BC]),
    ("loot", &[0xD1E3_A38C]),
    ("pickup", &[0x35BF_351F, 0xA5A6_6C8F, 0xCBEA_2BF0, 0xFCF9_E410, 0xEA19_BAA0]),
    ("seat_rest", &[0x7F7B_4B54, 0x8C95_5209, 0xC1E6_D780]),
    ("order_food", &[0x9E58_5770, 0xC154_F426, 0xC77E_AB7C]),
    ("tip", &[0xC430_8FF9]),
    ("lift", &[0xF4CA_BB9A]),
    ("hold_hands", &[0x4C0F_8A00]),
    ("restrain", &[0xAC0E_A196]),
    ("talk", &[0xDCD2_ACDB]),
    ("hail", &[0x18AC_C7D2]),
    ("pick_lock", &[0xD935_E0B4]),
    ("clone_key", &[0x0E90_DF14]),
    ("revive", &[0x48D9_CA96, 0x6EBE_30C4, 0xE5F6_BCCB]),
    ("surrender", &[0x328A_DB2A]),
    ("hand_over_weapon", &[0x0BD9_4648]),
    ("photo_studio", &[0x2778_2D1E]),
    ("security_system", &[0x8784_FAD6, 0x8E57_A4CF]),
];

const TRUNK: &[u32] = &[
    0x1A3D_21D8, 0xE729_8C29, 0xC325_465F, 0x28CD_1AB0, 0x021B_BFDF, 0x285D_ACD9, 0x3BEE_FFF5, 0x4633_C228, 0x8FD8_E928,
    0x9810_824C, 0xAA94_2331, 0xD848_00EA, 0xE516_B758,
];

/// What the `block_personal_vehicles` part switches off.
pub(crate) fn personal_vehicle() -> &'static [u32] {
    preset("personal_vehicle").unwrap_or(&[])
}

pub(crate) fn preset(name: &str) -> Option<&'static [u32]> {
    PRESETS.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, ids)| *ids)
}

/// The actions a script names: a preset, or one action's id as 1 to 8 hex
/// digits (`0x` optional) or a whole number.
pub(crate) fn actions_named(text: &str) -> Option<Vec<u32>> {
    if let Some(ids) = preset(text) {
        return Some(ids.to_vec());
    }
    let hex = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")).unwrap_or(text);
    if hex.is_empty() || hex.len() > 8 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let id = u32::from_str_radix(hex, 16).ok().filter(|id| *id != 0 && *id != OWN_PLAIN)?;
    Some(vec![id])
}

pub(crate) fn action_number(n: f64) -> Option<u32> {
    let id = crate::control_actions::hash(n)?;
    (id != OWN_PLAIN).then_some(id)
}

/// One block: an action, everywhere (`None`) or on one shared car (its
/// object id).
pub(crate) type Key = (u32, Option<u32>);

/// One switch the game took: an action, everywhere (`None`) or on the
/// entity of a shared car's copy as it was then.
type Applied = (u32, Option<Guid>);

#[derive(Default)]
struct State {
    /// Each owner's claims on each block.
    claims: BTreeMap<String, BTreeMap<Key, BTreeSet<String>>>,
    /// The switches the game took for each held block.
    applied: BTreeMap<Key, Vec<Applied>>,
    /// Switches let go, still to give back (with their block), and the tries
    /// that failed.
    let_go: Vec<(Key, Applied, u8)>,
    next: Option<Instant>,
    said: bool,
    /// Where the next look starts among the held blocks.
    turn: usize,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

impl State {
    fn held(&self) -> BTreeSet<Key> {
        self.claims.values().flat_map(|k| k.keys().copied()).collect()
    }

    /// `owner`'s `claim` on `keys`, taken (`on`) or given back: whether any
    /// changed, or why it was refused (then nothing changed).
    fn block(&mut self, owner: &str, keys: &[Key], on: bool, claim: &str) -> Result<bool, &'static str> {
        if on {
            let mine = self.claims.get(owner);
            let mine_keys = mine.map_or(0, BTreeMap::len);
            let new: Vec<&Key> = keys.iter().filter(|k| !mine.is_some_and(|m| m.contains_key(k))).collect();
            if mine_keys + new.len() > PER_RESOURCE {
                return Err("too many blocked interactions for this resource");
            }
            let claims = mine.map_or(0, |m| m.values().map(BTreeSet::len).sum::<usize>());
            let more = keys.iter().filter(|k| !mine.and_then(|m| m.get(k)).is_some_and(|c| c.contains(claim))).count();
            if claims + more > CLAIMS_PER_RESOURCE {
                return Err("too many interaction block claims for this resource");
            }
            let held = self.held();
            let fresh: BTreeSet<&Key> = new.into_iter().filter(|k| !held.contains(k)).collect();
            if held.len() + fresh.len() > ALL {
                return Err("too many blocked interactions across resources");
            }
        }
        let mut changed = false;
        for key in keys {
            if on {
                let set = self.claims.entry(owner.to_owned()).or_default().entry(*key).or_default();
                changed |= set.insert(claim.to_owned());
            } else if let Some(mine) = self.claims.get_mut(owner)
                && let Some(set) = mine.get_mut(key)
            {
                changed |= set.remove(claim);
                if set.is_empty() {
                    mine.remove(key);
                }
                if mine.is_empty() {
                    self.claims.remove(owner);
                }
            }
        }
        self.settle();
        if changed && on {
            // Asked at the next tick, not half a second later.
            self.next = None;
        }
        Ok(changed)
    }

    fn release(&mut self, owner: &str) {
        self.claims.remove(owner);
        self.settle();
    }

    /// What the game took for blocks no one holds any more is to be given
    /// back; a block held again takes back what was still to give back. A
    /// block never switched gives nothing back.
    fn settle(&mut self) {
        let held = self.held();
        let gone: Vec<Key> = self.applied.keys().filter(|k| !held.contains(k)).copied().collect();
        for key in gone {
            for a in self.applied.remove(&key).unwrap_or_default() {
                self.let_go.push((key, a, 0));
            }
        }
        let let_go = std::mem::take(&mut self.let_go);
        for (key, a, tries) in let_go {
            if held.contains(&key) {
                self.took(key, a);
            } else {
                self.let_go.push((key, a, tries));
            }
        }
    }

    /// The game took the switch off of `key` as `a`.
    fn took(&mut self, key: Key, a: Applied) {
        // Still to give back from before: it is held again instead.
        self.let_go.retain(|(_, b, _)| *b != a);
        let list = self.applied.entry(key).or_default();
        if !list.contains(&a) {
            list.push(a);
        }
    }
}

/// `interaction.block`: `owner`'s `claim` on each of `actions` (on shared
/// car `car`, or everywhere).
pub(crate) fn block(owner: &str, actions: &[u32], car: Option<u32>, on: bool, claim: &str) -> Result<bool, &'static str> {
    let keys: Vec<Key> = actions.iter().map(|a| (*a, car)).collect();
    with(|s| s.block(owner, &keys, on, claim))
}

/// A resource stopped: its blocks are let go.
pub(crate) fn release(owner: &str) {
    with(|s| s.release(owner));
}

/// What became of a switch asked of the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Switched {
    /// The game took the call.
    Done,
    /// The call was not made or not taken: to try again.
    Failed,
    /// The entity it was for is gone: nothing to do.
    Gone,
}

/// The natives this needs, so the steps can be tested without a game.
trait Game {
    /// Shared car `id`'s copy in this game now.
    fn car(&mut self, id: u32) -> Option<Guid>;
    /// Asks the switch for `action`, everywhere (`None`) or on `entity`.
    fn switch(&mut self, action: u32, entity: Option<Guid>, on: bool) -> Switched;
    fn log(&mut self, text: &str);
}

struct Live<'a> {
    m: &'a Mod,
    player: Option<u64>,
    car: &'a dyn Fn(u32) -> Option<Guid>,
}

impl Game for Live<'_> {
    fn car(&mut self, id: u32) -> Option<Guid> {
        (self.car)(id)
    }
    fn switch(&mut self, action: u32, entity: Option<Guid>, on: bool) -> Switched {
        let player = *self
            .player
            .get_or_insert_with(|| self.m.call(n::GET_PLAYER_INDEX, &Args::new()).map_or(0, |r| r.0[0] & 0xFF));
        let done = match entity {
            None => {
                let args = Args::new().u64(player).hash(action).int(0).bool(on);
                self.m.call(n::_MODIFY_PLAYER_UI_PROMPT, &args).is_some()
            }
            Some(entity) => {
                if crate::world::existence(self.m, entity) == Some(false) {
                    return Switched::Gone;
                }
                let args = Args::new().u64(player).guid(entity).hash(action).int(0).bool(on);
                self.m.call(n::_MODIFY_PLAYER_UI_PROMPT_FOR_PED, &args).is_some()
            }
        };
        if done { Switched::Done } else { Switched::Failed }
    }
    fn log(&mut self, text: &str) {
        self.m.log(text);
    }
}

/// Every tick while connected: the blocks held by resources, plus the
/// personal vehicle's actions while `personal_vehicles` (the part) is on and
/// [`PART_SWITCHES_ACTIONS`], asked again every [`EVERY`]; those let go are asked back once. `car`
/// finds a shared car's copy in this game.
pub(crate) fn tick(m: &Mod, personal_vehicles: bool, car: &dyn Fn(u32) -> Option<Guid>) {
    let now = Instant::now();
    with(|s| {
        part(s, part_holds(personal_vehicles));
        let due = s.next.is_none_or(|next| now >= next);
        // Something just let go goes back at once; one that failed waits.
        if !due && !s.let_go.iter().any(|(_, _, tries)| *tries == 0) {
            return;
        }
        let mut game = Live { m, player: None, car };
        look(&mut game, s, due);
        if due {
            s.next = Some(now + EVERY);
        }
    });
}

/// On leaving a server: the part's blocks are let go (resources' stay with
/// their resources, which stop on their own). Each is given back on the
/// entity it was switched on, so a car still here needs no lookup by id; what
/// the game does not take is tried again by [`retry_restore`].
pub(crate) fn clear(m: &Mod) {
    with(|s| {
        part(s, false);
        let mut game = Live { m, player: None, car: &|_| None };
        look(&mut game, s, false);
        s.next = Some(Instant::now() + EVERY);
    });
}

/// Every tick while not connected: what leaving could not give back is
/// tried again each [`EVERY`].
pub(crate) fn retry_restore(m: &Mod) {
    let now = Instant::now();
    with(|s| {
        if s.let_go.is_empty() || s.next.is_some_and(|next| now < next) {
            return;
        }
        s.next = Some(now + EVERY);
        let mut game = Live { m, player: None, car: &|_| None };
        look(&mut game, s, true);
    });
}

/// Whether the part, on or off, holds the personal vehicle's actions.
fn part_holds(on: bool) -> bool {
    on && PART_SWITCHES_ACTIONS
}

/// The part's own claim follows the part.
fn part(s: &mut State, on: bool) {
    let held = s.claims.contains_key(PARTS);
    if on != held {
        let keys: Vec<Key> = personal_vehicle().iter().map(|a| (*a, None)).collect();
        let _ = s.block(PARTS, &keys, on, "");
    }
}

fn look(game: &mut impl Game, s: &mut State, due: bool) {
    if !s.said && !s.claims.is_empty() {
        s.said = true;
        game.log(&format!(
            "interactions: switching the game's actions off with value {OFF} (0x0F91BE31F8AE2B9E, per car 0x0658B9CA5C24C812); not proven: if a blocked action still works, interactions::OFF is the other way round"
        ));
    }
    let mut budget = MOST_A_LOOK;
    // Given back: those just let go at once, those that failed when due.
    let let_go = std::mem::take(&mut s.let_go);
    for (key, a, tries) in let_go {
        if budget == 0 || (tries > 0 && !due) {
            s.let_go.push((key, a, tries));
            continue;
        }
        budget -= 1;
        match game.switch(a.0, a.1, !OFF) {
            Switched::Done | Switched::Gone => {}
            Switched::Failed if tries + 1 >= RESTORE_TRIES => {
                game.log(&format!("interactions: the game would not take back action {:08x}: given up", a.0));
            }
            Switched::Failed => s.let_go.push((key, a, tries + 1)),
        }
    }
    if !due {
        return;
    }
    let held: Vec<Key> = s.held().into_iter().collect();
    if held.is_empty() {
        s.turn = 0;
        return;
    }
    let start = s.turn % held.len();
    let take = budget.min(held.len());
    let turn: Vec<Key> = held.iter().cycle().skip(start).take(take).copied().collect();
    for key @ (action, car) in turn {
        let entity = match car {
            None => None,
            // A car not in this game now: nothing to switch.
            Some(id) => match game.car(id) {
                Some(e) => Some(e),
                None => continue,
            },
        };
        if game.switch(action, entity, OFF) == Switched::Done {
            s.took(key, (action, entity));
        }
    }
    s.turn = start + take;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Title {
        calls: Vec<(u32, Option<Guid>, bool)>,
        said: Vec<String>,
        /// Shared cars not in this game.
        away: BTreeSet<u32>,
        /// Entities gone from the game.
        gone: Vec<Guid>,
        /// Whether the game refuses every switch.
        refuses: bool,
        /// Actions whose switch the game refuses.
        refused: BTreeSet<u32>,
    }

    /// Shared car `id`'s copy.
    fn copy(id: u32) -> Guid {
        Guid { low: u64::from(id), high: 7 }
    }

    impl Game for Title {
        fn car(&mut self, id: u32) -> Option<Guid> {
            (!self.away.contains(&id)).then(|| copy(id))
        }
        fn switch(&mut self, action: u32, entity: Option<Guid>, on: bool) -> Switched {
            if entity.is_some_and(|e| self.gone.contains(&e)) {
                return Switched::Gone;
            }
            self.calls.push((action, entity, on));
            if self.refuses || self.refused.contains(&action) { Switched::Failed } else { Switched::Done }
        }
        fn log(&mut self, text: &str) {
            self.said.push(text.to_owned());
        }
    }

    /// Presets are lists of the game's action ids, never FasterMP's own
    /// interaction; a script names a preset or one id.
    #[test]
    fn presets_and_ids() {
        for (name, ids) in PRESETS {
            assert!(!ids.is_empty() && !ids.contains(&OWN_PLAIN), "{name}");
            assert_eq!(*name, name.to_ascii_lowercase());
            assert!(ids.len() <= PER_RESOURCE, "{name} fits one resource");
        }
        assert_eq!(personal_vehicle().len(), 16);
        let call = preset("vehicle_call").unwrap();
        assert!(call.iter().chain(TRUNK).all(|id| personal_vehicle().contains(id)));
        assert_eq!(actions_named("Vehicle_Call"), Some(call.to_vec()));
        assert_eq!(actions_named("0x7E51FE40"), Some(vec![0x7E51_FE40]));
        assert_eq!(actions_named("e75fee"), Some(vec![0x00E7_5FEE]));
        for bad in ["", "0", "86466347", "123456789", "nothing_here"] {
            assert_eq!(actions_named(bad), None, "{bad}");
        }
        assert_eq!(action_number(f64::from(0x7E51_FE40_u32)), Some(0x7E51_FE40));
        assert_eq!(action_number(f64::from(OWN_PLAIN)), None);
    }

    /// Held blocks are asked with [`OFF`] each look; a block let go is asked
    /// back once; two claims hold one block until both go; the log says
    /// which value is used, once.
    #[test]
    fn blocks_are_asked_while_held_and_given_back_once() {
        let mut s = State::default();
        let mut t = Title::default();
        assert_eq!(s.block("a", &[(1, None), (2, Some(9))], true, ""), Ok(true));
        assert_eq!(s.block("a", &[(1, None)], true, "menu"), Ok(true));
        assert_eq!(s.block("a", &[(1, None)], true, "menu"), Ok(false), "already held by that claim");
        look(&mut t, &mut s, true);
        assert_eq!(t.calls, [(1, None, OFF), (2, Some(copy(9)), OFF)]);
        assert_eq!(t.said.len(), 1);
        assert!(t.said[0].contains(&format!("value {OFF}")));
        // One claim goes: still held.
        s.block("a", &[(1, None)], false, "").unwrap();
        t.calls.clear();
        look(&mut t, &mut s, false);
        assert!(t.calls.is_empty(), "nothing let go, not due");
        // The last claim goes: asked back once, then never again.
        s.block("a", &[(1, None)], false, "menu").unwrap();
        look(&mut t, &mut s, true);
        assert_eq!(t.calls, [(1, None, !OFF), (2, Some(copy(9)), OFF)]);
        t.calls.clear();
        look(&mut t, &mut s, true);
        assert_eq!(t.calls, [(2, Some(copy(9)), OFF)]);
        // Another resource's block of the same action outlives this one.
        s.block("b", &[(2, Some(9))], true, "").unwrap();
        s.release("a");
        t.calls.clear();
        look(&mut t, &mut s, false);
        assert!(t.calls.is_empty(), "b still holds it");
        s.release("b");
        look(&mut t, &mut s, false);
        assert_eq!(t.calls, [(2, Some(copy(9)), !OFF)]);
        assert_eq!(t.said.len(), 1, "said once");
    }

    /// Taking away a claim that was never held, or a block the game never
    /// took, asks the game nothing.
    #[test]
    fn nothing_never_switched_is_given_back() {
        let mut s = State::default();
        let mut t = Title::default();
        assert_eq!(s.block("a", &[(1, None)], false, ""), Ok(false));
        s.release("nobody");
        look(&mut t, &mut s, true);
        assert!(t.calls.is_empty(), "{:?}", t.calls);
        // Held, but let go before any look switched it.
        s.block("a", &[(1, None)], true, "").unwrap();
        s.block("a", &[(1, None)], false, "").unwrap();
        look(&mut t, &mut s, true);
        assert!(t.calls.is_empty(), "{:?}", t.calls);
        // Held on a car not in this game: never switched, nothing back.
        t.away.insert(4);
        s.block("a", &[(1, Some(4))], true, "").unwrap();
        look(&mut t, &mut s, true);
        s.release("a");
        look(&mut t, &mut s, true);
        assert!(t.calls.is_empty(), "{:?}", t.calls);
        // A switch the game refused is not ours to give back either.
        t.refuses = true;
        s.block("a", &[(2, None)], true, "").unwrap();
        look(&mut t, &mut s, true);
        s.release("a");
        t.calls.clear();
        look(&mut t, &mut s, true);
        assert!(t.calls.is_empty(), "{:?}", t.calls);
    }

    /// A give back the game does not take stays to do, tried again when due,
    /// until the game takes it; one for a car gone from the game is done.
    #[test]
    fn a_give_back_stays_until_the_game_takes_it_or_the_car_is_gone() {
        let mut s = State::default();
        let mut t = Title::default();
        s.block("a", &[(1, None), (2, Some(9))], true, "").unwrap();
        look(&mut t, &mut s, true);
        t.refuses = true;
        s.release("a");
        t.calls.clear();
        look(&mut t, &mut s, false);
        assert_eq!(t.calls, [(1, None, !OFF), (2, Some(copy(9)), !OFF)]);
        assert_eq!(s.let_go.len(), 2, "both kept");
        t.calls.clear();
        look(&mut t, &mut s, false);
        assert!(t.calls.is_empty(), "a failed one waits for the next due look");
        t.refuses = false;
        t.gone.push(copy(9));
        look(&mut t, &mut s, true);
        assert_eq!(t.calls, [(1, None, !OFF)], "the car is gone: nothing to give back there");
        assert!(s.let_go.is_empty());
        // One the game never takes is given up after a few tries.
        s.block("b", &[(3, None)], true, "").unwrap();
        look(&mut t, &mut s, true);
        t.refuses = true;
        s.release("b");
        for _ in 0..RESTORE_TRIES {
            look(&mut t, &mut s, true);
        }
        assert!(s.let_go.is_empty());
        assert!(t.said.iter().any(|l| l.contains("given up")), "{:?}", t.said);
    }

    /// On leaving, a car's block goes back on the copy it was switched on,
    /// though the car can no longer be found by its id.
    #[test]
    fn leaving_gives_back_on_the_entity_switched() {
        let mut s = State::default();
        let mut t = Title::default();
        s.block("a", &[(5, Some(9))], true, "").unwrap();
        look(&mut t, &mut s, true);
        t.away.insert(9);
        s.release("a");
        t.calls.clear();
        look(&mut t, &mut s, false);
        assert_eq!(t.calls, [(5, Some(copy(9)), !OFF)]);
    }

    /// A block let go and held again before it went back is still off in
    /// the game: nothing is given back.
    #[test]
    fn a_block_held_again_takes_back_its_give_back() {
        let mut s = State::default();
        let mut t = Title::default();
        s.block("a", &[(1, None)], true, "").unwrap();
        look(&mut t, &mut s, true);
        s.block("a", &[(1, None)], false, "").unwrap();
        s.block("b", &[(1, None)], true, "").unwrap();
        assert!(s.let_go.is_empty());
        t.calls.clear();
        look(&mut t, &mut s, true);
        assert_eq!(t.calls, [(1, None, OFF)]);
        s.release("b");
        t.calls.clear();
        look(&mut t, &mut s, false);
        assert_eq!(t.calls, [(1, None, !OFF)], "given back once at the end");
    }

    #[test]
    fn blocks_are_bounded() {
        let mut s = State::default();
        let many: Vec<Key> = (1..=PER_RESOURCE as u32).map(|a| (a, None)).collect();
        assert_eq!(s.block("a", &many, true, ""), Ok(true));
        assert!(s.block("a", &[(999, None)], true, "").is_err());
        assert!(s.block("a", &[(1, None)], true, "other").is_ok(), "a claim on a held block is no new block");
        // A preset too big for the room left is refused whole.
        s.release("a");
        s.block("a", &many[..PER_RESOURCE - 1], true, "").unwrap();
        let before = s.held().len();
        assert!(s.block("a", &[(500, None), (501, None)], true, "").is_err());
        assert_eq!(s.held().len(), before, "nothing of a refused block kept");
        // Across resources.
        let mut s = State::default();
        let mut owner = 0;
        while s.held().len() + PER_RESOURCE <= ALL {
            let keys: Vec<Key> = (0..PER_RESOURCE as u32).map(|a| (owner * 1000 + a + 1, None)).collect();
            s.block(&owner.to_string(), &keys, true, "").unwrap();
            owner += 1;
        }
        let room = ALL - s.held().len();
        let keys: Vec<Key> = (0..=room as u32).map(|a| (900_000 + a, None)).collect();
        assert!(s.block("last", &keys, true, "").is_err());
        assert!(s.block("last", &keys[..room], true, "").is_ok());
    }

    /// The part holds the personal vehicle's actions while on, and lets
    /// them go when off.
    #[test]
    fn the_part_follows_its_bit() {
        let mut s = State::default();
        part(&mut s, true);
        assert_eq!(s.held().len(), 16);
        let mut t = Title::default();
        look(&mut t, &mut s, true);
        assert_eq!(t.calls.len(), 16);
        assert!(t.calls.iter().all(|(_, car, on)| car.is_none() && *on == OFF));
        part(&mut s, true);
        assert_eq!(s.held().len(), 16, "once");
        part(&mut s, false);
        t.calls.clear();
        look(&mut t, &mut s, false);
        assert_eq!(t.calls.len(), 16);
        assert!(t.calls.iter().all(|(_, _, on)| *on == !OFF));
    }

    /// Until [`OFF`] is confirmed, the part leaves the game's actions alone:
    /// nothing is switched, and nothing is given back on leaving.
    #[test]
    fn the_part_leaves_the_actions_alone_for_now() {
        assert!(!PART_SWITCHES_ACTIONS);
        let mut s = State::default();
        part(&mut s, part_holds(true));
        assert!(s.held().is_empty());
        let mut t = Title::default();
        look(&mut t, &mut s, true);
        part(&mut s, part_holds(false));
        look(&mut t, &mut s, false);
        assert!(t.calls.is_empty() && t.said.is_empty(), "{:?}", t.calls);
    }

    /// More held blocks and give backs than one look's calls: the give backs
    /// go first, each once, and the blocks still held are asked after.
    #[test]
    fn held_blocks_and_give_backs_past_one_look_are_all_done() {
        let mut s = State::default();
        for owner in 0..3u32 {
            let keys: Vec<Key> = (0..PER_RESOURCE as u32).map(|a| (owner * 1000 + a + 1, None)).collect();
            s.block(&owner.to_string(), &keys, true, "").unwrap();
        }
        let mut t = Title::default();
        look(&mut t, &mut s, true);
        look(&mut t, &mut s, true);
        assert_eq!(s.applied.len(), 3 * PER_RESOURCE, "two looks switch all 96");
        // Two resources stop at once: 64 to give back, 32 still held.
        s.release("0");
        s.release("1");
        t.calls.clear();
        // Given back at once, as many as one look makes, then the rest.
        look(&mut t, &mut s, false);
        assert_eq!(t.calls.len(), MOST_A_LOOK);
        look(&mut t, &mut s, false);
        assert_eq!(t.calls.len(), 2 * PER_RESOURCE);
        let back: BTreeSet<u32> = t.calls.iter().map(|(a, ..)| *a).collect();
        assert_eq!(back.len(), 2 * PER_RESOURCE, "each given back once");
        assert!(t.calls.iter().all(|(a, _, on)| *a < 2000 && *on == !OFF), "{:?}", t.calls);
        assert!(s.let_go.is_empty());
        // The next due look asks the blocks still held, and nothing given back.
        t.calls.clear();
        look(&mut t, &mut s, true);
        assert_eq!(t.calls.len(), PER_RESOURCE);
        assert!(t.calls.iter().all(|(a, _, on)| *a > 2000 && *on == OFF), "{:?}", t.calls);
    }

    /// Give backs the game keeps refusing are tried at each due look, and the
    /// rest of each look still goes round the held blocks.
    #[test]
    fn give_backs_the_game_refuses_leave_the_held_blocks_their_turns() {
        let mut s = State::default();
        let mut t = Title::default();
        s.block("a", &[(1, None), (2, None), (3, None), (4, None)], true, "").unwrap();
        for owner in 0..3u32 {
            let keys: Vec<Key> = (0..PER_RESOURCE as u32).map(|a| (10_000 * (owner + 1) + a, None)).collect();
            s.block(&format!("b{owner}"), &keys, true, "").unwrap();
        }
        for _ in 0..3 {
            look(&mut t, &mut s, true);
        }
        assert_eq!(s.applied.len(), 4 + 3 * PER_RESOURCE);
        t.refused = BTreeSet::from([1, 2, 3, 4]);
        s.release("a");
        look(&mut t, &mut s, false);
        t.calls.clear();
        for _ in 0..3 {
            look(&mut t, &mut s, true);
        }
        let held: BTreeSet<u32> = t.calls.iter().filter(|(a, ..)| *a > 4).map(|(a, ..)| *a).collect();
        assert_eq!(held.len(), 3 * PER_RESOURCE, "three looks reach all 96 held");
        assert_eq!(t.calls.iter().filter(|(a, ..)| *a <= 4).count(), 3 * 4, "each refused one tried at each look");
        assert_eq!(s.let_go.len(), 4, "still to give back");
    }

    /// Leaving a server with a block on a car whose copy stays in the world:
    /// leaving lets the part go first (`clear`), the resource stops after,
    /// and the looks while not connected (`retry_restore`, where no car is
    /// found by its id) give the block back on the copy it was switched on,
    /// once the game takes it.
    #[test]
    fn leaving_gives_a_cars_block_back_on_the_copy_that_stays() {
        let mut s = State::default();
        let mut t = Title::default();
        s.block("a", &[(5, Some(9)), (6, None)], true, "").unwrap();
        look(&mut t, &mut s, true);
        assert_eq!(t.calls, [(5, Some(copy(9)), OFF), (6, None, OFF)]);
        // Left: no car is found by its id any more, and the part goes.
        t.away.insert(9);
        part(&mut s, false);
        t.calls.clear();
        look(&mut t, &mut s, false);
        assert!(t.calls.is_empty(), "the resource still holds its blocks");
        // A look before the resource has stopped: nothing on a car not found.
        look(&mut t, &mut s, true);
        assert_eq!(t.calls, [(6, None, OFF)]);
        // The resource stops; the game refuses at first.
        s.release("a");
        t.refuses = true;
        t.calls.clear();
        look(&mut t, &mut s, true);
        assert_eq!(t.calls, [(5, Some(copy(9)), !OFF), (6, None, !OFF)]);
        assert_eq!(s.let_go.len(), 2);
        // Taken at the next try, on the same copy; nothing more after.
        t.refuses = false;
        t.calls.clear();
        look(&mut t, &mut s, true);
        assert_eq!(t.calls, [(5, Some(copy(9)), !OFF), (6, None, !OFF)]);
        assert!(s.let_go.is_empty());
        t.calls.clear();
        look(&mut t, &mut s, true);
        assert!(t.calls.is_empty(), "{:?}", t.calls);
    }

    /// More held blocks than one look's calls: each look goes on where the
    /// last stopped, so every block is asked in turn.
    #[test]
    fn a_long_list_is_asked_in_turns() {
        let mut s = State::default();
        for owner in 0..3u32 {
            let keys: Vec<Key> = (0..PER_RESOURCE as u32).map(|a| (owner * 1000 + a + 1, None)).collect();
            s.block(&owner.to_string(), &keys, true, "").unwrap();
        }
        let mut t = Title::default();
        look(&mut t, &mut s, true);
        look(&mut t, &mut s, true);
        let asked: BTreeSet<u32> = t.calls.iter().map(|(a, ..)| *a).collect();
        assert_eq!(asked.len(), 3 * PER_RESOURCE, "two looks reach all 96");
    }
}
