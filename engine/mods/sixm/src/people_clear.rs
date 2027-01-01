//! `peds.clear_area(radius, at?)`: takes away the game's own people around a spot,
//! as `car.clear_street` does for its cars: the residents of a house a player now
//! owns, the people in a shop a script runs itself. Never a player (ours or
//! another's), a person the server shares, one sixm made, or one a resource placed
//! (`peds.place`, the server's people, race organizers).
//!
//! Every game makes such people itself, so the server never sees them: only
//! each player's own game can take them away.

use larp_mod_api::{Guid, Mod, Vector3, game};

/// The farthest it reaches, in metres.
pub(crate) const REACH: f32 = 50.0;
/// The most it takes away in one call.
pub(crate) const MOST: usize = 16;

/// Nobody this close to our player is touched: a character creator or a
/// ped menu shows the player's new look on a person of the game's standing
/// where the player stands, who then becomes the player (seen 2026-12-21:
/// `peds.hide_area` took that person, and the player came out unseen and held).
const NEAR_ME: f32 = 3.0;

/// The people resources placed (`peds.place`, server people, race organizers): never the game's own,
/// so never cleared or hidden (seen 2026-12-21: a housing script's maid, placed in the house it keeps
/// clear, was hidden as soon as she stood there). Set each tick by the resources' tick.
static PLACED: std::sync::Mutex<Option<std::collections::HashSet<Guid>>> = std::sync::Mutex::new(None);

/// The people the resources placed, this tick.
pub(crate) fn set_placed(held: &std::collections::HashSet<Guid>) {
    let mut p = PLACED.lock().unwrap_or_else(|e| e.into_inner());
    if held.is_empty() && p.as_ref().is_none_or(|h| h.is_empty()) {
        return;
    }
    *p = Some(held.clone());
}

fn placed(g: Guid) -> bool {
    PLACED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|h| h.contains(&g))
}

/// Whether `g` is one of the game's own people, within `reach` of `at`: how far.
fn games_person(m: &Mod, g: Guid, me: Guid, at: Vector3, reach: f32) -> Option<f32> {
    let here = game::coords(m, g)?;
    if game::coords(m, me).is_some_and(|mine| mine.distance(here) < NEAR_ME) {
        return None;
    }
    games_own(g, me).then_some(())?;
    let far = here.distance(at);
    (far < reach).then_some(far)
}

/// Whether `g` is the game's own: not our player, another player's copy, a
/// person the server shares, one of sixm's or one a resource placed.
fn games_own(g: Guid, me: Guid) -> bool {
    !(g == me
        || crate::objects::is_object(g)
        || crate::puppets::is_puppet(g)
        || crate::is_ours(g)
        || crate::script_peds::is_managed(g)
        || placed(g))
}

/// One of the game's own people `near` found.
pub(crate) struct Seen {
    pub model: u64,
    pub at: Vector3,
    pub heading: f32,
    pub dead: bool,
}

/// `peds.near(radius, at?)`: the game's own people within `radius` of `at`
/// (none: the player), nearest first, at most [`MOST`]. Only read: nobody is
/// touched, so those right beside the player are in it too (someone to talk to).
pub(crate) fn near(m: &Mod, at: Option<Vector3>, radius: f32) -> Result<Vec<Seen>, &'static str> {
    if !crate::story::free(m) {
        return Err("not in free roam");
    }
    let me = game::player_ped(m).ok_or("no player")?;
    let at = at.or_else(|| game::coords(m, me)).ok_or("no player")?;
    let found = crate::pool::peds()
        .ok_or("no native")?
        .into_iter()
        .filter(|&g| games_own(g, me))
        .filter_map(|g| {
            let here = game::coords(m, g)?;
            let far = here.distance(at);
            (far < radius).then_some((far, g, here))
        })
        .collect::<Vec<_>>();
    Ok(nearest(found)
        .into_iter()
        .filter_map(|(g, here)| {
            Some(Seen {
                model: crate::world::model_of(m, g)?,
                at: here,
                heading: crate::world::heading(m, g).unwrap_or(0.0),
                dead: crate::world::is_dead(m, g),
            })
        })
        .collect())
}

/// The nearest [`MOST`] of `found` (how far, and what), nearest first.
fn nearest<T, U>(mut found: Vec<(f32, T, U)>) -> Vec<(T, U)> {
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.truncate(MOST);
    found.into_iter().map(|(_, t, u)| (t, u)).collect()
}

/// One person `hide` hid for a resource, and the model it had then: the game
/// can give the guid of someone gone to someone new.
struct Hid {
    ped: Guid,
    model: Option<u64>,
    owner: String,
}

/// How many [`Hidden`] remembers; past it, those hidden longest ago are forgotten.
const KEEP: usize = 256;

/// The people `hide` hid, the last hidden last. Each is given back once no
/// resource that hid them runs ([`release`]), or at once if one becomes our
/// player ([`keep_player_seen`]).
#[derive(Default)]
struct Hidden(Vec<Hid>);

impl Hidden {
    /// `owner` hid `ped` (again): it goes to the end, with the model it has now.
    fn hid(&mut self, owner: &str, ped: Guid, model: Option<u64>) {
        self.0.retain(|h| h.ped != ped || h.owner != owner);
        self.0.push(Hid { ped, model, owner: owner.to_owned() });
        let over = self.0.len().saturating_sub(KEEP);
        self.0.drain(..over);
    }

    /// `owner` lets go: the people no other resource hid too, and their models.
    fn release(&mut self, owner: &str) -> Vec<(Guid, Option<u64>)> {
        let (left, kept): (Vec<Hid>, Vec<Hid>) = std::mem::take(&mut self.0).into_iter().partition(|h| h.owner == owner);
        self.0 = kept;
        left.into_iter().filter(|h| !self.0.iter().any(|k| k.ped == h.ped)).map(|h| (h.ped, h.model)).collect()
    }

    /// `ped` is our player now: nobody's to give back. Whether it was hidden.
    fn forget(&mut self, ped: Guid) -> bool {
        let before = self.0.len();
        self.0.retain(|h| h.ped != ped);
        self.0.len() < before
    }

    /// The server no longer hides `ped` for its model. Whether it did, and
    /// whether no resource still hides them.
    fn drop_blocked(&mut self, ped: Guid) -> bool {
        let before = self.0.len();
        self.0.retain(|h| h.ped != ped || h.owner != BLOCKED);
        self.0.len() < before && !self.0.iter().any(|h| h.ped == ped)
    }
}

static HIDDEN: std::sync::Mutex<Hidden> = std::sync::Mutex::new(Hidden(Vec::new()));

fn hidden() -> std::sync::MutexGuard<'static, Hidden> {
    HIDDEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// What `hide` took, given back: seen, solid, free to move, hurtable, and
/// reacting and heard again. A person a resource `placed` by now (the game gave
/// their guid again, or `hide` took them just before their resource found them)
/// keeps their invincibility and event blocking: the placed path sets those
/// when it finds them, not again each tick.
fn give_back(m: &Mod, g: Guid, placed: bool) {
    use larp_mod_api::{Args, natives as n};
    m.call(n::SET_ENTITY_VISIBLE, &Args::new().guid(g).bool(true).bool(false));
    m.call(n::SET_ENTITY_COLLISION, &Args::new().guid(g).bool(true).bool(true));
    m.call(n::FREEZE_ENTITY_POSITION, &Args::new().guid(g).bool(false));
    if !placed {
        m.call(n::SET_ENTITY_INVINCIBLE, &Args::new().guid(g).bool(false));
        m.call(n::SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, &Args::new().guid(g).bool(false));
    }
    m.call(n::DISABLE_PED_PAIN_AUDIO, &Args::new().guid(g).int(0));
}

/// Each tick: a person `hide` hid who is now our player (a look changed in a
/// creator) is seen, solid, free and hurtable again.
pub(crate) fn keep_player_seen(m: &Mod) {
    keep_seen(m, placed);
}

/// [`keep_player_seen`], with `placed` saying who a resource placed.
fn keep_seen(m: &Mod, placed: impl Fn(Guid) -> bool) {
    if hidden().0.is_empty() {
        return;
    }
    if let Some(me) = game::player_ped(m)
        && hidden().forget(me)
    {
        give_back(m, me, false);
        m.log("peds.hide_area: our player was one of the hidden people: given back");
    }
    // A guid the game gave again, now to someone a resource placed: theirs, not hidden.
    let taken: Vec<Guid> = hidden().0.iter().map(|h| h.ped).filter(|&g| placed(g)).collect();
    for g in taken {
        if hidden().forget(g) {
            give_back(m, g, true);
        }
    }
}

/// `owner` stopped, failed to start, or the player left the server: the people
/// only it hid are given back. Only those the game still has as they were
/// hidden: there, of the same model, and still not a player's copy, a shared
/// person or one of sixm's, as a reused guid can name someone else by then.
pub(crate) fn release(m: &Mod, owner: &str) {
    release_with(m, owner, placed);
}

/// [`release`], with `placed` saying who a resource placed.
fn release_with(m: &Mod, owner: &str, placed: impl Fn(Guid) -> bool) {
    let left = hidden().release(owner);
    let mut given = 0;
    for (g, model) in left {
        let taken = crate::objects::is_object(g)
            || crate::puppets::is_puppet(g)
            || crate::is_ours(g)
            || crate::script_peds::is_managed(g);
        if !taken && crate::world::exists(m, g) && crate::world::model_of(m, g) == model {
            give_back(m, g, placed(g));
            given += 1;
        }
    }
    if given > 0 {
        m.log(&format!("peds.hide_area: {given} of the game's people {owner} hid given back"));
    }
}

/// As `hide` keeps a person it hid for `owner`.
#[cfg(test)]
pub(crate) fn hid_for_test(owner: &str, ped: Guid, model: Option<u64>) {
    hidden().hid(owner, ped, model);
}

/// As each tick does, with `placed` as the people resources placed: the one
/// set the resources' tick keeps is shared by every test thread.
#[cfg(test)]
pub(crate) fn keep_player_seen_for_test(m: &Mod, placed: &[Guid]) {
    keep_seen(m, |g| placed.contains(&g));
}

/// As a stop does, with `placed` as the people resources placed.
#[cfg(test)]
pub(crate) fn release_for_test(m: &Mod, owner: &str, placed: &[Guid]) {
    release_with(m, owner, |g| placed.contains(&g));
}

/// How many went, nearest first, or why none could.
pub(crate) fn clear(m: &Mod, at: Option<Vector3>, radius: f32) -> Result<usize, &'static str> {
    if !crate::story::free(m) {
        return Err("not in free roam");
    }
    let me = game::player_ped(m).ok_or("no player")?;
    let at = at.or_else(|| game::coords(m, me)).ok_or("no player")?;
    let mut found: Vec<(f32, Guid)> = crate::pool::peds()
        .ok_or("no native")?
        .into_iter()
        .filter_map(|g| games_person(m, g, me, at, radius).map(|far| (far, g)))
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.truncate(MOST);
    let gone = found.iter().filter(|(_, g)| crate::world::delete(m, *g, false)).count();
    if gone > 0 {
        m.log(&format!("peds.clear_area: took away {gone} of the game's people"));
    }
    Ok(gone)
}

/// The owner of people hidden because the server listed their model
/// (`blocked_peds`). Not a resource: given back when the list no longer
/// names them, or the player leaves the server.
const BLOCKED: &str = "blocked_peds";
/// How far a blocked model is hidden, in metres. A prison tower stands
/// farther than a house, and `cops = false` already looks 100 m for a guard.
const BLOCKED_REACH: f32 = 100.0;
/// The most blocked people hidden in one pass.
const BLOCKED_MOST: usize = 64;
/// How often the list is applied again. The game may undo a hide, as with
/// `peds.hide_area`.
const BLOCKED_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

static BLOCKED_AT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
static BLOCKED_SAID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(usize::MAX);

/// Hide one of the game's people: unseen, not solid, held still, unhurt and quiet.
fn hide_one(m: &Mod, g: Guid) {
    use larp_mod_api::{Args, natives as n};
    m.call(n::SET_ENTITY_VISIBLE, &Args::new().guid(g).bool(false).bool(false));
    m.call(n::SET_ENTITY_COLLISION, &Args::new().guid(g).bool(false).bool(false));
    m.call(n::FREEZE_ENTITY_POSITION, &Args::new().guid(g).bool(true));
    m.call(n::SET_ENTITY_INVINCIBLE, &Args::new().guid(g).bool(true));
    m.call(n::SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, &Args::new().guid(g).bool(true));
    m.call(n::STOP_CURRENT_PLAYING_AMBIENT_SPEECH, &Args::new().guid(g).int(0));
    m.call(n::DISABLE_PED_PAIN_AUDIO, &Args::new().guid(g).int(1));
}

/// Each second while the server lists models: the game's own people of those
/// models within [`BLOCKED_REACH`] stay where they are, hidden. Their spot
/// stays taken, so a prison post is not refilled. Nobody listed is given back
/// when the list no longer names their model, they come within [`NEAR_ME`] of
/// the player, or the player leaves ([`release`]).
pub(crate) fn keep_blocked(m: &Mod, player: Guid, list: Option<larp_net::proto::BlockedPeds>) {
    let Some(list) = list else {
        if hidden().0.iter().any(|h| h.owner == BLOCKED) {
            release(m, BLOCKED);
        }
        BLOCKED_SAID.store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
        return;
    };
    {
        let mut last = BLOCKED_AT.lock().unwrap_or_else(|e| e.into_inner());
        let now = std::time::Instant::now();
        if last.is_some_and(|t| now.saturating_duration_since(t) < BLOCKED_EVERY) {
            return;
        }
        *last = Some(now);
    }
    if !crate::story::free(m) {
        return;
    }
    let Some(here) = game::coords(m, player) else { return };
    // A hidden person who is no longer one of the listed models, or who now
    // stands with the player, is given back. A guid the game gave to someone
    // else is forgotten without being shown.
    let held: Vec<(Guid, Option<u64>)> = hidden().0.iter().filter(|h| h.owner == BLOCKED).map(|h| (h.ped, h.model)).collect();
    for (g, was) in held {
        let now = crate::world::model_of(m, g);
        let close = game::coords(m, g).is_some_and(|at| here.distance(at) < NEAR_ME);
        let keep = now.is_some_and(|model| list.contains(model)) && now == was && !close && games_own(g, player);
        if !keep && hidden().drop_blocked(g) && now == was && crate::world::exists(m, g) && games_own(g, player) {
            give_back(m, g, placed(g));
        }
    }
    let Some(all) = crate::pool::peds() else { return };
    let mut found: Vec<(f32, Guid, u64)> = all
        .into_iter()
        .filter_map(|g| {
            let far = games_person(m, g, player, here, BLOCKED_REACH)?;
            let model = crate::world::model_of(m, g)?;
            list.contains(model).then_some((far, g, model))
        })
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.truncate(BLOCKED_MOST);
    for &(_, g, _) in &found {
        hide_one(m, g);
    }
    let mut hid = hidden();
    for &(_, g, model) in &found {
        hid.hid(BLOCKED, g, Some(model));
    }
    drop(hid);
    let n = found.len();
    if BLOCKED_SAID.swap(n, std::sync::atomic::Ordering::Relaxed) != n && n > 0 {
        m.log(&format!("blocked_peds: hid {n} of the game's people"));
    }
}

/// How long one `peds.hold_area` call keeps the game from making people, in ms:
/// a script calls it again while it wants that (each tick, or every second), so
/// nothing is left held when the resource stops or the player walks out.
pub(crate) const HOLD_MS: u64 = 1500;

static HOLD_UNTIL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// `peds.hold_area(on)`: `true` keeps the game from making new people of its own
/// (on foot, standing at its spots) for [`HOLD_MS`]; `false` lets go at once.
pub(crate) fn hold(on: bool) {
    HOLD_UNTIL.store(if on { now_ms() + HOLD_MS } else { 0 }, std::sync::atomic::Ordering::Relaxed);
}

/// Whether a script holds the game's people now (`npcs` then keeps their density at 0).
pub(crate) fn held() -> bool {
    held_at(HOLD_UNTIL.load(std::sync::atomic::Ordering::Relaxed), now_ms())
}

fn held_at(until: u64, now: u64) -> bool {
    now < until
}

/// `peds.hide_area(radius, at?)`: the game's own people around `at` stay where
/// they are, out of sight, not solid, held still, unhurt and quiet. Their spot
/// is taken, so the game doesn't make another person there (a house's residents
/// come back every 10 s once taken away: seen 2026-12-21). Called again (each
/// second) for those that came since: each call tells all of them again, as a
/// respawn of the game undoes it. They are `owner`'s to give back when it stops
/// ([`release`]). How many, or why none could.
pub(crate) fn hide(m: &Mod, owner: &str, at: Option<Vector3>, radius: f32) -> Result<usize, &'static str> {
    if !crate::story::free(m) {
        return Err("not in free roam");
    }
    let me = game::player_ped(m).ok_or("no player")?;
    let at = at.or_else(|| game::coords(m, me)).ok_or("no player")?;
    let mut found: Vec<(f32, Guid)> = crate::pool::peds()
        .ok_or("no native")?
        .into_iter()
        .filter_map(|g| games_person(m, g, me, at, radius).map(|far| (far, g)))
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.truncate(MOST);
    for (_, g) in &found {
        hide_one(m, *g);
    }
    let models: Vec<(Guid, Option<u64>)> = found.iter().map(|&(_, g)| (g, crate::world::model_of(m, g))).collect();
    let mut list = hidden();
    for (g, model) in models {
        list.hid(owner, g, model);
    }
    Ok(found.len())
}

/// A script's radius: (0, [`REACH`]].
pub(crate) fn radius(r: f64) -> Result<f32, &'static str> {
    (r.is_finite() && r > 0.0 && r <= f64::from(REACH)).then_some(r as f32).ok_or("peds.clear_area: the radius is above 0, at most 50 metres")
}

#[test]
fn a_radius_is_a_house_not_a_street() {
    assert_eq!(radius(10.0), Ok(10.0));
    assert!(radius(0.0).is_err());
    assert!(radius(51.0).is_err());
    assert!(radius(f64::NAN).is_err());
}

#[test]
fn near_gives_the_nearest_sixteen_nearest_first() {
    let found: Vec<(f32, u32, ())> = (0..20).rev().map(|i| (i as f32, i, ())).collect();
    let got: Vec<u32> = nearest(found).into_iter().map(|(t, _)| t).collect();
    assert_eq!(got, (0..MOST as u32).collect::<Vec<_>>());
    assert!(nearest::<u32, ()>(Vec::new()).is_empty());
}

#[test]
fn a_hold_ends_by_itself() {
    assert!(held_at(10_000 + HOLD_MS, 10_000));
    assert!(!held_at(10_000 + HOLD_MS, 10_000 + HOLD_MS));
    assert!(!held_at(0, 10_000));
    hold(false);
    assert!(!held());
}

#[test]
fn a_blocked_list_keeps_each_hash_once() {
    let list = larp_net::proto::BlockedPeds::parse(&["397adc12ac14eee3".into(), "0x397adc12ac14eee3".into()]).unwrap().unwrap();
    assert!(list.contains(0x397a_dc12_ac14_eee3));
    assert!(!list.contains(0x212d_3bab_9825_1ffb));
}

#[test]
fn a_person_goes_back_once_no_resource_hides_them() {
    let g = |low| Guid { low, high: 0x1204 };
    let mut hidden = Hidden::default();
    hidden.hid("house", g(1), Some(7));
    hidden.hid("house", g(2), Some(7));
    hidden.hid("shop", g(2), Some(7));
    hidden.hid("shop", g(3), Some(8));
    // Hidden again: kept once, with the model it has now.
    hidden.hid("house", g(1), Some(9));
    assert_eq!(hidden.release("house"), [(g(1), Some(9))], "the shop still hides the second");
    assert_eq!(hidden.release("house"), []);
    assert_eq!(hidden.release("shop"), [(g(2), Some(7)), (g(3), Some(8))]);
    assert!(hidden.0.is_empty());
}

#[test]
fn those_hidden_again_are_kept_and_the_player_is_forgotten() {
    let g = |low| Guid { low, high: 0x1204 };
    let resident = g(1000);
    let mut hidden = Hidden::default();
    hidden.hid("house", resident, Some(1));
    for low in 0..KEEP as u64 + 10 {
        hidden.hid("street", g(low), Some(1));
        // A house's resident, hidden again each second, is never the one a full list lets go.
        assert!(hidden.0.iter().any(|h| h.ped == resident), "forgotten when street person {low} was hidden");
        hidden.hid("house", resident, Some(1));
    }
    assert_eq!(hidden.0.len(), KEEP);
    assert!(!hidden.0.iter().any(|h| h.ped == g(0)), "the longest not hidden again is forgotten");
    // One who became our player is nobody's to give back.
    assert!(hidden.forget(resident));
    assert!(!hidden.forget(resident));
    assert_eq!(hidden.release("house"), []);
}

#[test]
fn people_a_resource_placed_are_never_the_games() {
    let g = |low| Guid { low, high: 0x1371 };
    let maid = g(1);
    assert!(!placed(maid));
    set_placed(&[maid].into_iter().collect());
    assert!(placed(maid));
    assert!(!placed(g(2)));
    // An empty tick after an empty one keeps nothing; after a full one, it empties.
    set_placed(&Default::default());
    assert!(!placed(maid));
}

// ---------------------------------------------------------------------------
// `peds.stop(at, model, seconds?)` / `peds.go(at, model)`: one of the game's own
// people walking by stops, turns to face the player and stands there (someone
// the player talks to), then walks on.
// ---------------------------------------------------------------------------

/// How near `at` the person asked for has to be.
const STOP_REACH: f32 = 2.5;
/// The most people stopped at once (for all resources together).
const STOP_MOST: usize = 4;
/// Turning toward the player, then standing still: one round, again and again.
const TURN_MS: i32 = 1200;
const STAND_MS: i32 = 2600;

struct Stopped {
    ped: Guid,
    model: u64,
    until: std::time::Instant,
    /// When the last round (turn, then stand) began, and whether it stands yet.
    round: Option<(std::time::Instant, bool)>,
}

static STOPPED: std::sync::Mutex<Vec<Stopped>> = std::sync::Mutex::new(Vec::new());

/// The longest a person is kept stopped, in seconds.
pub(crate) const STOP_LONGEST: f32 = 120.0;

/// Keeps `ped` in the list until `until`: a person already in it gets the new
/// end; past [`STOP_MOST`], the one asked for longest ago is let walk (returned).
fn keep_stopped(list: &mut Vec<Stopped>, ped: Guid, model: u64, until: std::time::Instant) -> Option<Guid> {
    if let Some(s) = list.iter_mut().find(|s| s.ped == ped) {
        s.until = until;
        return None;
    }
    list.push(Stopped { ped, model, until, round: None });
    (list.len() > STOP_MOST).then(|| list.remove(0).ped)
}

fn walk_on(m: &Mod, ped: Guid) {
    if crate::world::existence(m, ped) == Some(true) {
        let _ = m.call(larp_mod_api::natives::TASK_WANDER_STANDARD, &larp_mod_api::Args::new().guid(ped).float(10.0).int(10));
    }
}

/// The game's own person of `model` nearest `at`, within [`STOP_REACH`].
fn person_at(m: &Mod, at: Vector3, model: u64) -> Result<Guid, &'static str> {
    if !crate::story::free(m) {
        return Err("not in free roam");
    }
    let me = game::player_ped(m).ok_or("no player")?;
    let found = crate::pool::peds()
        .ok_or("no native")?
        .into_iter()
        .filter(|&g| games_own(g, me))
        .filter(|&g| crate::world::model_of(m, g) == Some(model))
        .filter_map(|g| {
            let far = game::coords(m, g)?.distance(at);
            (far < STOP_REACH).then_some((far, g, ()))
        })
        .collect::<Vec<_>>();
    nearest(found).first().map(|(g, _)| *g).ok_or("nobody like that there")
}

/// `peds.stop`: that person stops for `seconds` and faces the player.
pub(crate) fn stop(m: &Mod, at: Vector3, model: u64, seconds: f32) -> Result<(), &'static str> {
    let ped = person_at(m, at, model)?;
    let until = std::time::Instant::now() + std::time::Duration::from_secs_f32(seconds.clamp(1.0, STOP_LONGEST));
    let gone = keep_stopped(&mut STOPPED.lock().unwrap_or_else(|e| e.into_inner()), ped, model, until);
    if let Some(g) = gone {
        walk_on(m, g);
    }
    Ok(())
}

/// `peds.go`: that person, if stopped, walks on now.
pub(crate) fn go(m: &Mod, at: Vector3, model: u64) -> bool {
    let mut list = STOPPED.lock().unwrap_or_else(|e| e.into_inner());
    let here = |g: Guid| game::coords(m, g).is_some_and(|c| c.distance(at) < STOP_REACH * 2.0);
    let Some(i) = list.iter().position(|s| s.model == model && here(s.ped)) else { return false };
    let s = list.remove(i);
    drop(list);
    walk_on(m, s.ped);
    true
}

/// Each tick: those stopped keep turning toward the player and standing; their
/// time up (or gone, or another model now), they walk on or are forgotten.
pub(crate) fn tick_stopped(m: &Mod) {
    let mut list = STOPPED.lock().unwrap_or_else(|e| e.into_inner());
    if list.is_empty() {
        return;
    }
    let now = std::time::Instant::now();
    let me = game::player_ped(m);
    let mine = me.and_then(|g| game::coords(m, g));
    let mut done = Vec::new();
    list.retain_mut(|s| {
        if crate::world::existence(m, s.ped) != Some(true) || crate::world::model_of(m, s.ped) != Some(s.model) {
            return false;
        }
        if now >= s.until || mine.is_none() {
            done.push(s.ped);
            return false;
        }
        let Some(mine) = mine else { return false };
        let round_over = s.round.is_none_or(|(t, _)| now.duration_since(t).as_millis() as i32 >= TURN_MS + STAND_MS);
        if round_over {
            if let Some(here) = game::coords(m, s.ped) {
                // Degrees as the game reads headings (0 north, counter-clockwise), given in radians.
                let toward = (-(mine.x - here.x)).atan2(mine.y - here.y);
                let _ = m.call(
                    larp_mod_api::natives::TASK_ACHIEVE_HEADING,
                    &larp_mod_api::Args::new().guid(s.ped).float(toward).int(TURN_MS),
                );
            }
            s.round = Some((now, false));
        } else if let Some((t, false)) = s.round
            && now.duration_since(t).as_millis() as i32 >= TURN_MS
        {
            let _ = m.call(larp_mod_api::natives::TASK_STAND_STILL, &larp_mod_api::Args::new().guid(s.ped).int(STAND_MS + 400));
            s.round = Some((t, true));
        }
        true
    });
    drop(list);
    for g in done {
        walk_on(m, g);
    }
}

#[cfg(test)]
mod stop_tests {
    use super::*;

    #[test]
    fn a_person_stopped_again_keeps_one_place_and_the_oldest_walks_on_past_the_most() {
        let g = |n| Guid { low: n, high: 1 };
        let t = std::time::Instant::now();
        let mut list = Vec::new();
        for n in 0..STOP_MOST as u64 {
            assert_eq!(keep_stopped(&mut list, g(n), 7, t), None);
        }
        assert_eq!(keep_stopped(&mut list, g(0), 7, t + std::time::Duration::from_secs(5)), None, "again: the same place, a new end");
        assert_eq!(list.len(), STOP_MOST);
        assert_eq!(keep_stopped(&mut list, g(99), 7, t), Some(g(0)), "one more: the one asked for longest ago walks on");
        assert_eq!(list.len(), STOP_MOST);
    }
}
