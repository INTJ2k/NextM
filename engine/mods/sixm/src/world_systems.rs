//! The game's named world systems, switched on or off: by the empty
//! world's parts (ATMs, rentals, the story's other systems, personal
//! vehicles), by the server's rules for this player (`world_system.set` on
//! the server, [`apply_server`]) and by this game's resources
//! (`world_system.set` in a client script, [`set_local`]). A resource's
//! rule beats the server's, which beats a part. Each is given back when it
//! goes, and all of them when the player leaves. Also the car trunk storage
//! part (#640).
//!
//! World systems: the story (`story000`) switches 14 named world systems on
//! with native 0x6DA2FD9E44C7B556 `(name hash, on)` (title+0x3CD75A0; the
//! names are from a public decompile of the story script: "ATMs", "Rentals").
//! Ten more of its hashes are the joaat of a plain name; the two left,
//! 0x255E422A and 0x676EB230, match no name found, so no part touches them.
//! Missions switch more: "RealEstate", "PlayerVehicles",
//! "EntityInteractions" and some unnamed ones ([`larp_net::world::WORLD_SYSTEMS`];
//! a rule may name any by its hash).
//! From IDA: the handler keeps (script id, name) pairs and a set of names
//! that are on. `true` adds the calling script's pair and the name; `false`
//! takes the calling script's pair away, and the name too unless another
//! script still holds it (title+0x3CDDA00). A script that ends loses its
//! pairs the same way (title+0x18E8BE0). 0x47B44F3D493AC37E `(name)` reads
//! the set (title+0x3CE1F70). FasterMP's natives answer as the story's
//! thread, so our `false` takes the story's own pair away. The story may
//! switch a name back, so this looks twice a second. What we changed is
//! given back by switching it to what the game had before.
//!
//! Car storage uses the title's vehicle cargo switch. The loot-table override
//! alone changes future loot and leaves cargo the title already populated.
use larp_mod_api::{Args, Guid, Mod, natives as n};
use larp_net::proto::EmptyParts as P;
use larp_net::world::world_system_name;
use serde_json::Value as Json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub(crate) mod suppression;

const SWITCH: u64 = n::_SET_WORLD_SYSTEM_ENABLED;
const IS_ON: u64 = n::_IS_WORLD_SYSTEM_ENABLED;
/// The world systems the parts switch off: `(joaat(name), the parts that
/// must all be on)`. `Shops` also needs `block_shops`, so a server that
/// keeps the game's shops keeps them whole.
const PARTS: [(u32, &[u32]); 13] = [
    (0x1C7A_8485, &[P::BLOCK_ATMS]),
    (0x2C71_251F, &[P::BLOCK_RENTALS]),
    (0x3BCF_3E4C, &[P::BLOCK_WORLD_SYSTEMS, P::BLOCK_SHOPS]),
    (0xC8D9_5C91, &[P::BLOCK_WORLD_SYSTEMS]),
    (0x9559_B6BD, &[P::BLOCK_WORLD_SYSTEMS]),
    (0xBD25_851A, &[P::BLOCK_WORLD_SYSTEMS]),
    (0x47D1_9306, &[P::BLOCK_WORLD_SYSTEMS]),
    (0x602F_31AB, &[P::BLOCK_WORLD_SYSTEMS]),
    (0x9E20_C73C, &[P::BLOCK_WORLD_SYSTEMS]),
    (0xD52D_0355, &[P::BLOCK_WORLD_SYSTEMS]),
    (0xACEB_78B8, &[P::BLOCK_WORLD_SYSTEMS]),
    (0x84ED_18E1, &[P::BLOCK_WORLD_SYSTEMS]),
    (0xC7C9_27AF, &[P::BLOCK_PERSONAL_VEHICLES]),
];
/// The title uses this switch when preparing a vehicle without stock cargo.
const DISABLE_CARGO: u64 = n::_SET_VEHICLE_STOCK_CARGO_DISABLED;
const RESOLVE_VEHICLE: usize = 0x00D3_5050;
const VEHICLE_FLAGS: usize = 0x000F_7490;
const STOCK_CARGO_DISABLED: u8 = 0x08;
const EVERY: Duration = Duration::from_millis(500);
/// Cars emptied in one look; the rest wait for the next.
const MOST_AT_ONCE: usize = 32;
/// Looks after leaving a server that still try to give back what we
/// switched (one each [`EVERY`]: ten seconds), before giving up.
const RESTORE_LOOKS: u32 = 20;
/// Rules one resource may keep (`world_system.set` in a client script).
pub(crate) const PER_RESOURCE: usize = 32;
/// Systems one look may touch: the rest wait for the next.
const MOST_A_LOOK: usize = 64;

/// What one named system has had from us.
#[derive(Default)]
struct Held {
    /// What the game had before we first switched it: it goes back to that
    /// when no rule wants it any more. `None`: we hold nothing.
    was: Option<bool>,
    switched: u32,
    said_stuck: bool,
    said_refused: bool,
}

#[derive(Default)]
struct State {
    next: Option<Instant>,
    /// What every rule wants of each system, then car storage.
    wants: (BTreeMap<u32, bool>, bool),
    systems: BTreeMap<u32, Held>,
    said_unreadable: bool,
    /// Looks left to give back what's still switched after leaving.
    restore_left: u32,
    /// Systems read once while a rule wanted them off (an already-off one
    /// is said once).
    read_wanted_off: HashSet<u32>,
    /// With more systems than one look takes: the last one the last look
    /// took, so the next goes on after it.
    cursor: Option<u32>,
    storage: CarStorage,
}

#[derive(Default)]
struct CarStorage {
    // true for vehicles whose cargo flag we changed and have to restore.
    done: HashMap<Guid, bool>,
    cursor: usize,
    disabled: u32,
    said_unsupported: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// The server's rules for this player ([`larp_net::world::WORLD_SYSTEMS_EVENT`]).
static SERVER: Mutex<BTreeMap<u32, bool>> = Mutex::new(BTreeMap::new());
/// This game's resources' rules, by resource.
static LOCAL: Mutex<BTreeMap<String, BTreeMap<u32, bool>>> = Mutex::new(BTreeMap::new());

/// The natives this needs, so the steps can be tested without a game.
trait Game {
    fn is_on(&mut self, name: u32) -> Option<bool>;
    /// Whether the call was made (`false`: the game refused it).
    fn switch(&mut self, name: u32, on: bool) -> bool;
    fn log(&mut self, text: &str);
}

struct Live<'a>(&'a Mod);

impl Game for Live<'_> {
    fn is_on(&mut self, name: u32) -> Option<bool> {
        self.0.call(IS_ON, &Args::new().hash(name)).map(|r| r.bool())
    }
    fn switch(&mut self, name: u32, on: bool) -> bool {
        self.0.call(SWITCH, &Args::new().hash(name).bool(on)).is_some()
    }
    fn log(&mut self, text: &str) {
        self.0.log(text);
    }
}

/// Whether the game reads `system` as on now (`world_system.get` in a
/// client script); `None` when it can't be read.
pub(crate) fn read(m: &Mod, system: u32) -> Option<bool> {
    Live(m).is_on(system)
}

/// The server's rules for this player, as its event carries them: they
/// replace the ones before.
pub(crate) fn apply_server(args: &[Json]) {
    let rules = args.first().map(larp_net::world::world_systems_read).unwrap_or_default();
    *SERVER.lock().unwrap_or_else(|e| e.into_inner()) = rules;
}

/// Sets (`Some`) or takes away (`None`) resource `owner`'s rule for
/// `system` in this game. Whether it changed, or why it was refused.
pub(crate) fn set_local(owner: &str, system: u32, on: Option<bool>) -> Result<bool, &'static str> {
    let mut local = LOCAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(on) = on else {
        let Some(rules) = local.get_mut(owner) else { return Ok(false) };
        let had = rules.remove(&system).is_some();
        if rules.is_empty() {
            local.remove(owner);
        }
        return Ok(had);
    };
    let rules = local.entry(owner.to_owned()).or_default();
    if !rules.contains_key(&system) && rules.len() >= PER_RESOURCE {
        return Err("a resource keeps at most 32 world system rules");
    }
    Ok(rules.insert(system, on) != Some(on))
}

/// A resource stopped: its rules go (the next look gives back what they
/// switched).
pub(crate) fn release(owner: &str) {
    LOCAL.lock().unwrap_or_else(|e| e.into_inner()).remove(owner);
}

/// Every tick while connected: whether each part ([`P`] bit) is on (all
/// false outside an empty world in free roam), and whether this is free
/// roam (the server's and resources' rules apply only there: the story
/// switches its own).
pub(crate) fn tick(m: &Mod, free: bool, part: impl Fn(u32) -> bool) {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let s = guard.get_or_insert_with(State::default);
    let car_storage = part(P::BLOCK_CAR_STORAGE);
    let mut systems_wanted = want(&part);
    if free {
        let server = SERVER.lock().unwrap_or_else(|e| e.into_inner());
        let local = LOCAL.lock().unwrap_or_else(|e| e.into_inner());
        overlay(&mut systems_wanted, &server, &local);
    }
    let now = Instant::now();
    if s.wants.0 == systems_wanted && s.wants.1 == car_storage && s.next.is_some_and(|next| now < next) {
        return;
    }
    s.next = Some(now + EVERY);
    s.wants = (systems_wanted.clone(), car_storage);
    s.restore_left = 0;
    systems(&mut Live(m), s, &systems_wanted);
    if car_storage {
        empty_new_cars(m, &mut s.storage);
    } else {
        s.storage.restore(m);
    }
}

/// The server's rules over the parts' wants, then each resource's over
/// those (in resource name order: two resources naming one system, the
/// later name wins).
fn overlay(wants: &mut BTreeMap<u32, bool>, server: &BTreeMap<u32, bool>, local: &BTreeMap<String, BTreeMap<u32, bool>>) {
    wants.extend(server.iter().map(|(k, v)| (*k, *v)));
    for rules in local.values() {
        wants.extend(rules.iter().map(|(k, v)| (*k, *v)));
    }
}

/// On leaving a server: what we switched goes back. What the game doesn't
/// give back yet is tried again by [`retry_restore`]. The server's rules go.
pub(crate) fn clear(m: &Mod) {
    SERVER.lock().unwrap_or_else(|e| e.into_inner()).clear();
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = guard.as_mut() {
        left(&mut Live(m), s);
        s.storage.restore(m);
        s.next = Some(Instant::now() + EVERY);
        s.wants = Default::default();
    }
}

/// Every tick while not connected: a few more looks to give back what
/// leaving couldn't, so story mode or the next server doesn't keep a stock
/// system switched.
pub(crate) fn retry_restore(m: &Mod) {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = guard.as_mut().filter(|s| s.restore_left > 0) else { return };
    let now = Instant::now();
    if s.next.is_some_and(|next| now < next) {
        return;
    }
    s.next = Some(now + EVERY);
    retry(&mut Live(m), s);
}

/// Whether we still hold a system switched.
fn holding(s: &State) -> bool {
    s.systems.values().any(|held| held.was.is_some())
}

/// Leaving: give everything back, and if some is still switched, keep looking.
fn left(game: &mut impl Game, s: &mut State) {
    systems(game, s, &BTreeMap::new());
    s.restore_left = if holding(s) { RESTORE_LOOKS } else { 0 };
}

/// One look after leaving.
fn retry(game: &mut impl Game, s: &mut State) {
    systems(game, s, &BTreeMap::new());
    if !holding(s) {
        s.restore_left = 0;
        game.log("world systems: every world system switched is back on after leaving, or as the game had it");
        return;
    }
    s.restore_left -= 1;
    if s.restore_left == 0 {
        let names: Vec<String> = s.systems.iter().filter(|(_, held)| held.was.is_some()).map(|(h, _)| world_system_name(*h)).collect();
        game.log(&format!(
            "world systems: gave up giving back the game's world systems {} after leaving: they stay so until the story switches them or another server's look gives them back",
            names.join(", ")
        ));
    }
}

/// The systems one look takes of `keys` (sorted): all when they fit, else
/// [`MOST_A_LOOK`] going on after `cursor`, round and round, so every rule
/// and every give back has its turn.
fn turn(keys: &[u32], cursor: &mut Option<u32>) -> Vec<u32> {
    if keys.len() <= MOST_A_LOOK {
        *cursor = None;
        return keys.to_vec();
    }
    let start = cursor.map_or(0, |c| keys.partition_point(|k| *k <= c)) % keys.len();
    let out: Vec<u32> = keys.iter().cycle().skip(start).take(MOST_A_LOOK).copied().collect();
    *cursor = out.last().copied();
    out
}

/// Which systems the parts on want off.
fn want(part: &impl Fn(u32) -> bool) -> BTreeMap<u32, bool> {
    PARTS.iter().filter(|(_, parts)| parts.iter().all(|bit| part(*bit))).map(|(hash, _)| (*hash, false)).collect()
}

fn word(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

fn systems(game: &mut impl Game, s: &mut State, wants: &BTreeMap<u32, bool>) {
    let held: Vec<u32> = s.systems.iter().filter(|(_, h)| h.was.is_some()).map(|(k, _)| *k).collect();
    let mut keys: Vec<u32> = wants.keys().copied().chain(held).collect();
    keys.sort_unstable();
    keys.dedup();
    for hash in turn(&keys, &mut s.cursor) {
        let want = wants.get(&hash).copied();
        let held = s.systems.entry(hash).or_default();
        let Some(on) = game.is_on(hash) else {
            if !s.said_unreadable {
                s.said_unreadable = true;
                game.log("world systems: can't read the game's world systems (yet): they stay as they are until it can");
            }
            continue;
        };
        let name = world_system_name(hash);
        if want == Some(false) && s.read_wanted_off.insert(hash) && !on {
            game.log(&format!("empty world: the game's world system {name} already off ({hash:08x})"));
        }
        match want {
            Some(w) if on != w => {
                game.switch(hash, w);
                if held.was.is_none() {
                    held.was = Some(on);
                }
                held.switched += 1;
                if game.is_on(hash) == Some(on) {
                    if !held.said_stuck {
                        held.said_stuck = true;
                        let why = if w { "the game keeps it off" } else { "another script holds it" };
                        game.log(&format!(
                            "world systems: the game's world system {name} ({hash:08x}) is still {} after switching it {}: {why}",
                            word(on),
                            word(w)
                        ));
                    }
                } else if held.was == Some(w) {
                    // Switched back to what the game had: nothing to give back.
                    *held = Held::default();
                } else if held.switched == 1 {
                    game.log(&format!("world systems: the game's world system {name} switched {} ({hash:08x})", word(w)));
                } else if held.switched.is_power_of_two() {
                    game.log(&format!(
                        "world systems: the story switched the game's world system {name} {} again: {} again ({} times)",
                        word(on),
                        word(w),
                        held.switched
                    ));
                }
            }
            // As wanted already.
            Some(_) => {}
            // No rule: what we switched goes back; the receipt is kept
            // until the game reads it as it was.
            None => {
                let Some(was) = held.was else { continue };
                if on == was {
                    *held = Held::default();
                } else if game.switch(hash, was) && game.is_on(hash) == Some(was) {
                    *held = Held::default();
                    game.log(&format!("world systems: the game's world system {name} switched back {}", word(was)));
                } else if !held.said_refused {
                    held.said_refused = true;
                    game.log(&format!("world systems: the game's world system {name} ({hash:08x}) isn't back {} yet: trying again", word(was)));
                }
            }
        }
    }
    s.systems.retain(|_, h| h.was.is_some());
}

fn cargo_supported() -> bool {
    [
        (0x04A7_F960, &[0x56, 0x57, 0x48, 0x83, 0xec, 0x38, 0x83, 0x79, 0x10, 0, 0x48, 0x89, 0xce][..]),
        (0x04AB_BAE6, &[0xe8, 0x15, 0x27, 0x26, 0xff, 0x48, 0x89, 0xd8, 0xb9, 0xff, 0xf7, 0xff, 0xff, 0x23, 0x48, 0x14]),
        (RESOLVE_VEHICLE, &[0x56, 0x48, 0x83, 0xec, 0x20, 0xe8, 0x76, 0x22]),
        (VEHICLE_FLAGS + 0x24, &[0x44, 0x0f, 0xb6, 0x42, 0x77, 0x41, 0x81, 0xf8, 0xff, 0, 0, 0]),
    ]
    .into_iter()
    .all(|(rva, bytes)| crate::pool::matches_code(rva, bytes))
}

fn cargo_disabled(car: Guid) -> Option<bool> {
    crate::pool::with_native_lock(|base| {
        // SAFETY: cargo_supported verified the title's vehicle GUID resolver
        // and its component getter. The title's lock protects the reads.
        let (resolve, flags): (extern "win64" fn(&Guid) -> usize, extern "win64" fn(u32) -> usize) = unsafe {
            (std::mem::transmute(base + RESOLVE_VEHICLE), std::mem::transmute(base + VEHICLE_FLAGS))
        };
        let vehicle = resolve(&car);
        let mut handle = [0; 4];
        if vehicle == 0 || !crate::pool::copy(vehicle + 0x9c, &mut handle) {
            return None;
        }
        let component = flags(u32::from_le_bytes(handle));
        let mut flag = [0];
        (component != 0 && crate::pool::copy(component + 0x15, &mut flag))
            .then(|| flag[0] & STOCK_CARGO_DISABLED != 0)
    })?
}

fn empty_new_cars(m: &Mod, storage: &mut CarStorage) {
    if !cargo_supported() {
        if !storage.said_unsupported {
            storage.said_unsupported = true;
            m.log("empty world: stock vehicle cargo switch unavailable on this title");
        }
        return;
    }
    let Some(cars) = crate::pool::vehicle_snapshot() else { return };
    let before = storage.disabled;
    storage.scan(&cars, |car| {
        if cargo_disabled(car)? {
            return Some(false);
        }
        m.call(DISABLE_CARGO, &Args::new().guid(car).bool(true))?;
        cargo_disabled(car)?.then_some(true)
    });
    if before.leading_zeros() != storage.disabled.leading_zeros() {
        m.log(&format!("empty world: confirmed stock cargo disabled on {} vehicles", storage.disabled));
    }
}

impl CarStorage {
    fn scan(&mut self, cars: &[Guid], mut disable: impl FnMut(Guid) -> Option<bool>) {
        let pool: std::collections::HashSet<_> = cars.iter().collect();
        self.done.retain(|car, _| pool.contains(car));
        if cars.is_empty() {
            self.cursor = 0;
            return;
        }
        self.cursor %= cars.len();
        let mut tried = 0;
        // Continue where the last scan ended so cars whose components are
        // still loading cannot prevent the rest of the pool being checked.
        for _ in 0..cars.len() {
            let car = cars[self.cursor];
            self.cursor = (self.cursor + 1) % cars.len();
            if self.done.contains_key(&car) {
                continue;
            }
            if let Some(changed) = disable(car) {
                self.done.insert(car, changed);
                self.disabled = self.disabled.saturating_add(u32::from(changed));
            }
            tried += 1;
            if tried == MOST_AT_ONCE {
                break;
            }
        }
    }

    fn restore(&mut self, m: &Mod) {
        if self.disabled != 0 && cargo_supported() {
            for (&car, &changed) in &self.done {
                if changed && cargo_disabled(car) == Some(true) {
                    m.call(DISABLE_CARGO, &Args::new().guid(car).bool(false));
                }
            }
        }
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The handler's bookkeeping as IDA shows it, with the story holding
    /// the names it switched on.
    #[derive(Default)]
    struct Title {
        /// (script, name) pairs.
        pairs: Vec<(u32, u32)>,
        on: HashSet<u32>,
        calls: Vec<(u32, bool)>,
        said: Vec<String>,
        unreadable: bool,
        /// The game refuses the switch native (outside a tick, say).
        refuses: bool,
    }
    const STORY: u32 = 7;
    const OTHER: u32 = 9;
    const ATMS: u32 = PARTS[0].0;
    const RENTALS: u32 = PARTS[1].0;
    const CARS: u32 = 0xC7C9_27AF;

    /// What `tick` asks for with these parts on (`block_shops` always on).
    fn off(atms: bool, rentals: bool, world: bool) -> BTreeMap<u32, bool> {
        let on = [(atms, P::BLOCK_ATMS), (rentals, P::BLOCK_RENTALS), (world, P::BLOCK_WORLD_SYSTEMS)]
            .iter()
            .filter(|(on, _)| *on)
            .fold(P::BLOCK_SHOPS, |bits, (_, bit)| bits | bit);
        want(&|bit| P(on).has(bit))
    }

    impl Title {
        fn switch_as(&mut self, script: u32, name: u32, on: bool) {
            let had = self.pairs.contains(&(script, name));
            if on && !had {
                self.pairs.push((script, name));
                self.on.insert(name);
            } else if !on && had {
                self.pairs.retain(|p| *p != (script, name));
                if !self.pairs.iter().any(|p| p.1 == name) {
                    self.on.remove(&name);
                }
            }
        }
    }

    impl Game for Title {
        fn is_on(&mut self, name: u32) -> Option<bool> {
            (!self.unreadable).then(|| self.on.contains(&name))
        }
        fn switch(&mut self, name: u32, on: bool) -> bool {
            if self.refuses {
                return false;
            }
            self.calls.push((name, on));
            self.switch_as(STORY, name, on);
            true
        }
        fn log(&mut self, text: &str) {
            self.said.push(text.to_owned());
        }
    }

    #[test]
    fn atms_and_rentals_go_off_stay_off_and_come_back() {
        let mut t = Title::default();
        t.switch_as(STORY, ATMS, true);
        t.switch_as(STORY, RENTALS, true);
        let mut s = State::default();
        // Outside an empty world nothing is called at all.
        systems(&mut t, &mut s, &off(false, false, false));
        assert!(t.calls.is_empty() && t.said.is_empty());
        systems(&mut t, &mut s, &off(true, false, false));
        assert_eq!(t.calls, [(ATMS, false)]);
        assert!(!t.on.contains(&ATMS) && t.on.contains(&RENTALS), "only the ATMs part is on");
        assert!(t.said[0].contains("world system ATMs switched off (1c7a8485)"));
        systems(&mut t, &mut s, &off(true, false, false));
        assert_eq!(t.calls.len(), 1, "already off: nothing more");
        // The story switches them on again: off again.
        t.switch_as(STORY, ATMS, true);
        systems(&mut t, &mut s, &off(true, true, false));
        assert_eq!(t.calls[1..], [(ATMS, false), (RENTALS, false)]);
        assert!(t.said.iter().any(|l| l.contains("on again: off again (2 times)")));
        assert!(t.on.is_empty());
        // The parts go off (or the player leaves): both come back.
        systems(&mut t, &mut s, &off(false, false, false));
        assert_eq!(t.calls[3..], [(ATMS, true), (RENTALS, true)]);
        assert!(t.on.contains(&ATMS) && t.on.contains(&RENTALS));
        let calls = t.calls.len();
        systems(&mut t, &mut s, &off(false, false, false));
        assert_eq!(t.calls.len(), calls, "nothing held: nothing to give back");
    }

    #[test]
    fn a_name_another_script_holds_is_said_once_and_one_never_on_is_left() {
        let mut t = Title::default();
        t.switch_as(STORY, ATMS, true);
        t.switch_as(OTHER, ATMS, true);
        let mut s = State::default();
        systems(&mut t, &mut s, &off(true, true, false));
        systems(&mut t, &mut s, &off(true, true, false));
        assert_eq!(t.calls, [(ATMS, false), (ATMS, false)], "tried each look; rentals never on: untouched");
        assert_eq!(t.said.iter().filter(|l| l.contains("another script holds it")).count(), 1);
        let mut t = Title { unreadable: true, ..Title::default() };
        systems(&mut t, &mut s, &off(true, true, false));
        assert!(t.calls.is_empty());
        assert_eq!(t.said.len(), 1, "unreadable is said once for both");
    }

    #[test]
    fn a_refused_restore_keeps_its_receipt_and_is_tried_again() {
        let mut t = Title::default();
        t.switch_as(STORY, ATMS, true);
        let mut s = State::default();
        systems(&mut t, &mut s, &off(true, false, false));
        assert!(!t.on.contains(&ATMS));
        t.refuses = true;
        systems(&mut t, &mut s, &off(false, false, false));
        systems(&mut t, &mut s, &off(false, false, false));
        assert!(s.systems[&ATMS].was.is_some(), "not given back: the receipt stays");
        assert_eq!(t.said.iter().filter(|l| l.contains("isn't back on yet")).count(), 1);
        t.refuses = false;
        systems(&mut t, &mut s, &off(false, false, false));
        assert!(t.on.contains(&ATMS) && !s.systems.contains_key(&ATMS));
        assert!(t.said.last().unwrap().contains("ATMs switched back on"));
    }

    #[test]
    fn what_leaving_couldnt_give_back_is_retried_then_given_up() {
        let mut t = Title::default();
        t.switch_as(STORY, ATMS, true);
        t.switch_as(STORY, RENTALS, true);
        let mut s = State::default();
        systems(&mut t, &mut s, &off(true, true, false));
        // Leaving while the game can't be read: both stay held, retries start.
        t.unreadable = true;
        left(&mut t, &mut s);
        assert_eq!(s.restore_left, RESTORE_LOOKS);
        retry(&mut t, &mut s);
        assert_eq!(s.restore_left, RESTORE_LOOKS - 1);
        // Readable again: given back, and the retries stop.
        t.unreadable = false;
        retry(&mut t, &mut s);
        assert!(t.on.contains(&ATMS) && t.on.contains(&RENTALS));
        assert_eq!(s.restore_left, 0);
        assert!(t.said.last().unwrap().contains("back on after leaving"));
        // A game that refuses for good: a bounded number of looks, then a log line.
        let mut t = Title::default();
        t.switch_as(STORY, ATMS, true);
        let mut s = State::default();
        systems(&mut t, &mut s, &off(true, false, false));
        t.refuses = true;
        left(&mut t, &mut s);
        for _ in 0..RESTORE_LOOKS {
            retry(&mut t, &mut s);
        }
        assert_eq!(s.restore_left, 0);
        assert!(t.said.last().unwrap().contains("gave up giving back the game's world systems ATMs"));
        // Nothing held when leaving: no retries at all.
        let mut s = State::default();
        left(&mut Title::default(), &mut s);
        assert_eq!(s.restore_left, 0);
    }

    #[test]
    fn each_part_system_is_a_known_one() {
        for (hash, _) in PARTS {
            assert!(larp_net::world::WORLD_SYSTEMS.iter().any(|(_, h)| *h == hash), "{hash:08x}");
        }
        for (name, hash) in larp_net::world::WORLD_SYSTEMS {
            assert_eq!(crate::script_markers::joaat(name), hash, "{name}");
        }
    }

    #[test]
    fn shops_go_off_only_with_block_shops_too() {
        let shops = 0x3BCF_3E4C;
        let wants = |bits: u32| want(&|bit| P(bits).has(bit));
        assert_eq!(wants(P::BLOCK_WORLD_SYSTEMS | P::BLOCK_SHOPS).get(&shops), Some(&false));
        let kept = wants(P::BLOCK_WORLD_SYSTEMS);
        assert!(!kept.contains_key(&shops), "a server that keeps the game's shops keeps them whole");
        assert_eq!(kept.len(), 9, "the other world systems still go");
        assert!(!wants(P::BLOCK_SHOPS).contains_key(&shops));
        assert_eq!(wants(P::BLOCK_ATMS), BTreeMap::from([(ATMS, false)]));
        assert_eq!(wants(P::BLOCK_PERSONAL_VEHICLES), BTreeMap::from([(CARS, false)]));
    }

    #[test]
    fn the_world_systems_part_switches_the_other_ten_and_gives_them_back() {
        let mut t = Title::default();
        for (hash, _) in PARTS {
            t.switch_as(STORY, hash, true);
        }
        let mut s = State::default();
        systems(&mut t, &mut s, &off(false, false, true));
        let mut world: Vec<(u32, bool)> = PARTS[2..12].iter().map(|(hash, _)| (*hash, false)).collect();
        world.sort_unstable();
        assert_eq!(t.calls, world, "ATMs, rentals and personal vehicles are their own parts");
        assert_eq!(t.on, HashSet::from([ATMS, RENTALS, CARS]));
        assert!(t.said.iter().any(|l| l.contains("world system Shops switched off (3bcf3e4c)")));
        // Each part goes off on its own: the ATMs part on, the world systems part off.
        systems(&mut t, &mut s, &off(true, false, false));
        let mut back: Vec<(u32, bool)> = PARTS[2..12].iter().map(|(hash, _)| (*hash, true)).collect();
        back.push((ATMS, false));
        back.sort_unstable();
        assert_eq!(t.calls[10..], back);
        assert_eq!(t.on.len(), 12);
        assert!(!t.on.contains(&ATMS));
    }

    /// The server's rules beat the parts and a resource's beat the
    /// server's; a rule may switch a system on, and taking it away gives the
    /// system back to what the game had, on or off.
    #[test]
    fn rules_switch_either_way_and_give_back_what_the_game_had() {
        let mut t = Title::default();
        t.switch_as(STORY, ATMS, true);
        let mut s = State::default();
        let parts = want(&|bit| bit == P::BLOCK_ATMS || bit == P::BLOCK_PERSONAL_VEHICLES);
        // The server lets ATMs stay, a resource switches personal vehicles on.
        let server = BTreeMap::from([(ATMS, true), (RENTALS, false)]);
        let local = BTreeMap::from([("jobs".to_owned(), BTreeMap::from([(CARS, true)]))]);
        let mut wants = parts.clone();
        overlay(&mut wants, &server, &local);
        assert_eq!(wants, BTreeMap::from([(ATMS, true), (RENTALS, false), (CARS, true)]));
        systems(&mut t, &mut s, &wants);
        assert_eq!(t.calls, [(CARS, true)], "ATMs on already, rentals never on");
        assert!(t.on.contains(&CARS));
        assert!(t.said.iter().any(|l| l.contains("world system PlayerVehicles switched on (c7c927af)")));
        // The resource's rule goes: the part's off; then no rule: as it was (off).
        let mut wants = parts.clone();
        overlay(&mut wants, &server, &BTreeMap::new());
        systems(&mut t, &mut s, &wants);
        assert_eq!(t.calls[1..], [(CARS, false)]);
        assert!(!s.systems.contains_key(&CARS), "back to what the game had: nothing held");
        systems(&mut t, &mut s, &BTreeMap::new());
        assert_eq!(t.calls.len(), 2, "ATMs were never switched: nothing to give back");
        // An unnamed system goes by its hash.
        systems(&mut t, &mut s, &BTreeMap::from([(0xA696_09A4, true)]));
        assert!(t.said.last().unwrap().contains("world system a69609a4 switched on"));
        left(&mut t, &mut s);
        assert!(!t.on.contains(&0xA696_09A4) && s.restore_left == 0);
    }

    /// More rules than one look takes: each look goes on where the last
    /// stopped, so rules and give backs past the first ones are reached.
    #[test]
    fn every_rule_has_its_turn_when_there_are_many() {
        let mut t = Title::default();
        let mut s = State::default();
        let many: BTreeMap<u32, bool> = (1..=150u32).map(|h| (h, true)).collect();
        for _ in 0..3 {
            systems(&mut t, &mut s, &many);
        }
        let switched: HashSet<u32> = t.calls.iter().map(|(h, _)| *h).collect();
        assert_eq!(switched.len(), 150, "three looks of 64 reach all 150");
        // All taken away: every one is given back, again in turns.
        t.calls.clear();
        for _ in 0..3 {
            systems(&mut t, &mut s, &BTreeMap::new());
        }
        assert!(t.on.is_empty(), "{} still on", t.on.len());
        assert!(s.systems.values().all(|h| h.was.is_none()));
        // A rule added above the first ones is reached by the next looks.
        let mut more = many.clone();
        more.insert(0xFFFF_FFF0, true);
        t.calls.clear();
        for _ in 0..3 {
            systems(&mut t, &mut s, &more);
        }
        assert!(t.calls.contains(&(0xFFFF_FFF0, true)));
        assert_eq!(turn(&[1, 2, 3], &mut Some(2)), [1, 2, 3], "all at once when they fit");
    }

    /// Rules and give backs together past one look: the turns go round both,
    /// so each system no rule wants any more is given back, each new rule is
    /// switched, and the systems still wanted are left as they are.
    #[test]
    fn rules_and_give_backs_past_one_look_share_the_turns() {
        let mut t = Title::default();
        let mut s = State::default();
        let first: BTreeMap<u32, bool> = (1..=100u32).map(|h| (h, true)).collect();
        for _ in 0..2 {
            systems(&mut t, &mut s, &first);
        }
        assert_eq!(t.on.len(), 100, "two looks of 64 switch all 100");
        // Half of them go and as many new ones come: 150 systems to look at.
        let then: BTreeMap<u32, bool> = (51..=150u32).map(|h| (h, true)).collect();
        t.calls.clear();
        for _ in 0..3 {
            systems(&mut t, &mut s, &then);
        }
        let mut calls = t.calls.clone();
        calls.sort_unstable();
        let expected: Vec<(u32, bool)> = (1..=50).map(|h| (h, false)).chain((101..=150).map(|h| (h, true))).collect();
        assert_eq!(calls, expected, "each given back or switched once, the kept ones untouched");
        assert_eq!(t.on, (51..=150).collect::<HashSet<u32>>());
        assert!(s.systems.keys().copied().eq(51..=150), "only what is switched now is held");
    }

    /// Leaving with more held than one look takes: what the first look does
    /// not give back, the retries do, in turns, and they stop once all is.
    #[test]
    fn leaving_with_more_held_than_one_look_gives_all_back_in_turns() {
        let mut t = Title::default();
        let mut s = State::default();
        let many: BTreeMap<u32, bool> = (1..=150u32).map(|h| (h, true)).collect();
        for _ in 0..3 {
            systems(&mut t, &mut s, &many);
        }
        assert_eq!(t.on.len(), 150);
        left(&mut t, &mut s);
        assert_eq!(s.restore_left, RESTORE_LOOKS, "still held after one look");
        retry(&mut t, &mut s);
        retry(&mut t, &mut s);
        assert!(t.on.is_empty(), "{} still on", t.on.len());
        assert_eq!(s.restore_left, 0);
        assert!(t.said.last().unwrap().contains("back on after leaving"));
    }

    /// A resource's rules are bounded and go when it stops.
    #[test]
    fn local_rules_are_bounded_and_released() {
        let owner = "world-systems-test";
        assert_eq!(set_local(owner, ATMS, Some(false)), Ok(true));
        assert_eq!(set_local(owner, ATMS, Some(false)), Ok(false), "no change");
        for i in 1..PER_RESOURCE as u32 {
            set_local(owner, i, Some(true)).unwrap();
        }
        assert!(set_local(owner, 999_999, Some(true)).is_err());
        assert_eq!(set_local(owner, ATMS, None), Ok(true));
        assert!(set_local(owner, 999_999, Some(true)).is_ok());
        release(owner);
        assert!(!LOCAL.lock().unwrap().contains_key(owner));
        assert_eq!(set_local(owner, ATMS, None), Ok(false));
    }

    #[test]
    fn the_servers_rules_replace_the_last() {
        apply_server(&[serde_json::json!({"c7c927af": false, "1c7a8485": true})]);
        assert_eq!(*SERVER.lock().unwrap(), BTreeMap::from([(CARS, false), (ATMS, true)]));
        apply_server(&[serde_json::json!({})]);
        assert!(SERVER.lock().unwrap().is_empty());
    }

    #[test]
    fn each_car_is_emptied_once_a_few_at_a_time() {
        let car = |low| Guid { low, high: 1 };
        let mut storage = CarStorage::default();
        let pool: Vec<Guid> = (1..=40).map(car).collect();
        storage.scan(&pool, |_| Some(true));
        assert_eq!(storage.done.len(), MOST_AT_ONCE);
        storage.scan(&pool, |g| {
            assert!(g.low >= 33);
            Some(true)
        });
        assert_eq!(storage.done.len(), pool.len());
        storage.scan(&pool, |_| panic!("a car already emptied was tried again"));
        // Cars that left the pool are forgotten; a new one is emptied.
        storage.scan(&[car(1), car(41)], |g| {
            assert_eq!(g, car(41));
            Some(true)
        });
        assert_eq!(storage.done.len(), 2);
    }

    #[test]
    fn unconfirmed_cars_are_retried_without_starving_later_cars() {
        let pool: Vec<_> = (1..=40).map(|low| Guid { low, high: 1 }).collect();
        let mut storage = CarStorage::default();
        storage.scan(&pool, |_| None);
        assert_eq!(storage.disabled, 0);
        assert!(storage.done.is_empty());
        let mut first = None;
        storage.scan(&pool, |g| {
            first.get_or_insert(g);
            Some(g.low != 33)
        });
        assert_eq!(first, Some(pool[MOST_AT_ONCE]));
        storage.scan(&pool, |_| Some(true));
        assert_eq!(storage.done.len(), pool.len());
        assert_eq!(storage.done[&pool[32]], false);
        assert_eq!(storage.disabled as usize, pool.len() - 1);
    }
}
