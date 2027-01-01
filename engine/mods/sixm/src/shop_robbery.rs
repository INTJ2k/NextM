//! The game's own shop robberies, one for everyone there.
//!
//! Each game makes a shop's staff itself, with its own script, so each had its
//! own clerk and only the robber saw theirs draw a gun or die. Now the robber's
//! game runs the robbery: it says so when its player threatens someone in the
//! shop ([`larp_net::robbery`]), the server gives it the shop, and it shares
//! the people inside as any other NPC ([`crate::npcs`]). The other games hide
//! their own people there while it lasts. They don't delete them: the shop's
//! script may hold them. What is taken there is [`crate::shop_things`].
//!
//! "Staff" here is everyone inside, customers too. Population type doesn't
//! tell a clerk: the one person seen in a shop (2026-12-19) read 5 and was no
//! mission entity, like the crowd. Being in an interior does.
//!
//! Stars stay the robber's own, as the game gives them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, Vector3, game, natives as n};
use larp_net::robbery::{EVENT, Told, ask, heard, inside};
use larp_net::{Client, ObjectKind, PlayerState, View, flags};

use crate::{npcs, puppets, world};

const LOOK_EVERY: Duration = Duration::from_millis(250);
/// The server says a robbery again every second: one not heard of this long is over.
const FORGET: Duration = Duration::from_secs(5);
/// Someone this close (m) with the weapon pointed at them is being robbed.
const THREAT: f32 = 10.0;
/// How far (radians) off the middle of the view they may be.
const THREAT_ANGLE: f32 = 0.26;
const ASK_EVERY: Duration = Duration::from_secs(3);
/// A server from before this never answers: asked again only after a while.
const ASK_MOST: u8 = 3;
const ASK_AFRESH: Duration = Duration::from_secs(60);
const STAFF_MOST: usize = 16;
/// A hidden one is hidden again this often, as the game's script may show it.
const HIDE_AGAIN: Duration = Duration::from_secs(1);

struct Site {
    told: Told,
    heard: Instant,
}

#[derive(Default)]
struct State {
    sites: Vec<Site>,
    looked: Option<Instant>,
    asked: Option<(Instant, u8)>,
    /// Our own staff in a shop we rob.
    staff: HashSet<Guid>,
    /// Everyone shared as staff, until they are no NPC of ours.
    shared: HashSet<Guid>,
    /// Those that fired since their last state.
    fired: HashSet<Guid>,
    /// Our own staff out of sight in a shop another robs, and when last told.
    hidden: HashMap<Guid, Instant>,
    /// The copies of the robber's staff, by object id.
    copies: HashSet<u32>,
    /// What was said of whom in the log.
    said: HashSet<(Guid, &'static str)>,
    /// How our player's aim last read, as said in the log.
    aim_said: Option<Aim>,
    /// Our player fired since the last look.
    shot: bool,
    /// People resources made, as their tick last said.
    placed: HashSet<Guid>,
}

/// How our player's weapon is held. More than one native, as it isn't known
/// which of them hold while someone is threatened.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Aim {
    armed: bool,
    free: bool,
    targetting: bool,
}

impl Aim {
    /// Aiming a weapon now, free aim or lock-on. Bare hands never count.
    fn any(self) -> bool {
        self.armed && (self.free || self.targetting)
    }
}

/// Someone who may be staff, where they are, and the interior that is in.
type Person = (Guid, Vector3, i32);

/// What tells staff from the street's crowd and from everyone else's people.
#[derive(Clone, Copy, Debug, Default)]
struct Who {
    /// A player, a copy, or a thing sixm or a resource made.
    taken: bool,
    placed: bool,
    /// The interior they are in, 0: none.
    room: i32,
    riding: bool,
    police: bool,
}

impl Who {
    /// Why not staff, if not.
    fn not_staff(self) -> Option<&'static str> {
        match self {
            Who { taken: true, .. } => Some("another's or a copy, left alone:"),
            Who { placed: true, .. } => Some("a resource's, left alone:"),
            Who { riding: true, .. } => Some("in a vehicle, left alone:"),
            Who { police: true, .. } => Some("police, left alone:"),
            Who { room: 0, .. } => Some("outside, left alone:"),
            _ => None,
        }
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

struct Held(MutexGuard<'static, Option<State>>);

impl std::ops::Deref for Held {
    type Target = State;
    fn deref(&self) -> &State {
        self.0.as_ref().expect("made on lock")
    }
}

impl std::ops::DerefMut for Held {
    fn deref_mut(&mut self) -> &mut State {
        self.0.as_mut().expect("made on lock")
    }
}

/// Never held over a call into the game or another module.
fn state() -> Held {
    let mut g = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    g.get_or_insert_with(State::default);
    Held(g)
}

fn arr(v: Vector3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

impl State {
    /// What the server said of a robbery; whether it is new here.
    fn hear(&mut self, told: Told, now: Instant) -> bool {
        match self.sites.iter_mut().find(|s| s.told.at == told.at) {
            Some(s) => {
                *s = Site { told, heard: now };
                false
            }
            None => {
                self.sites.push(Site { told, heard: now });
                true
            }
        }
    }

    fn forget(&mut self, now: Instant) {
        self.sites
            .retain(|s| now.saturating_duration_since(s.heard) < FORGET);
    }

    #[cfg(test)]
    /// The robber of the shop `at` is in.
    fn robber(&self, at: [f32; 3]) -> Option<u32> {
        self.sites
            .iter()
            .find(|s| inside(s.told.at, at))
            .map(|s| s.told.owner)
    }

    fn over(&mut self, mine: &BTreeMap<u32, Guid>) -> Vec<u32> {
        if self.shared.is_empty() && self.hidden.is_empty() {
            return Vec::new();
        }
        let staff = &self.staff;
        self.shared
            .retain(|g| staff.contains(g) || mine.values().any(|m| m == g));
        mine.iter()
            .filter(|(_, g)| {
                self.hidden.contains_key(g) || self.shared.contains(g) && !self.staff.contains(g)
            })
            .map(|(id, _)| *id)
            .collect()
    }

    /// Whether to ask the server for a shop now.
    fn may_ask(&mut self, now: Instant) -> bool {
        let tries = match self.asked {
            Some((at, _)) if now.saturating_duration_since(at) < ASK_EVERY => return false,
            Some((at, _)) if now.saturating_duration_since(at) >= ASK_AFRESH => 0,
            Some((_, tries)) => tries,
            None => 0,
        };
        if tries >= ASK_MOST {
            return false;
        }
        self.asked = Some((now, tries + 1));
        true
    }
}

/// Whether `at` is what a player at `from` points a weapon at, by the view.
fn pointed_at(from: Vector3, view: Vector3, ahead: [f32; 3], at: Vector3) -> bool {
    let to = [at.x - view.x, at.y - view.y, at.z - view.z];
    let long = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
    let along = to[0] * ahead[0] + to[1] * ahead[1] + to[2] * ahead[2];
    from.distance(at) <= THREAT && long > 0.1 && along / long >= THREAT_ANGLE.cos()
}

/// People the resources placed: nobody's staff.
pub(crate) fn set_placed(held: HashSet<Guid>) {
    let mut s = state();
    if !(held.is_empty() && s.placed.is_empty()) {
        s.placed = held;
    }
}

/// A server event; whether it was about a robbery.
pub(crate) fn event(m: &Mod, name: &str, args: &[serde_json::Value]) {
    if name != EVENT {
        return;
    }
    let Some(told) = heard(args) else { return };
    let line = format!(
        "robbery: player {} robs the shop at {:.1} {:.1} {:.1}",
        told.owner, told.at[0], told.at[1], told.at[2]
    );
    let new = {
        let mut s = state();
        let new = s.hear(told, Instant::now());
        // Look at once: our own staff goes before the copies come.
        if new {
            s.asked = None;
            s.looked = None;
        }
        new
    };
    if new {
        m.log(&line);
    }
}

/// The interior `g` is in; 0: outside, or not read.
pub(crate) fn interior(m: &Mod, g: Guid) -> i32 {
    m.call(n::GET_INTERIOR_FROM_ENTITY, &Args::new().guid(g))
        .map_or(0, |r| r.int())
}

/// Who `g` is. The crowd our own game shares may be staff too.
fn who(m: &Mod, g: Guid, player: Guid, placed: &HashSet<Guid>) -> Who {
    let one = || Args::new().guid(g);
    let taken = npcs::claimed_by_others(g, player) || !world::exists(m, g);
    if taken {
        return Who {
            taken,
            ..Who::default()
        };
    }
    Who {
        taken,
        placed: placed.contains(&g),
        room: interior(m, g),
        riding: game::in_any_vehicle(m, g) != Some(false),
        police: m
            .call(n::GET_PED_RELATIONSHIP_GROUP_HASH, &one())
            .is_some_and(|r| npcs::is_cop_group(r.0[0])),
    }
}

fn describe(m: &Mod, g: Guid, what: &'static str) {
    if !state().said.insert((g, what)) {
        return;
    }
    let int = |native| {
        m.call(native, &Args::new().guid(g))
            .map_or("?".to_owned(), |r| r.int().to_string())
    };
    m.log(&format!(
        "robbery: {what} {g}: model {:016x} pop {} mission {} interior {} health {:?} weapon {:x} fighting {:?} crowd {}",
        world::model_of(m, g).unwrap_or(0), int(n::GET_ENTITY_POPULATION_TYPE), int(n::IS_ENTITY_A_MISSION_ENTITY),
        interior(m, g), world::health(m, g), world::weapon(m, g), world::combat_read(m, g), npcs::is_shared(g),
    ));
}

fn aim_of(m: &Mod, player: Guid) -> Aim {
    let on = |native| {
        m.call(native, &Args::new().int(0))
            .is_some_and(|r| r.bool())
    };
    let weapon = world::weapon(m, player);
    let armed = weapon != 0 && weapon != world::UNARMED && !world::is_dead(m, player);
    Aim {
        armed,
        free: armed && on(n::IS_PLAYER_FREE_AIMING),
        targetting: armed && on(n::IS_PLAYER_TARGETTING_ANYTHING),
    }
}

/// `ped.aiming`: our player aims a weapon now, as the robbery reads it.
pub(crate) fn aiming(m: &Mod) -> bool {
    game::player_ped(m).is_some_and(|ped| aim_of(m, ped).any())
}

/// Whether the game itself says our player's weapon is on `g`.
fn targetted(m: &Mod, g: Guid) -> bool {
    m.call(
        n::IS_PLAYER_FREE_AIMING_AT_ENTITY,
        &Args::new().int(0).guid(g),
    )
    .is_some_and(|r| r.bool())
        || m.call(
            n::IS_PLAYER_TARGETTING_ENTITY,
            &Args::new().int(0).guid(g).int(0),
        )
        .is_some_and(|r| r.bool())
}

/// Before [`npcs::tick`].
pub(crate) fn tick(m: &Mod, client: &Client, view: &View) {
    if !crate::story::free(m) {
        clear(m);
        return;
    }
    let (Some(me), Some(player)) = (view.id, game::player_ped(m)) else {
        return;
    };
    let now = Instant::now();
    let robbed: Vec<Told> = state().sites.iter().map(|s| s.told.clone()).collect();
    crate::shop_things::tick(m, client, view, &robbed);
    let staff: Vec<Guid> = state().staff.iter().copied().collect();
    for g in staff {
        // True only on the frames a shot leaves.
        if world::shooting(m, g) {
            state().fired.insert(g);
        }
    }
    if world::shooting(m, player) {
        state().shot = true;
    }
    {
        let mut s = state();
        if s.looked
            .is_some_and(|at| now.saturating_duration_since(at) < LOOK_EVERY)
        {
            return;
        }
        s.looked = Some(now);
        s.forget(now);
    }
    let Some(here) = game::coords(m, player) else {
        return;
    };
    let aim = aim_of(m, player);
    let shot = std::mem::take(&mut state().shot) && aim.armed;
    let room = if aim.armed { interior(m, player) } else { 0 };
    let sites: Vec<Told> = state().sites.iter().map(|s| s.told.clone()).collect();
    let threat = aim.any() || shot;
    if sites.is_empty() && !threat && room == 0 && state().hidden.is_empty() {
        let mut s = state();
        s.staff.clear();
        s.said.clear();
        s.aim_said = None;
        return;
    }
    if room != 0 && state().aim_said.replace(aim) != Some(aim) {
        m.log(&format!("robbery: our player in interior {room}: {aim:?}"));
    }
    remember_copies(view, me, &sites);
    let placed = state().placed.clone();
    // The list is only read where something may be going on.
    let near: Vec<(Guid, Vector3)> = crate::pool::peds()
        .unwrap_or_default()
        .into_iter()
        .filter(|g| *g != player)
        .filter_map(|g| Some((g, game::coords(m, g)?)))
        .filter(|(_, at)| {
            at.distance(here) <= THREAT
                || room != 0 && inside(arr(here), arr(*at))
                || sites.iter().any(|s| inside(s.at, arr(*at)))
        })
        .collect();
    let view_at = world::camera(m).filter(|_| aim.any());
    let ahead = view_at.as_ref().map(|c| world::forward(c.pitch, c.heading));
    let threatens = |g: Guid, at: Vector3| {
        // A shot in a shop is meant for everyone in it.
        at.distance(here) <= THREAT
            && (shot && room != 0
                || view_at
                    .as_ref()
                    .zip(ahead)
                    .is_some_and(|(c, a)| pointed_at(here, c.at, a, at))
                || threat && targetted(m, g))
    };
    let mut people: Vec<Person> = Vec::new();
    let mut copies: Vec<Person> = Vec::new();
    for (g, at) in near {
        let who = who(m, g, player, &placed);
        match who.not_staff() {
            None => people.push((g, at, who.room)),
            Some(why) if threat && threatens(g, at) => {
                if is_copy(g) {
                    copies.push((g, at, interior(m, g)));
                } else {
                    describe(m, g, why);
                }
            }
            Some(_) => {}
        }
    }
    let robbed = |&(g, at, room): &Person| {
        sites.iter().any(|s| s.holds(arr(at), room)) || world::is_dead(m, g)
    };
    let mut ours = people
        .iter()
        .filter(|(g, at, _)| threat && threatens(*g, *at));
    if let Some(&(g, at, room)) = ours.find(|p| !robbed(p)) {
        threaten(m, client, g, at, room);
    } else if let Some(p) = copies.iter().find(|p| p.2 != 0 && !robbed(p)) {
        // Another's crowd is in there. Ours is too, and takes its place once
        // the shop is ours: without any, nobody would be left in it.
        if has_staff(&people, p) {
            threaten(m, client, p.0, p.1, p.2);
        } else {
            describe(m, p.0, "another's, and nobody of our own in there:");
        }
    }
    run_ours(m, client, view, me, &sites, &people);
    hide_theirs(m, me, &sites, &people, now);
}

/// Whether `g` is our copy of someone another game shares, and no player.
fn is_copy(g: Guid) -> bool {
    puppets::is_puppet(g) && puppets::player_of(g).is_none()
}

/// Whether our own game has anyone in the shop that `there` is in.
fn has_staff(people: &[Person], there: &Person) -> bool {
    let (_, at, room) = *there;
    people
        .iter()
        .any(|(_, p, r)| *r == room && inside(arr(at), arr(*p)))
}

/// Our player threatens someone in a shop: ask for it.
fn threaten(m: &Mod, client: &Client, g: Guid, at: Vector3, room: i32) {
    let tries = {
        let mut s = state();
        if !s.may_ask(Instant::now()) {
            return;
        }
        s.asked.map_or(0, |(_, t)| t)
    };
    client.emit(EVENT, ask(arr(at), room));
    describe(m, g, "threatened");
    m.log(&format!(
        "robbery: asked the server for the shop in interior {room} (try {tries} of {ASK_MOST})"
    ));
}

/// The staff of a shop we rob goes to the others.
fn run_ours(m: &Mod, client: &Client, view: &View, me: u32, sites: &[Told], people: &[Person]) {
    let ours = |at: Vector3, room| {
        sites
            .iter()
            .any(|s| s.owner == me && s.holds(arr(at), room))
    };
    if !sites.iter().any(|s| s.owner == me) {
        let mut s = state();
        s.staff.clear();
        s.fired.clear();
        return;
    }
    for &(g, at, _) in people.iter().filter(|(_, at, room)| ours(*at, *room)) {
        let Some(model) = world::model_of(m, g).filter(|v| *v != 0) else {
            continue;
        };
        // Perhaps a copy of someone else's that isn't known for one yet.
        if puppets::pending_ped_at(model, at) || puppets::pending_player_ped(g, model, at) {
            continue;
        }
        let (known, count) = {
            let s = state();
            (s.staff.contains(&g), s.staff.len())
        };
        // A body is shared once: let go after a while, it isn't shared again.
        if known && world::is_dead(m, g) || !known && count >= STAFF_MOST {
            continue;
        }
        if npcs::share_staff(m, client, view, g, model, at) {
            {
                let mut s = state();
                s.staff.insert(g);
                s.shared.insert(g);
            }
            describe(m, g, "shared");
        }
    }
}

/// What to do with our own staff where another robs.
fn hide_theirs(m: &Mod, me: u32, sites: &[Told], people: &[Person], now: Instant) {
    let theirs = |at: Vector3, room| {
        sites
            .iter()
            .any(|s| s.owner != me && s.holds(arr(at), room))
    };
    for &(g, at, _) in people.iter().filter(|(_, at, room)| theirs(*at, *room)) {
        if state().hidden.contains_key(&g) {
            continue;
        }
        let Some(model) = world::model_of(m, g) else {
            continue;
        };
        // Perhaps the copy itself, not known for one yet.
        if puppets::pending_ped_at(model, at) || puppets::pending_player_ped(g, model, at) {
            continue;
        }
        describe(m, g, "hidden");
        state().hidden.insert(g, now);
        hide(m, g);
    }
    let hidden: Vec<(Guid, Instant)> = state().hidden.iter().map(|(g, at)| (*g, *at)).collect();
    for (g, last) in hidden {
        if world::existence(m, g) == Some(false) {
            state().hidden.remove(&g);
            continue;
        }
        // Where it is isn't always read: not shown for that.
        let in_there = |at| match interior(m, g) {
            0 => sites.iter().any(|s| s.owner != me && inside(s.at, arr(at))),
            room => theirs(at, room),
        };
        let still =
            game::coords(m, g).is_none_or(in_there) && !sites.is_empty() && !puppets::is_puppet(g);
        if !still {
            if show(m, g) {
                state().hidden.remove(&g);
            }
        } else if now.saturating_duration_since(last) >= HIDE_AGAIN {
            hide(m, g);
            state().hidden.insert(g, now);
        }
    }
}

/// Out of sight, in nobody's way, and not fighting anyone.
fn hide(m: &Mod, g: Guid) {
    world::block_events(m, g, true);
    if world::in_combat(m, g) {
        world::end_tasks(m, g);
    }
    crate::ped_hide::tell(m, g, false);
}

fn show(m: &Mod, g: Guid) -> bool {
    world::block_events(m, g, false);
    crate::ped_hide::tell(m, g, true)
}

fn remember_copies(view: &View, me: u32, sites: &[Told]) {
    let mut s = state();
    s.copies.retain(|id| view.objects.contains_key(id));
    for o in view
        .objects
        .values()
        .filter(|o| o.kind == ObjectKind::Ped && o.owner != me)
    {
        if sites
            .iter()
            .any(|t| t.owner == o.owner && inside(t.at, o.pos))
        {
            s.copies.insert(o.id);
        }
    }
}

/// Whether `id`, handed to us as its robber went, was staff we have our own of:
/// it goes, rather than walk out of the shop as one of the crowd.
pub(crate) fn was_staff(id: u32) -> bool {
    state().copies.contains(&id)
}

/// Staff we shared, in a shop whose robbery is over (each game has its own
/// again), and our own crowd hidden in a shop another robs.
pub(crate) fn over(shared: &BTreeMap<u32, Guid>) -> Vec<u32> {
    state().over(shared)
}

/// Whether `g` is out of sight in a shop another robs: no one's crowd meanwhile.
pub(crate) fn is_hidden(g: Guid) -> bool {
    state().hidden.contains_key(&g)
}

/// Whether a shop near our player is being robbed, by whomever.
pub(crate) fn any() -> bool {
    !state().sites.is_empty()
}

/// Whether `g` is staff of a shop we rob: kept for the others even when dead.
pub(crate) fn keeps(g: Guid) -> bool {
    state().staff.contains(&g)
}

/// Adds what staff does with a weapon to its state, as a player's has it.
pub(crate) fn add_aim(m: &Mod, g: Guid, s: &mut PlayerState) {
    if !keeps(g) || s.flags & (flags::DEAD | flags::RAGDOLL) != 0 {
        return;
    }
    let fired = state().fired.remove(&g);
    let Some(player) = game::player_ped(m) else {
        return;
    };
    let at_us = m
        .call(n::IS_PED_IN_COMBAT, &Args::new().guid(g).guid(player))
        .is_some_and(|r| r.bool());
    if !(fired || at_us) || s.weapon == 0 || s.weapon == world::UNARMED {
        return;
    }
    let Some(at) = game::coords(m, player) else {
        return;
    };
    s.aim = arr(at);
    s.flags |= if fired {
        flags::AIMING | flags::SHOOTING
    } else {
        flags::AIMING
    };
}

/// Left the server, or free roam: everyone hidden is back.
pub(crate) fn clear(m: &Mod) {
    crate::shop_things::clear();
    let hidden: Vec<Guid> = state().hidden.keys().copied().collect();
    for &g in &hidden {
        if world::exists(m, g) {
            let _ = (0..3).any(|_| show(m, g));
        }
    }
    let mut s = state();
    let placed = std::mem::take(&mut s.placed);
    *s = State {
        placed,
        ..State::default()
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(owner: u32, x: f32) -> Told {
        Told {
            owner,
            at: [x, 0.0, 0.0],
            loot: vec![],
            room: 9,
            slid: vec![],
        }
    }

    #[test]
    fn aiming_is_free_aim_or_lock_on_with_a_weapon() {
        let aim = |armed, free, targetting| {
            Aim {
                armed,
                free,
                targetting,
            }
            .any()
        };
        assert!(!aim(true, false, false), "a weapon held, not raised");
        assert!(aim(true, true, false), "free aim");
        assert!(aim(true, false, true), "lock-on");
        assert!(!aim(false, true, true), "bare hands or dead");
    }

    #[test]
    fn a_robbery_is_known_while_the_server_says_it() {
        let (mut s, t) = (State::default(), Instant::now());
        assert!(s.hear(told(4, 0.0), t));
        assert!(
            !s.hear(told(4, 0.0), t + Duration::from_secs(1)),
            "the same one again"
        );
        assert!(s.hear(told(5, 100.0), t));
        assert_eq!(s.robber([3.0, 0.0, 0.0]), Some(4));
        assert_eq!(s.robber([99.0, 0.0, 0.0]), Some(5));
        assert_eq!(s.robber([50.0, 0.0, 0.0]), None);
        s.forget(t + FORGET);
        assert_eq!(s.robber([3.0, 0.0, 0.0]), Some(4), "heard a second later");
        assert_eq!(s.robber([99.0, 0.0, 0.0]), None);
    }

    #[test]
    fn a_server_that_never_answers_is_asked_three_times() {
        let (mut s, t) = (State::default(), Instant::now());
        assert!(s.may_ask(t));
        assert!(!s.may_ask(t + ASK_EVERY / 2));
        assert!(s.may_ask(t + ASK_EVERY));
        assert!(s.may_ask(t + ASK_EVERY * 2));
        assert!(!s.may_ask(t + ASK_EVERY * 10));
        assert!(s.may_ask(t + ASK_EVERY * 2 + ASK_AFRESH));
    }

    #[test]
    fn staff_goes_when_the_robbery_is_over() {
        let (clerk, walker) = (Guid { low: 1, high: 1 }, Guid { low: 2, high: 1 });
        let mine = BTreeMap::from([(10, clerk), (11, walker)]);
        let mut s = State::default();
        assert!(s.over(&mine).is_empty());
        s.staff.insert(clerk);
        s.shared.insert(clerk);
        assert!(
            s.over(&BTreeMap::new()).is_empty(),
            "asked for, not answered yet"
        );
        assert!(s.over(&mine).is_empty(), "still robbed");
        s.staff.clear();
        assert_eq!(s.over(&mine), [10]);
        assert_eq!(s.over(&mine), [10], "asked again until the server took it");
        assert!(s.over(&BTreeMap::from([(11, walker)])).is_empty());
        assert!(s.shared.is_empty());
    }

    #[test]
    fn our_crowd_hidden_for_another_robber_is_shared_no_more() {
        let (clerk, walker) = (Guid { low: 1, high: 1 }, Guid { low: 2, high: 1 });
        let mine = BTreeMap::from([(10, clerk), (11, walker)]);
        let mut s = State::default();
        s.hidden.insert(clerk, Instant::now());
        assert_eq!(s.over(&mine), [10]);
        s.hidden.clear();
        assert!(s.over(&mine).is_empty(), "back in sight, crowd again");
    }

    #[test]
    fn whoever_is_inside_is_staff_whatever_made_them() {
        let clerk = Who {
            room: 9,
            ..Who::default()
        };
        assert_eq!(clerk.not_staff(), None, "reads as the crowd does");
        assert!(Who::default().not_staff().is_some(), "the street's crowd");
        for other in [
            Who {
                taken: true,
                ..clerk
            },
            Who {
                placed: true,
                ..clerk
            },
            Who {
                riding: true,
                ..clerk
            },
            Who {
                police: true,
                ..clerk
            },
        ] {
            assert!(other.not_staff().is_some(), "{other:?}");
        }
    }

    #[test]
    fn a_copy_is_robbed_only_where_we_have_staff_of_our_own() {
        let one = |x: f32, room| (Guid { low: 1, high: 1 }, Vector3::new(x, 0.0, 0.0), room);
        let copy = one(0.0, 9);
        assert!(has_staff(&[one(12.0, 9)], &copy));
        assert!(!has_staff(&[], &copy));
        assert!(!has_staff(&[one(2.0, 8)], &copy), "next door");
        assert!(!has_staff(&[one(40.0, 9)], &copy));
    }

    #[test]
    fn only_who_the_weapon_points_at_is_threatened() {
        let here = Vector3::new(0.0, 0.0, 0.0);
        let view = Vector3::new(0.5, -2.0, 0.6);
        let ahead = world::forward(0.0, 0.0);
        assert!(pointed_at(here, view, ahead, Vector3::new(0.3, 4.0, 0.0)));
        assert!(
            !pointed_at(here, view, ahead, Vector3::new(4.0, 2.0, 0.0)),
            "beside them"
        );
        assert!(
            !pointed_at(here, view, ahead, Vector3::new(0.3, -4.0, 0.0)),
            "behind them"
        );
        assert!(
            !pointed_at(here, view, ahead, Vector3::new(0.3, 11.0, 0.0)),
            "too far"
        );
    }
}
