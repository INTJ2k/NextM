//! The server's own map ([`sixm_script::world_file`], a resource's `world` file): brings the player
//! onto it and keeps them on it.
//!
//! Arriving (joining, coming back after a death, any teleport that touches the map): the player is
//! held at the place itself, still, unharmed and behind a black cover, until what stands around it
//! is in the game and there is ground under them ([`hold`]). Falling under the map or walking out
//! of it puts them back where they last stood ([`edge`]).
//!
//! A map **beside** the game's own world ([`World::beside`]) is one the player drives onto: nobody
//! is held for joining, coming back in the game's own world stays the game's, and driving out over
//! a bridge is no edge. What is above counts over the map only. Who is left without a map there (it
//! stops, they leave the server) is put at the landing: where the bridge stands on the game's
//! own ground.
//!
//! What the file says about the game's own world and its water is for other modules: [`stock`].

mod deaths;
mod edge;
mod hold;

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, Vector3, game, natives as n, script::entity};
use larp_net::{Client, View};
use sixm_script::world_file::{StockWorld, World};

use crate::{tp, world};
use edge::{Edge, Put};
use hold::{Act, Dest, Goal, Hold, How, Keep, Seen, Step};

/// What the server's world file asks of the game's own world.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(dead_code)] // Not all of it is read.
pub(crate) struct Stock {
    /// Changes each time a world comes, goes or is replaced (a resource restart too).
    pub serial: u32,
    /// `stock_world`: "hidden" is true, "keep" false.
    pub hidden: bool,
    /// `water`: the surface's height (m). None: leave the game's water as it is.
    pub water: Option<f32>,
    /// The map's box: low corner, high corner (m).
    pub bounds: [[f32; 3]; 2],
    /// A map beside the game's own world: what of the above counts where the player is.
    pub beside: Option<Beside>,
}

/// Where the player is, for a map beside the game's own world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Beside {
    /// On the map, round it or on the way over to it: past the game's own bounds.
    pub ours: bool,
    /// How much of the map's water height counts (0 to 1).
    pub water: f32,
}

/// This near a map beside the game's own world, and this near the way over to it (m), the game's
/// bounds don't count.
const ROUND_MAP: f64 = 1000.0;
const ROUND_WAY: f64 = 300.0;

/// How far around the place things must be in the game before the player is let go there.
const NEAR: f32 = 60.0;
/// How often the held body is put right and the ground read.
const LOOK: Duration = Duration::from_millis(100);
/// How many of the looks are kept for the log.
const LOOKS: usize = 90;
/// How often what is still to come is counted, and the edges are looked at.
const COUNT: Duration = Duration::from_millis(250);
/// What a script gets to say where they arrive, once all have started; and the most of it.
const SCRIPTS: Duration = Duration::from_secs(1);
const SCRIPTS_MOST: Duration = Duration::from_secs(5);
/// How long the cover takes to lift.
const LIFT: Duration = Duration::from_millis(500);
/// A body's centre over its feet, where the game can't say.
const BODY: f32 = 1.0;

/// Why a hold began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Why {
    Join,
    Respawn,
    Teleport,
    Edge,
    Restart,
    Left,
}

struct Held {
    hold: Hold,
    why: Why,
    /// The player, or the car they drive.
    body: Guid,
    car: bool,
    clearance: f32,
    began: Instant,
    clock: hold::Clock,
    looked: Option<Instant>,
    kept: Keep,
    /// What the first looks at the body read, for the log if it strays; none once told.
    looks: Option<Vec<String>>,
    /// Everything in and still no collision, and our own scene load over that.
    asleep: hold::Asleep,
    scene: Option<Instant>,
    counted: Option<Instant>,
    left: Option<usize>,
    /// The most that was ever to come, for the progress text.
    most: usize,
    ground: Option<f32>,
    /// That they aren't there was logged.
    said: bool,
}

#[derive(Default)]
struct State {
    world: Option<(String, Arc<World>)>,
    serial: u32,
    /// The world that ran last, while its resource restarts.
    was: Option<Arc<World>>,
    held: Option<Held>,
    /// The way in is still to begin: once the player can be taken.
    join: bool,
    /// The player has been on this server's map.
    arrived: bool,
    /// Where they stood before they came onto it, and faced.
    outside: Option<([f32; 3], f32)>,
    /// Where they were last, while a map beside the game's own world runs; and its landing for
    /// them, once the map is gone.
    at: Option<[f32; 3]>,
    home: Option<Dest>,
    /// The map never came in and they were let go off it: the game's own world is theirs again.
    failed: bool,
    edge: Edge,
    looked: Option<Instant>,
    /// The place a respawn was given, until it is taken.
    respawn: Option<Dest>,
    row: deaths::Deaths,
    /// When the way in from the save began, until the game has loaded its scene again after it.
    came: Option<Instant>,
    /// Everywhere kills them: they leave the server once they are back on their feet.
    leave: bool,
    /// Resources that switched the edges off.
    off: BTreeSet<String>,
    /// Our id, and where the others are.
    me: u32,
    others: Vec<[f32; 3]>,
    respawns: u32,
    /// What the resources say is still to come at a place.
    loading: Option<([f32; 3], usize)>,
    /// When the cover began to lift.
    lifted: Option<Instant>,
    /// The server was told we hold.
    told: bool,
    /// The way in could begin, and since when; and since when every resource that runs everywhere
    /// has started. A script may still say where they arrive.
    waiting: Option<Instant>,
    scripts: Option<Instant>,
    /// A script said where the way in ends.
    sent: bool,
    /// The way in to begin with: chosen as the world comes, so its surroundings are asked for first.
    first: Option<Dest>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static HOLDING: AtomicBool = AtomicBool::new(false);
/// A world runs or a hold is on: without either, the ticks do nothing.
static ON: AtomicBool = AtomicBool::new(false);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut s = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    let s = s.get_or_insert_with(State::default);
    let r = f(s);
    HOLDING.store(s.held.is_some(), Relaxed);
    ON.store(
        s.held.is_some()
            || s.world.is_some()
            || s.lifted.is_some()
            || s.told
            || s.respawn.is_some()
            || s.leave
            || s.waiting.is_some(),
        Relaxed,
    );
    r
}

fn v3(p: [f32; 3]) -> Vector3 {
    Vector3::new(p[0], p[1], p[2])
}

fn f3(p: [f64; 3]) -> [f32; 3] {
    p.map(|v| v as f32)
}

fn over(w: &World, at: [f32; 3]) -> bool {
    w.over([at[0].into(), at[1].into()])
}

/// Whether `at` is on something of a map beside the game's own world: over the map, or on the way
/// with things of it `near`. The way crosses open sea, but it may touch a coast of the game's own.
fn ours(w: &World, at: [f32; 3], near: impl FnOnce() -> bool) -> bool {
    over(w, at) || (w.on_way([at[0].into(), at[1].into()]) && near())
}

fn things_near(at: [f32; 3]) -> bool {
    crate::map_objects::height_near(at, NEAR).is_some()
}

/// Whether the player is held on the way into the map (or off it).
pub(crate) fn holding() -> bool {
    HOLDING.load(Relaxed)
}

/// None: no world runs here (no server, no world resource, or the player was let go off a map that
/// never came in): the game's own world and water are as the game has them.
/// `at`: where the player is, read only when it matters (a map beside the game's own world).
pub(crate) fn stock(at: impl FnOnce() -> Option<[f32; 3]>) -> Option<Stock> {
    with(|s| {
        if s.beside()
            && let Some(p) = at()
        {
            s.at = Some(p);
        }
        s.stock()
    })
}

/// The world file that runs, for `world.map()`.
pub(crate) fn current() -> Option<Arc<World>> {
    with(|s| s.world.as_ref().map(|(_, w)| w.clone()))
}

/// `world.edges(on)`: whether falling off the map puts the player back. Off while any resource has
/// it off.
pub(crate) fn edges(owner: &str, on: bool) {
    with(|s| {
        if on {
            s.off.remove(owner);
        } else {
            s.off.insert(owner.to_owned());
        }
    });
}

/// What happens to the player as the connection ends.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// They aren't on the map, or are on the way off it already.
    Stay,
    /// Held at the place in the game's own world they came from.
    Back(Dest),
    /// Let go where they are: no such place is known.
    Free,
}

impl State {
    /// Whether the map that runs stands beside the game's own world.
    fn beside(&self) -> bool {
        self.world.as_ref().is_some_and(|(_, w)| w.beside())
    }

    /// In the game's own world while a map beside it runs, at `pos`: as if they had never been on
    /// that map. They may have driven off it.
    fn off_it(&mut self, pos: [f32; 3]) {
        self.at = Some(pos);
        self.arrived = false;
        self.failed = false;
        self.edge = Edge::default();
        self.outside = None;
    }

    /// `owner`'s world runs from now on. `on_it`: whether the player is over it.
    fn came(&mut self, owner: &str, world: Arc<World>, on_it: impl FnOnce() -> bool) {
        let same = self.was.take().is_some_and(|w| w.bounds == world.bounds);
        let beside = world.beside();
        self.world = Some((owner.to_owned(), world));
        self.serial = self.serial.wrapping_add(1);
        self.failed = false;
        self.home = None;
        self.row = Default::default();
        if !same {
            // Another map than the one they were on: they arrive on it.
            self.edge = Edge::default();
            self.arrived = false;
        }
        // Held over a restart: the map's own places are there to try again.
        if let Some((dest, back)) = self.held.as_ref().map(|h| (h.hold.dest, h.hold.back())) {
            let next = self.next(&dest, back);
            if let Some(h) = self.held.as_mut() {
                h.hold.then(next);
            }
        }
        // Beside the game's own world: they join in that, and go over when they like.
        if beside {
            return;
        }
        if !self.arrived || (self.held.is_none() && !self.edge.away && !on_it()) {
            self.join = true;
            self.first = self.spawn(None);
        }
    }

    /// Whether they are on the map: who gets there by a script's plain move is too, once they
    /// stand on it. Not next to the place they were let go at because the map never came in.
    fn stands_on_it(&mut self, pos: [f32; 3], firm: bool) -> bool {
        if self.beside() {
            // Over it, on ground or not: what falls under it had no ground.
            self.arrived = true;
            return !self.failed;
        }
        let far = |d: Dest| (d.pos[0] - pos[0]).hypot(d.pos[1] - pos[1]) > 50.0;
        if firm && (!self.arrived || self.failed) && self.out().is_none_or(far) {
            self.arrived = true;
            self.failed = false;
        }
        self.arrived && !self.failed
    }

    /// They died while held: on the way in, the way in is still theirs.
    fn died(&mut self) {
        self.join = self.world.is_some()
            && !self.beside()
            && !self.arrived
            && !self.edge.away
            && !self.failed;
    }

    /// Where they come back who died at `at`; None: not ours to say (where they died, as ever).
    fn after_death(&mut self, at: [f32; 3]) -> Option<Dest> {
        let d = self.place_after_death(at);
        self.respawn = d;
        d
    }

    fn place_after_death(&mut self, at: [f32; 3]) -> Option<Dest> {
        let Some((_, w)) = &self.world else {
            // Their map stopped while they lay on it: there is nothing under that place now.
            return self
                .out()
                .filter(|_| self.was.as_ref().is_some_and(|w| over(w, at)));
        };
        // Inside its bounds however they got there, by a script's plain move too.
        let on_map = if w.beside() {
            // The game's own world is not this module's: they come back there as ever.
            self.held.as_ref().is_some_and(|h| over(w, h.hold.dest.pos))
        } else {
            (!self.edge.away && !self.failed && (self.arrived || self.held.is_some() || self.join))
                || self.row.in_a_row()
        };
        if !(on_map || over(w, at)) {
            return None;
        }
        self.respawns = self.respawns.wrapping_add(1);
        if let Some(d) = self.fresh(None) {
            return Some(d);
        }
        if self.row.fought() {
            return self.spawn(None);
        }
        // Every spawn killed them. The game's own world, then; if that did too, no more of it.
        self.failed = true;
        self.leave = self.out().is_none_or(|d| self.row.tried(d.pos));
        self.out()
    }

    fn stock(&self) -> Option<Stock> {
        // Already while the way back off the map is tried: that is the game's own ground.
        let off = self.failed
            || self
                .held
                .as_ref()
                .is_some_and(|h| h.hold.dest.goal.off_map());
        let (_, w) = self.world.as_ref().filter(|_| !off)?;
        let beside = w.beside().then(|| {
            let at = self.at.map(|p| [f64::from(p[0]), f64::from(p[1])]);
            Beside {
                ours: at.is_some_and(|p| w.beyond(p) <= ROUND_MAP || w.from_way(p) <= ROUND_WAY),
                water: at.map_or(0.0, |p| w.water_share(p) as f32),
            }
        });
        Some(Stock {
            serial: self.serial,
            hidden: w.stock_world == StockWorld::Hidden,
            water: w.water.map(|l| l.level as f32),
            bounds: w.bounds.map(f3),
            beside,
        })
    }

    /// The connection ended: nothing of its map is kept but the way back. `at`: where the player
    /// is; `near`: whether things of the map stand there.
    fn leave(&mut self, at: Option<[f32; 3]>, near: impl FnOnce() -> bool) -> Way {
        self.at = at.or(self.at);
        self.home = self.landing();
        let was = self.was.take();
        let w = self.world.take().map(|(_, w)| w).or(was);
        let on_it = !self.failed
            && w.zip(at).is_some_and(|(w, at)| {
                if w.beside() {
                    ours(&w, at, near)
                } else {
                    self.arrived && over(&w, at)
                }
            });
        self.serial = self.serial.wrapping_add(1);
        self.join = false;
        self.first = None;
        self.arrived = false;
        self.failed = false;
        self.loading = None;
        self.told = false;
        self.respawn = None;
        self.leave = false;
        self.scripts = None;
        self.sent = false;
        self.row = Default::default();
        self.edge = Edge::default();
        self.off.clear();
        self.others.clear();
        match (&self.held, self.out()) {
            (Some(h), _) if h.hold.dest.goal.off_map() => Way::Stay,
            (None, _) if !on_it => Way::Stay,
            (_, Some(out)) => Way::Back(out),
            (_, None) => Way::Free,
        }
    }

    fn spawns(&self) -> Vec<[f32; 3]> {
        self.world
            .iter()
            .flat_map(|(_, w)| w.spawns.iter().map(|s| f3(s.pos)))
            .collect()
    }

    /// A spawn to go to, one that didn't just kill them if there is one. `not`: tried already.
    fn spawn(&self, not: Option<usize>) -> Option<Dest> {
        self.fresh(not).or_else(|| self.pick(|i| Some(i) == not))
    }

    /// The same, or none if they died at every one just now.
    fn fresh(&self, not: Option<usize>) -> Option<Dest> {
        let spawns = self.spawns();
        self.pick(|i| Some(i) == not || self.row.tried(spawns[i]))
    }

    fn pick(&self, not: impl Fn(usize) -> bool) -> Option<Dest> {
        let seed = (self.me as usize).wrapping_add(self.respawns as usize);
        self.spawn_at(hold::choose(&self.spawns(), &self.others, seed, not)?)
    }

    fn spawn_at(&self, i: usize) -> Option<Dest> {
        let s = self.world.as_ref()?.1.spawns.get(i)?;
        Some(Dest {
            pos: f3(s.pos),
            heading: Some(s.heading as f32),
            goal: Goal::Spawn(i),
        })
    }

    /// The place in the game's own world they go to: where they came from, else the landing.
    fn out(&self) -> Option<Dest> {
        self.outside
            .map(|(pos, h)| Dest {
                pos,
                heading: Some(h),
                goal: Goal::Out,
            })
            .or_else(|| self.landing())
    }

    /// The landing nearest to them, of a map beside the game's own world.
    fn landing(&self) -> Option<Dest> {
        let Some(w) = self.world.as_ref().map(|(_, w)| w).or(self.was.as_ref()) else {
            return self.home;
        };
        let at = self.at.unwrap_or_else(|| f3(w.bounds[0]));
        let (i, l) = w.landing([at[0].into(), at[1].into()])?;
        Some(Dest {
            pos: f3(l.pos),
            heading: Some(l.heading as f32),
            goal: Goal::Landing(i),
        })
    }

    /// The places to try after `dest`, in order.
    fn next(&self, dest: &Dest, back: Option<Dest>) -> Vec<Dest> {
        let tried = match dest.goal {
            Goal::Spawn(i) => Some(i),
            _ => None,
        };
        let same = |d: &Dest| (0..3).all(|k| (d.pos[k] - dest.pos[k]).abs() < 1.0);
        let first = self.spawn(tried);
        // Then all the others: which one has ground isn't known.
        let rest = (0..self.spawns().len())
            .filter(|i| Some(*i) != tried)
            .filter_map(|i| self.spawn_at(i))
            .filter(|d| Some(d.goal) != first.map(|f| f.goal))
            .collect::<Vec<_>>();
        // The landing after the place they came from; it is that already where none is known.
        let landing = self.landing().filter(|_| self.outside.is_some());
        back.into_iter()
            .chain(first)
            .chain(rest)
            .chain(self.out())
            .chain(landing)
            .filter(|d| !same(d))
            .collect()
    }

    /// Takes the way in, or on: `body` (the player, or the car they drive) goes to `dest` and is
    /// held there. There is one hold: it takes the place of the one that runs.
    fn hold(&mut self, m: &Mod, why: Why, body: (Guid, bool), dest: Dest, back: Option<Dest>) {
        let now = Instant::now();
        let clearance = self
            .held
            .as_ref()
            .filter(|h| h.body == body.0)
            .map(|h| h.clearance)
            .or_else(|| tp::altitude(m, body.0).filter(|h| (0.2..=2.5).contains(h)))
            .unwrap_or(BODY);
        if let Some(old) = &mut self.held {
            old.tell(m);
        }
        // The one it takes the place of may have held another body.
        if let Some(old) = self.held.take_if(|h| h.body != body.0) {
            tp::freeze(m, old.body, false);
        }
        let instead = self.held.as_ref().map_or(String::new(), |h| {
            format!(
                ", in place of ({:?}) at {:?} after {:.1} s",
                h.why,
                h.hold.dest.goal,
                h.began.elapsed().as_secs_f32()
            )
        });
        m.log(&format!(
            "world map: holding ({why:?}) at {:?} {:?}{instead}",
            dest.goal, dest.pos
        ));
        let next = self.next(&dest, back);
        if !dest.goal.off_map() {
            self.failed = false;
        }
        self.lifted = None;
        self.join = false;
        self.first = None;
        self.sent = false;
        self.loading = None;
        let mut h = Held {
            hold: Hold::new(dest, next, now),
            why,
            body: body.0,
            car: body.1,
            clearance,
            began: now,
            clock: hold::Clock::new(now),
            looked: None,
            kept: Keep::default(),
            looks: Some(Vec::new()),
            asleep: hold::Asleep::default(),
            scene: None,
            counted: None,
            left: None,
            most: 0,
            ground: None,
            said: false,
        };
        h.keep(m, now);
        self.held = Some(h);
    }

    /// The hold is over: the body is free (`thaw`: not yet), the cover lifts.
    fn end(&mut self, m: &Mod, thaw: bool) {
        let Some(mut h) = self.held.take() else {
            return;
        };
        h.tell(m);
        if thaw && !tp::freeze(m, h.body, false) {
            m.log("world map: letting go was not confirmed");
        }
        self.lifted = Some(Instant::now());
        crate::ui::set_loading(None);
    }
}

/// What of the game's own may be moving the player now, for the log: its teleport, its scene load,
/// its player switch, its loading screen, a clock that stands still, a body it holds until the
/// ground of its own world is in.
fn moving(m: &Mod, body: Guid, car: bool) -> String {
    let on = |hash: u64| m.call(hash, &Args::new()).is_some_and(|r| r.bool());
    let its = |hash: u64| m.call(hash, &Args::new().guid(body)).is_some_and(|r| r.bool());
    #[cfg(windows)]
    let stands = !crate::live_pause::clock_running();
    #[cfg(not(windows))]
    let stands = false;
    [
        (on(n::IS_PLAYER_TELEPORT_ACTIVE), "teleport"),
        (on(n::IS_LOAD_SCENE_ACTIVE), "scene load"),
        (crate::roam::ending(m), "the save's script still ends"),
        (on(n::IS_PLAYER_SWITCH_IN_PROGRESS), "switch"),
        (on(n::GET_IS_LOADING_SCREEN_ACTIVE), "loading screen"),
        (stands, "clock stands"),
        (focus().is_some_and(|k| k != 0), "focus elsewhere"),
        (on(n::IS_SCREEN_FADED_OUT), "faded out"),
        (its(n::IS_ENTITY_WAITING_FOR_WORLD_COLLISION), "waits for collision"),
        (its(n::IS_ENTITY_ATTACHED), "attached"),
        (its(n::IS_ENTITY_STATIC), "static"),
        (
            !car && m
                .call(n::IS_PED_USING_ANY_SCENARIO, &Args::new().guid(body).int(0))
                .is_some_and(|r| r.bool()),
            "in a scenario",
        ),
    ]
    .iter()
    .filter(|(on, _)| *on)
    .map(|(_, name)| match scene_at().filter(|_| *name == "scene load") {
        Some([x, y, z]) => format!(", {name} at {x:.0} {y:.0} {z:.0}"),
        None => format!(", {name}"),
    })
    .collect()
}

/// The game's `CLEAR_FOCUS` body: `mov dword [focus kind], 0; ret`.
#[cfg(windows)]
const NO_FOCUS: crate::game_notice::Code =
    crate::game_notice::Code { rva: 0x588_5500, bytes: "C7 05 ?? ?? ?? ?? 00 00 00 00 C3" };

/// What the game loads its world around: 0 the player, 1 an entity, 2 a place a script set.
#[cfg(windows)]
fn focus() -> Option<u32> {
    let base = crate::live_pause::base().filter(|_| crate::game_notice::holds(&NO_FOCUS))?;
    // SAFETY: the bytes checked above are the store to this global: its address is beside them.
    unsafe {
        let at = base + NO_FOCUS.rva;
        let off = std::ptr::read_unaligned((at + 2) as *const i32) as isize;
        Some(std::ptr::read_volatile((at + 10).wrapping_add_signed(off) as *const u32))
    }
}
#[cfg(not(windows))]
fn focus() -> Option<u32> {
    None
}

/// The end of the game's `LOAD_SCENE_START`: `mov byte [started], 1; mov [who], ecx; ret`. Where the
/// scene is stands 0x14 after the first.
#[cfg(windows)]
const SCENE_BEGUN: crate::game_notice::Code =
    crate::game_notice::Code { rva: 0x276_1310, bytes: "C6 05 ?? ?? ?? ?? 01 89 0D ?? ?? ?? ?? C3" };

/// The place whose scene the game loads, or loaded last.
#[cfg(windows)]
fn scene_at() -> Option<[f32; 3]> {
    let base = crate::live_pause::base().filter(|_| crate::game_notice::holds(&SCENE_BEGUN))?;
    // SAFETY: as in [`focus`]; the place is part of the same block of globals.
    unsafe {
        let at = base + SCENE_BEGUN.rva;
        let off = std::ptr::read_unaligned((at + 2) as *const i32) as isize;
        Some(std::ptr::read_unaligned((at + 7).wrapping_add_signed(off).wrapping_add(0x14) as *const [f32; 3]))
    }
}
#[cfg(not(windows))]
fn scene_at() -> Option<[f32; 3]> {
    None
}

/// Has the game load its world around the player again, where a script of the save's left it
/// somewhere else.
fn focus_back(m: &Mod) {
    if let Some(kind) = focus().filter(|&k| k != 0) {
        m.call(n::CLEAR_FOCUS, &Args::new());
        m.log(&format!("world map: the game's focus was elsewhere (kind {kind}): given back to the player"));
    }
}

/// How wide the scene is that the game is asked to load around the place (m).
const SCENE: f32 = 60.0;

/// Ends the game's own teleport or scene load, if one runs: it would take the player to its own
/// place while they are held at ours.
fn end_moves(m: &Mod) {
    for (active, stop, name) in [
        (n::IS_PLAYER_TELEPORT_ACTIVE, n::STOP_PLAYER_TELEPORT, "teleport"),
        (n::IS_LOAD_SCENE_ACTIVE, n::LOAD_SCENE_STOP, "scene load"),
    ] {
        if m.call(active, &Args::new()).is_some_and(|r| r.bool()) {
            m.call(stop, &Args::new());
            m.log(&format!("world map: the game's own {name} ended"));
        }
    }
}

impl Held {
    /// Where the body goes for the place.
    fn body_at(&self) -> [f32; 3] {
        let d = &self.hold.dest;
        let up = if d.goal.on_ground() {
            self.clearance
        } else {
            0.0
        };
        [d.pos[0], d.pos[1], d.pos[2] + up]
    }

    /// Brings the body to the place and keeps it frozen there ([`hold::Keep`] says how).
    fn keep(&mut self, m: &Mod, now: Instant) {
        let to = v3(self.body_at());
        let off = game::coords(m, self.body).map(|at| at.distance(to));
        let frozen = entity::is_entity_frozen(m, self.body);
        let step = self.kept.step(now, off, frozen);
        if self.why == Why::Join {
            self.wake(m, now, frozen == Some(true) && off.is_some_and(|d| d <= hold::DRIFT));
        }
        if let Some(looks) = self.looks.as_mut().filter(|l| l.len() < LOOKS) {
            let sign = |b: Option<bool>| b.map_or('?', |b| if b { 'y' } else { 'n' });
            looks.push(format!(
                "{} ms: {:.1} m off, {:.0} m/s, frozen {}, collision {}, {} to come ({}), ground {}{}{}",
                now.saturating_duration_since(self.began).as_millis(),
                off.unwrap_or(f32::NAN),
                world::speed(m, self.body),
                sign(frozen),
                sign(entity::has_collision_loaded_around_entity(m, self.body)),
                self.left.map_or(-1, |n| n as i64),
                crate::map_objects::solids_near(self.hold.dest.pos, NEAR),
                self.ground.map_or("none".to_owned(), |z| format!("{z:.1}")),
                moving(m, self.body, self.car),
                step.map_or(String::new(), |s| format!(", {s:?}"))
            ));
            if looks.len() == LOOKS {
                self.tell(m);
            }
        }
        match step {
            None => {}
            Some(Step::Thaw) => {
                tp::freeze(m, self.body, false);
            }
            Some(Step::Put) => {
                let again = self.kept.again();
                let how = self.kept.how(self.why == Why::Join);
                if again <= 20 || again % 20 == 0 {
                    m.log(&format!(
                        "world map: put there (time {}, {how:?}) after {:.1} s: it was {:.0} m off",
                        again + 1,
                        now.saturating_duration_since(self.began).as_secs_f32(),
                        off.unwrap_or(f32::NAN)
                    ));
                }
                end_moves(m);
                // Our own map needs no asking for.
                if self.hold.dest.goal.off_map() {
                    tp::request(m, to);
                }
                self.put(m, to, how);
                world::set_velocity(m, self.body, Vector3::default());
                if let Some(h) = self.hold.dest.heading {
                    world::set_heading(m, self.body, h);
                }
            }
            Some(Step::Freeze) => {
                tp::freeze(m, self.body, true);
            }
        }
    }

    /// On the way in from the save the game's collision around the player stays off for some 6 s,
    /// though all that is solid is there (live 2026-12-23; after most other moves it is on in under
    /// two). Why isn't known: its focus goes back to the player, and if that isn't it, it is asked
    /// for the scene here once.
    fn wake(&mut self, m: &Mod, now: Instant, there: bool) {
        focus_back(m);
        let on = entity::has_collision_loaded_around_entity(m, self.body) != Some(false);
        if self.scene.is_some_and(|t| hold::scene_over(now.saturating_duration_since(t), on)) {
            self.scene = None;
            if m.call(n::IS_LOAD_SCENE_ACTIVE, &Args::new()).is_some_and(|r| r.bool()) {
                m.call(n::LOAD_SCENE_STOP, &Args::new());
            }
        }
        if self.asleep.due(now, there && self.left == Some(0) && !on) {
            let at = v3(self.hold.dest.pos);
            let took = m
                .call(n::LOAD_SCENE_START_SPHERE, &Args::new().vector(at).float(SCENE).int(0))
                .is_some_and(|r| r.bool());
            m.log(&format!("world map: no collision though everything is in: the game asked for the scene here, taken: {took}"));
            self.scene = took.then_some(now);
        }
    }

    /// Moves the body to `to`, `how` says in which way.
    fn put(&self, m: &Mod, to: Vector3, how: How) {
        if how == How::Tasks && !self.car {
            world::stop(m, self.body);
        }
        tp::move_no_offset(m, self.body, to);
    }

    /// Says what the first looks read, once, if the body was seen away from its place or it took long.
    fn tell(&mut self, m: &Mod) {
        if (self.said || self.began.elapsed() >= Duration::from_secs(3))
            && let Some(looks) = self.looks.take()
        {
            for some in looks.chunks(30) {
                m.log(&format!("world map: the body: {}", some.join(" | ")));
            }
        }
    }

    fn text(&self, name: Option<&str>) -> String {
        let name = name.unwrap_or("the map");
        match (self.hold.dest.goal, self.left) {
            (Goal::Out | Goal::Landing(_), _) => "Taking you back...".into(),
            (_, Some(left)) if left > 0 => format!(
                "Loading {name}: {} of {}",
                self.most.saturating_sub(left),
                self.most
            ),
            (_, None) => format!("Loading {name}..."),
            _ => format!("Loading {name}: looking for the ground"),
        }
    }
}

/// The highest ground on the line down from `from` to `to` at `x`, `y`: the game's own reading, or
/// what a line down hits first that is no person or vehicle (our own cars stand in it).
fn ground_at(m: &Mod, x: f32, y: f32, from: f32, to: f32) -> Option<f32> {
    let fits = |z: &f32| (to..=from).contains(z);
    let read = crate::ground::under(m, x, y, Some(from)).filter(fits);
    let mut top = from;
    let mut hit = None;
    // A line reaches 1000 m; what is passed (people, cars) starts it again below.
    for _ in 0..24 {
        let end = to.max(top - 900.0);
        if top - end < 0.05 {
            break;
        }
        match crate::raycast::cast(m, Vector3::new(x, y, top), Vector3::new(x, y, end)) {
            Some(h)
                if h.entity.is_some_and(|e| {
                    entity::is_entity_a_ped(m, e) == Some(true)
                        || entity::is_entity_a_vehicle(m, e) == Some(true)
                }) =>
            {
                top = h.at.z.min(top) - 0.3
            }
            Some(h) => {
                hit = Some(h.at.z);
                break;
            }
            None if end <= to => break,
            None => top = end,
        }
    }
    let hit = hit.filter(fits);
    match (read, hit) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// The ground for a place: near a spawn's own height, anywhere below a place asked for, the top
/// where no height was. `w`: the world, for a place on its map only: its water is not the game's
/// own. `wet`: the map has no ground there, only that water ([`hold::Hold::wet`]).
fn ground_for(m: &Mod, d: &Dest, w: Option<&World>, wet: bool) -> Option<f32> {
    let [x, y, z] = d.pos;
    let (low, high) = w.map_or((-200.0, 1500.0), |w| {
        (w.bounds[0][2] as f32, w.bounds[1][2] as f32)
    });
    match d.goal {
        Goal::Spawn(_) | Goal::Landing(_) => ground_at(m, x, y, z + 2.0, z - 4.0),
        Goal::Top => ground_at(m, x, y, high.max(z) + 1.0, low.min(z - 10.0)),
        // Over the map's water they swim.
        _ => ground_at(m, x, y, z + 1.5, low.min(z - 50.0)).or_else(|| {
            let level = w.filter(|_| wet)?.water?.level as f32;
            (level <= z + 1.5).then_some(level)
        }),
    }
}

/// The player, or the car they drive: what a move takes. None while a seat isn't theirs to move.
fn body(m: &Mod) -> Option<(Guid, bool)> {
    let me = game::player_ped(m)?;
    match world::vehicle_of(m, me) {
        None => Some((me, false)),
        Some(car) => (world::ped_in_seat(m, car, -1) == Some(me)).then_some((car, true)),
    }
}

/// The world file of resource `owner`, which starts: `files` is its bundle.
pub(crate) fn load(
    m: &Mod,
    owner: &str,
    files: &std::collections::BTreeMap<String, String>,
    area: bool,
) {
    let world = match sixm_script::world_file::of_bundle(files) {
        None => return,
        Some(_) if area => {
            m.log(&format!(
                "world map: [{owner}] an area resource gives no world"
            ));
            return;
        }
        Some(Err(e)) => {
            m.log(&format!(
                "world map: [{owner}] its world file is not used: {e}"
            ));
            return;
        }
        Some(Ok(w)) => Arc::new(w),
    };
    with(|s| {
        if let Some((other, _)) = s.world.as_ref().filter(|(o, _)| o != owner) {
            m.log(&format!(
                "world map: [{owner}] not used: {other} gives the world already"
            ));
            return;
        }
        m.log(&format!(
            "world map: [{owner}] {:?}, {} spawns",
            world.name,
            world.spawns.len()
        ));
        let near = world.clone();
        s.came(owner, world, || {
            game::player_ped(m)
                .and_then(|p| game::coords(m, p))
                .is_some_and(|p| over(&near, [p.x, p.y, p.z]))
        });
    });
}

/// `owner` stopped or never ran: its world goes, and so does its word on the edges.
pub(crate) fn release(m: &Mod, owner: &str) {
    with(|s| {
        s.off.remove(owner);
        let Some((_, w)) = s.world.take_if(|(o, _)| o == owner) else {
            return;
        };
        m.log(&format!("world map: [{owner}] gone"));
        s.serial = s.serial.wrapping_add(1);
        s.join = false;
        s.first = None;
        s.respawn = None;
        let on_it = (s.arrived || w.beside()) && !s.edge.away && s.held.is_none();
        let at = body(m).and_then(|b| Some((b, game::coords(m, b.0)?)));
        if let Some((_, p)) = at {
            s.at = Some([p.x, p.y, p.z]);
        }
        s.was = Some(w.clone());
        let on_it = on_it.then_some(at).flatten().filter(|(_, p)| {
            let p = [p.x, p.y, p.z];
            if w.beside() {
                ours(&w, p, || things_near(p))
            } else {
                over(&w, p)
            }
        });
        // Still on it: held where they are while the resource restarts, then taken off it.
        if let Some((b, p)) = on_it {
            let here = Dest {
                pos: [p.x, p.y, p.z],
                heading: None,
                goal: Goal::Place,
            };
            s.hold(m, Why::Restart, b, here, None);
        }
    });
}

/// The connection ended: the map goes with it, and the player goes back to where they came from.
pub(crate) fn disconnected(m: &Mod) {
    with(|s| {
        let at = game::player_ped(m)
            .and_then(|p| game::coords(m, p))
            .map(|p| [p.x, p.y, p.z]);
        let way = s.leave(at, || at.is_some_and(things_near));
        let me = body(m).or_else(|| game::player_ped(m).map(|p| (p, false)));
        match (way, me) {
            (Way::Stay, _) => {}
            (Way::Back(out), Some(b)) => s.hold(m, Why::Left, b, out, None),
            _ => s.end(m, true),
        }
    });
}

/// The mod unloads: nobody stays frozen, or on a map that goes with it.
pub(crate) fn stop(m: &Mod) {
    disconnected(m);
    with(|s| {
        if let Some(h) = &s.held {
            tp::freeze(m, h.body, false);
            tp::move_no_offset(m, h.body, v3(h.body_at()));
        }
        s.end(m, true);
    });
}

/// A teleport of FasterMP's (`body`: the player, or the car they drive) to `to`; `top`: its height
/// is not known. True: it touches the map, or the player is held already, and this module does it.
pub(crate) fn take(m: &Mod, body: (Guid, bool), to: Vector3, top: bool) -> bool {
    if !ON.load(Relaxed) || !crate::story::free(m) {
        return false;
    }
    let from = game::coords(m, body.0).map(|p| [p.x, p.y, p.z]);
    with(|s| {
        let held = s.held.is_some();
        let Some((_, w)) = &s.world else { return false };
        let inside = |p: [f32; 3]| over(w, p);
        let to_it = [to.x, to.y, to.z];
        let touches = if w.beside() {
            // Off it is a teleport as on any server, but the bridge takes its time to come.
            inside(to_it) || w.on_way([to.x.into(), to.y.into()])
        } else {
            inside(to_it) || from.is_some_and(inside)
        };
        if !(held || touches) {
            // Sent elsewhere before the way in began: that is where they are to be.
            if std::mem::take(&mut s.join) {
                s.first_outside(m, body.0);
                s.first = None;
                s.edge.away = true;
            }
            return false;
        }
        // Back to where they stand now; while held, to where they stood before.
        let back = if let Some(h) = &s.held {
            h.hold.back()
        } else {
            tp::altitude(m, body.0)
                .is_some_and(|h| h <= 2.5)
                .then_some(from)
                .flatten()
                .or_else(|| s.edge.last().map(|(p, _)| p))
                .map(|pos| Dest {
                    pos,
                    heading: None,
                    goal: Goal::Back,
                })
        };
        s.first_outside(m, body.0);
        let dest = s.place([to.x, to.y, to.z], top);
        s.hold(m, Why::Teleport, body, dest, back);
        true
    })
}

/// A script sends the player to `to` before the way in began: it ends there, then, and begins now.
/// There is nothing to move yet, so nothing that would refuse a teleport can lose them the place.
pub(crate) fn on_the_way(to: Vector3, top: bool) -> bool {
    ON.load(Relaxed) && with(|s| s.redirect([to.x, to.y, to.z], top))
}

impl State {
    /// Where the player is before they come onto the map: where they go when they leave it.
    fn first_outside(&mut self, m: &Mod, g: Guid) {
        if self.arrived || self.held.is_some() {
            return;
        }
        if let (Some(p), Some(h)) = (game::coords(m, g), world::heading(m, g)) {
            self.came_from([p.x, p.y, p.z], h);
        }
    }

    /// A place on the map itself is no way back off it, if another is known.
    fn came_from(&mut self, at: [f32; 3], heading: f32) {
        let on_it = self.world.as_ref().is_some_and(|(_, w)| over(w, at));
        self.at = Some(at);
        if self.beside() {
            // Nor is one on the bridge: that goes with the map. The landing, then.
            let way = |w: &World| w.on_way([at[0].into(), at[1].into()]);
            let gone = on_it || self.world.as_ref().is_some_and(|(_, w)| way(w));
            self.outside = (!gone).then_some((at, heading));
        } else if !(on_it && self.outside.is_some()) {
            self.outside = Some((at, heading));
        }
    }
}

/// Where a player who died at `at` comes back when no script says: one of the world's spawns, not
/// one that killed them just now. None: no world, or they died off its map where a script (or the
/// staff) had sent them: where they died, as ever.
pub(crate) fn respawn_place(m: &Mod, at: Vector3) -> Option<(Vector3, f32)> {
    let (d, left) = with(|s| {
        let d = s.after_death([at.x, at.y, at.z]);
        let out = d.is_some_and(|d| d.goal.off_map());
        (d, out && s.world.is_some())
    });
    if left {
        m.log("world map: died at every spawn right after arriving; off the map");
        crate::ui::notify(
            m,
            "You died at every spawn of this server's map right after arriving. You are taken off it.",
            15_000,
        );
    }
    let d = d?;
    let up = if d.goal.on_ground() { BODY } else { 0.0 };
    Some((
        v3([d.pos[0], d.pos[1], d.pos[2] + up]),
        d.heading.unwrap_or(0.0),
    ))
}

/// We died (`fought`: another player did it).
pub(crate) fn fell(fought: bool) {
    if ON.load(Relaxed) {
        with(|s| s.row.died(Instant::now(), fought));
    }
}

/// Whether a script's place for the respawn killed them just now: not that one again.
pub(crate) fn used_up(at: Vector3) -> bool {
    ON.load(Relaxed)
        && with(|s| s.world.is_some() && !s.row.fought() && s.row.tried([at.x, at.y, at.z]))
}

/// Whether a respawn at `at` is this module's to look after: it isn't waited for there.
pub(crate) fn covers(at: Vector3) -> bool {
    ON.load(Relaxed)
        && with(|s| {
            s.world
                .as_ref()
                .is_some_and(|(_, w)| over(w, [at.x, at.y, at.z]))
        })
}

/// The player came back to life at `at`: held there until it can carry them.
pub(crate) fn respawned(m: &Mod, at: Vector3, heading: f32) {
    if !ON.load(Relaxed) {
        return;
    }
    let Some(me) = game::player_ped(m) else {
        return;
    };
    with(|s| {
        let given = s
            .respawn
            .take()
            .filter(|d| (d.pos[0] - at.x).hypot(d.pos[1] - at.y) < 3.0);
        s.row.put(Instant::now(), [at.x, at.y, at.z]);
        let here = [at.x, at.y, at.z];
        if given.is_none() && !s.world.as_ref().is_some_and(|(_, w)| over(w, here)) {
            return;
        }
        let dest = given.unwrap_or(Dest {
            pos: here,
            heading: Some(heading),
            goal: Goal::Place,
        });
        let back = s.edge.last().map(|(pos, h)| Dest {
            pos,
            heading: Some(h),
            goal: Goal::Back,
        });
        s.first_outside(m, me);
        s.hold(m, Why::Respawn, (me, false), dest, back);
    });
}

/// The game brought the player back itself, at a place of its own: off the map, they arrive again.
pub(crate) fn came_back(m: &Mod) {
    if !ON.load(Relaxed) {
        return;
    }
    let at = game::player_ped(m).and_then(|p| game::coords(m, p));
    with(|s| {
        if let Some(p) = at {
            s.row.put(Instant::now(), [p.x, p.y, p.z]);
        }
        let off = s
            .world
            .as_ref()
            .zip(at)
            .is_some_and(|((_, w), p)| !over(w, [p.x, p.y, p.z]));
        if off && s.arrived && !s.beside() && !s.edge.away && s.held.is_none() {
            s.join = true;
        }
    });
}

/// Where area resources are to be asked for first: the place the player is on the way to.
pub(crate) fn heading_to() -> Option<[f32; 3]> {
    if !ON.load(Relaxed) {
        return None;
    }
    with(|s| {
        s.held
            .as_ref()
            .map(|h| h.hold.dest.pos)
            .or(s.first.filter(|_| s.join).map(|d| d.pos))
    })
}

/// The places the hold went on from, for want of ground: area resources that run or load there are
/// kept while there is room, as it may come back to them.
pub(crate) fn been() -> Vec<[f32; 2]> {
    if !HOLDING.load(Relaxed) {
        return Vec::new();
    }
    with(|s| {
        let h = s.held.as_ref();
        h.map_or(Vec::new(), |h| {
            h.hold.been().iter().map(|p| [p[0], p[1]]).collect()
        })
    })
}

/// How near the place an area resource must be to be waited for.
pub(crate) fn near() -> f32 {
    NEAR
}

/// The resources' word: `left` of those that run everywhere are still to start.
pub(crate) fn scripts(left: usize) {
    with(|s| match left {
        0 => {
            s.scripts.get_or_insert_with(Instant::now);
        }
        _ => s.scripts = None,
    })
}

/// The resources' word: `left` of them are still to run at `at`.
pub(crate) fn loading(at: [f32; 3], left: usize) {
    with(|s| s.loading = Some((at, left)));
}

/// Each tick with a connection: tells the server while we hold, and learns who is where.
pub(crate) fn feed(client: &Client, view: Option<&View>) {
    if !ON.load(Relaxed) {
        return;
    }
    let say = with(|s| {
        if let Some(v) = view {
            s.me = v.id.unwrap_or(0);
            s.others.clear();
            s.others.extend(
                v.states
                    .iter()
                    .filter(|(id, _)| Some(**id) != v.id)
                    .map(|(_, (st, _))| st.pos),
            );
        }
        let on = s.held.is_some() && s.world.is_some();
        (on != s.told).then(|| {
            s.told = on;
            on
        })
    });
    if let Some(on) = say {
        client.emit(larp_net::world::ARRIVING, vec![on.into()]);
    }
}

/// How dark the cover is: black while held, but for a map that only restarts.
pub(crate) fn cover() -> f32 {
    if !ON.load(Relaxed) {
        return 0.0;
    }
    with(|s| match (&s.held, s.lifted) {
        (Some(h), _) if h.why == Why::Restart && h.hold.dest.goal == Goal::Place => 0.0,
        (Some(_), _) => 1.0,
        _ if s.join && s.waiting.is_some() => 1.0,
        (None, Some(t)) if t.elapsed() < LIFT => {
            1.0 - t.elapsed().as_secs_f32() / LIFT.as_secs_f32()
        }
        (None, Some(_)) => {
            s.lifted = None;
            0.0
        }
        _ => 0.0,
    })
}

/// Every tick, after the teleports.
pub(crate) fn tick(m: &Mod) {
    if !ON.load(Relaxed) {
        return;
    }
    let free = crate::story::free(m);
    let leave = with(|s| {
        if std::mem::take(&mut s.leave) {
            if game::player_ped(m).is_some_and(|p| tp::alive(m, p)) {
                return Some(
                    "This server's map kills you wherever you arrive. You left the server.",
                );
            }
            s.leave = true;
        }
        if !free {
            // Story mode: the game moves its player itself.
            s.end(m, true);
            return None;
        }
        if s.join {
            s.begin_join(m);
        }
        if s.waiting.is_some() && !s.join {
            s.waiting = None;
            if s.held.is_none() {
                // Sent off the map, or it went: nothing to wait for.
                s.lifted = Some(Instant::now());
                crate::ui::set_loading(None);
            }
        }
        s.second(m);
        if s.held.is_some() {
            s.held_tick(m);
        } else {
            s.edge_tick(m);
        }
        None
    });
    if let Some(why) = leave {
        crate::ui::notify(m, why, 15_000);
        // Calls [`disconnected`], which takes the player back to where they came from.
        crate::net::leave_for_good(m);
    }
}

impl State {
    fn place(&self, mut pos: [f32; 3], top: bool) -> Dest {
        if top {
            // No height to begin with: about where players arrive.
            pos[2] = self.spawns().first().map_or(0.0, |p| p[2]) + 2.0;
        }
        Dest {
            pos,
            heading: None,
            goal: if top { Goal::Top } else { Goal::Place },
        }
    }

    fn redirect(&mut self, to: [f32; 3], top: bool) -> bool {
        let on_it = self.world.as_ref().is_some_and(|(_, w)| over(w, to));
        if !on_it || !self.join || self.held.is_some() {
            return false;
        }
        self.first = Some(self.place(to, top));
        self.sent = true;
        true
    }

    /// Whether the way in begins now, or a script gets its moment to send them elsewhere first (a
    /// saved position): the wait for the place would start twice.
    fn may_begin(&mut self, now: Instant) -> bool {
        let since = *self.waiting.get_or_insert(now);
        let asked = self
            .scripts
            .is_some_and(|t| now.saturating_duration_since(t) >= SCRIPTS);
        self.arrived || self.sent || asked || now.saturating_duration_since(since) >= SCRIPTS_MOST
    }

    /// The game loads its scene again a while after the way in from the save ([`hold::second`]): held
    /// once more where they are, if they were let go before that.
    fn second(&mut self, m: &Mod) {
        let Some(came) = self.came else { return };
        let dark = m.call(n::IS_SCREEN_FADED_OUT, &Args::new()).is_some_and(|r| r.bool());
        let Some(hold) = hold::second(came.elapsed(), self.held.is_some(), dark) else { return };
        self.came = None;
        if !hold {
            return;
        }
        let Some(me) = game::player_ped(m) else { return };
        let car = world::vehicle_of(m, me);
        let body = car.unwrap_or(me);
        let Some(p) = game::coords(m, body) else { return };
        if self.world.as_ref().is_some_and(|(_, w)| over(w, [p.x, p.y, p.z])) {
            m.log(&format!("world map: the game loads its scene again, {:.1} s after the way in began", came.elapsed().as_secs_f32()));
            let here = Dest { pos: [p.x, p.y, p.z], heading: None, goal: Goal::Place };
            self.hold(m, Why::Restart, (body, car.is_some()), here, None);
        }
    }

    /// The way in begins once the player can be taken: in the world, alive, nobody else moving them.
    fn begin_join(&mut self, m: &Mod) {
        let Some(me) = game::player_ped(m) else {
            return;
        };
        if !tp::alive(m, me)
            || !world::screen_faded_in(m)
            || crate::spectator::active()
            || crate::spectate::watching().is_some()
            || crate::gamemode::noclipping()
            || tp::busy()
            || crate::player_attach::me_held()
        {
            // Dead, or somebody else's for now: no cover over that.
            if self.waiting.take().is_some() {
                crate::ui::set_loading(None);
            }
            return;
        }
        if game::in_any_vehicle(m, me) != Some(false) {
            // They arrive on foot; out by the next tick.
            world::stop(m, me);
            return;
        }
        if !self.may_begin(Instant::now()) {
            let name = self.world.as_ref().map(|(_, w)| w.name.clone());
            crate::ui::set_loading(name.map(|n| format!("Loading {n}...")));
            return;
        }
        let Some(dest) = self.first.or_else(|| self.spawn(None)) else {
            self.join = false;
            return;
        };
        let why = if self.arrived {
            Why::Respawn
        } else {
            Why::Join
        };
        self.first_outside(m, me);
        self.hold(m, why, (me, false), dest, None);
    }

    /// One tick of the hold.
    fn held_tick(&mut self, m: &Mod) {
        let now = Instant::now();
        let world = self.world.as_ref().map(|(_, w)| w.clone());
        let Some(h) = self.held.as_mut() else {
            return;
        };
        let Some(me) = game::player_ped(m) else {
            return;
        };
        let time = h.clock.at(now);
        // A new character (a skin), or out of the car: the player it is.
        let gone = if h.car {
            world::vehicle_of(m, me) != Some(h.body)
        } else {
            h.body != me
        };
        if gone {
            tp::freeze(m, h.body, false);
            (h.body, h.car, h.kept, h.clearance) = (me, false, Keep::default(), BODY);
        }
        if h.looked.is_some_and(|t| now.duration_since(t) < LOOK) {
            return;
        }
        h.looked = Some(now);
        if h.counted.is_none_or(|t| now.duration_since(t) >= COUNT) {
            h.counted = Some(now);
            let d = h.hold.dest;
            let things = crate::map_objects::to_come(d.pos, NEAR);
            let resources = self.loading.filter(|(at, _)| *at == d.pos).map(|(_, n)| n);
            // Off the map there is only the game's own ground to wait for.
            h.left = if d.goal.off_map() || (world.is_none() && h.why == Why::Left) {
                Some(0)
            } else {
                resources.map(|n| n + things)
            };
            h.most = h.most.max(h.left.unwrap_or(0));
            // No height was given: as high as what is placed there.
            if d.goal == Goal::Top
                && !h.hold.watched()
                && let Some(z) = crate::map_objects::height_near(d.pos, NEAR)
                    .filter(|z| (z - d.pos[2]).abs() > 30.0)
            {
                h.hold.dest.pos[2] = z;
                h.kept = Keep::default();
                self.loading = None;
            }
        }
        if !h.hold.watched() {
            h.keep(m, now);
        }
        let at = game::coords(m, h.body);
        // The game may refuse a move, or take it back: ground there says nothing then.
        let there = at.is_some_and(|p| p.distance(v3(h.body_at())) <= hold::DRIFT);
        if !there && !h.hold.watched() && !std::mem::replace(&mut h.said, true) {
            m.log(&format!(
                "world map: not there yet: at {at:?}, frozen {:?}",
                entity::is_entity_frozen(m, h.body)
            ));
        }
        let dest = h.hold.dest;
        let map = world.as_deref().filter(|w| over(w, dest.pos));
        h.ground = (there || h.hold.watched())
            .then(|| ground_for(m, &dest, map, h.hold.wet(time)))
            .flatten()
            // Beside the bridge there is sea: on it, not on its floor.
            .map(|z| {
                let way = |w: &World| w.on_way([dest.pos[0].into(), dest.pos[1].into()]);
                if world.as_deref().is_some_and(way) {
                    z.max(0.0)
                } else {
                    z
                }
            });
        // Far from where they were let go: put there by something else if they are on the same side
        // of the map's edge and over ground. The game's own way back leads off the map.
        let elsewhere = h.hold.watched()
            && at.is_some_and(|p| {
                let on = |p: [f32; 3]| world.as_deref().is_some_and(|w| over(w, p));
                (p.x - dest.pos[0]).hypot(p.y - dest.pos[1]) >= hold::FAR
                    && on([p.x, p.y, p.z]) == on(dest.pos)
                    && ground_at(m, p.x, p.y, p.z + 0.5, p.z - 50.0).is_some()
            });
        let seen = Seen {
            alive: tp::alive(m, me),
            z: at.map_or(f32::INFINITY, |p| {
                hold::height((p.x - dest.pos[0]).hypot(p.y - dest.pos[1]), p.z)
            }),
            left: h.left,
            ground: h.ground,
            world: world.is_some(),
            elsewhere,
        };
        let act = h.hold.step(time, &seen);
        if !matches!(act, Act::Dead) {
            self.row.put(now, dest.pos);
        }
        match act {
            Act::Wait => {}
            Act::Go(d) => {
                m.log(&format!("world map: no ground there after {:.1} s ({:?} still to come); trying {:?} {:?}",
                    h.began.elapsed().as_secs_f32(), h.left, d.goal, d.pos));
                (h.kept, h.counted, h.left) = (Keep::default(), None, None);
                h.keep(m, now);
                self.loading = None;
            }
            Act::Again => {
                m.log(&format!(
                    "world map: the ground did not carry them (now at {at:?}); held there again"
                ));
                (h.kept, h.counted) = (Keep::default(), None);
                h.keep(m, now);
            }
            Act::LetGo(ground) => {
                m.log(&format!(
                    "world map: ground {:?} after {:.1} s, {:?} still to come; setting them down",
                    h.ground,
                    h.began.elapsed().as_secs_f32(),
                    h.left
                ));
                let mut at = h.body_at();
                if let Some(g) = ground {
                    at[2] = g + h.clearance;
                }
                // Free first, then moved: see [`Keep`].
                tp::freeze(m, h.body, false);
                tp::move_no_offset(m, h.body, v3(at));
                world::set_velocity(m, h.body, Vector3::default());
                if let Some(d) = h.hold.dest.heading {
                    world::set_heading(m, h.body, d);
                }
            }
            Act::Done => {
                let d = h.hold.dest;
                let on_it = world.as_ref().is_some_and(|w| over(w, d.pos));
                // The map never came in: they stand in the game's own world.
                let said = self.failed;
                self.failed = d.goal.off_map() && world.is_some();
                if world.is_some() {
                    self.arrived |= on_it;
                    self.edge.away = !on_it;
                } else {
                    // The map is gone and they are off it: a next one is arrived at anew.
                    self.arrived = false;
                    self.home = None;
                }
                m.log(&if elsewhere {
                    format!(
                        "world map: moved from {:?} to {at:?} by something else: let go there",
                        d.goal
                    )
                } else {
                    format!("world map: standing at {:?}: let go", d.goal)
                });
                if self.failed && !said {
                    crate::ui::notify(
                        m,
                        "This server's map could not be loaded here. You are where you came from.",
                        10_000,
                    );
                }
                self.came = self.held.as_ref().filter(|h| h.why == Why::Join).map(|h| h.began);
                self.end(m, true);
                return;
            }
            Act::Dead => {
                m.log("world map: died while held");
                self.died();
                self.end(m, true);
                return;
            }
            Act::GiveUp => {
                // The map is gone, and nothing is better than where they are.
                m.log("world map: no ground anywhere");
                self.end(m, true);
                return;
            }
        }
        let text = self
            .held
            .as_ref()
            .map(|h| h.text(world.as_ref().map(|w| w.name.as_str())));
        crate::ui::set_loading(text);
    }

    /// The edges of the map, a few times a second.
    fn edge_tick(&mut self, m: &Mod) {
        let now = Instant::now();
        if self.looked.is_some_and(|t| now.duration_since(t) < COUNT) {
            return;
        }
        self.looked = Some(now);
        let Some(w) = self.world.as_ref().map(|(_, w)| w.clone()) else {
            return;
        };
        let Some(me) = game::player_ped(m) else {
            return;
        };
        if !tp::alive(m, me) || tp::pending() || !self.off.is_empty() {
            return;
        }
        let whole = body(m);
        let g = whole.map_or(me, |(g, _)| g);
        let (Some(p), Some(heading)) = (game::coords(m, g), world::heading(m, g)) else {
            return;
        };
        let flying = whole.is_some_and(|(g, car)| {
            car && world::model_of(m, g).is_some_and(|k| crate::flight::flies(m, k))
        });
        let ours = whole.is_some()
            && !flying
            && !crate::gamemode::noclipping()
            && !crate::spectator::active()
            && crate::spectate::watching().is_none()
            && !crate::player_attach::me_held();
        let pos = [p.x, p.y, p.z];
        if w.beside() && !over(&w, pos) {
            self.off_it(pos);
            return;
        }
        let firm = ours && over(&w, pos) && ground_at(m, p.x, p.y, p.z + 0.5, p.z - 2.5).is_some();
        if !self.stands_on_it(pos, firm) {
            return;
        }
        let Some(put) = self.edge.step(
            now,
            &edge::Seen {
                pos,
                heading,
                ours,
                firm,
            },
            &w.bounds,
        ) else {
            return;
        };
        m.log(&format!("world map: off the map at {pos:?}: {put:?}"));
        let dest = match put {
            Put::Stood(pos, h) => Some(Dest {
                pos,
                heading: Some(h),
                goal: Goal::Back,
            }),
            Put::Spawn => self.spawn(None),
        };
        if let Some(dest) = dest {
            let b = whole.unwrap_or((me, false));
            self.hold(m, Why::Edge, b, dest, None);
        }
    }
}

/// `mod sixm world`: the map and the hold now, and how the ground reads under the player.
pub(crate) fn status(m: &Mod) -> String {
    let mut out = with(|s| {
        let mut t = match &s.world {
            Some((o, w)) => format!(
                "world {:?} from {o}: bounds {:?}, {} spawns, stock {:?}, water {:?}{}\n",
                w.name,
                w.bounds,
                w.spawns.len(),
                w.stock_world,
                w.water,
                s.stock().and_then(|t| t.beside).map_or(String::new(), |b| {
                    let where_ = if s.at.is_some_and(|p| over(w, p)) {
                        "on the map"
                    } else if b.ours {
                        "round it or on the way over"
                    } else {
                        "in the game's own world"
                    };
                    format!(
                        ", landings {:?}; you are {where_}, water share {:.2}",
                        w.landings.iter().map(|l| l.pos).collect::<Vec<_>>(),
                        b.water
                    )
                })
            ),
            None => "no world runs\n".into(),
        };
        if let Some(h) = &s.held {
            t += &format!(
                "held {:.1} s ({:?}) at {:?} {:?}: {:?} to come, ground {:?}, let go {}\n",
                h.began.elapsed().as_secs_f32(),
                h.why,
                h.hold.dest.goal,
                h.hold.dest.pos,
                h.left,
                h.ground,
                h.hold.watched()
            );
        }
        t + &format!(
            "arrived {}, away {}, failed {}, edges off by {:?}, came from {:?}, last stood {:?}",
            s.arrived,
            s.edge.away,
            s.failed,
            s.off,
            s.outside,
            s.edge.last()
        )
    });
    if let Some((me, p)) = game::player_ped(m).and_then(|me| Some((me, game::coords(m, me)?))) {
        let hit = crate::raycast::cast(
            m,
            Vector3::new(p.x, p.y, p.z + 0.5),
            Vector3::new(p.x, p.y, p.z - 50.0),
        );
        out += &format!(
            "\nyou at {p}: game's ground {:?}, line down {:?}, height over ground {:?}, collision loaded {:?}, {} solid thing(s) to come",
            crate::ground::under(m, p.x, p.y, Some(p.z + 0.5)),
            hit.map(|h| (h.at.z, h.entity.is_some())),
            tp::altitude(m, me),
            entity::has_collision_loaded_around_entity(m, me),
            crate::map_objects::to_come([p.x, p.y, p.z], NEAR)
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world(text: &str) -> Arc<World> {
        Arc::new(sixm_script::world_file::read(text).unwrap())
    }

    fn state() -> State {
        let w = world(
            r#"{"version":1,"name":"Harbor","bounds":[[-100,-100,-10],[100,100,50]],
            "spawns":[{"pos":[0,0,1],"heading":0},{"pos":[50,0,1],"heading":90}],"stock_world":"hidden","water":{"level":2}}"#,
        );
        State {
            world: Some(("harbor".into(), w)),
            outside: Some(([900.0, 0.0, 30.0], 10.0)),
            arrived: true,
            ..State::default()
        }
    }

    const ON_IT: Option<[f32; 3]> = Some([5.0, 5.0, 1.0]);
    const OFF: Option<[f32; 3]> = Some([900.0, 5.0, 30.0]);

    #[test]
    fn the_places_after_the_first_are_other_ones() {
        let s = state();
        let first = s.spawn(None).unwrap();
        assert_eq!(first.goal, Goal::Spawn(0));
        let stood = Dest {
            pos: [5.0, 5.0, 2.0],
            heading: None,
            goal: Goal::Back,
        };
        let goals = |d: &Dest, b| s.next(d, b).iter().map(|d| d.goal).collect::<Vec<_>>();
        assert_eq!(goals(&first, None), [Goal::Spawn(1), Goal::Out]);
        assert_eq!(
            goals(&first, Some(stood)),
            [Goal::Back, Goal::Spawn(1), Goal::Out]
        );
        // Not back to the place that just failed.
        assert_eq!(
            goals(&stood, Some(stood)),
            [Goal::Spawn(0), Goal::Spawn(1), Goal::Out]
        );
        // Off the map there is only the map, and the way out is not tried twice.
        assert_eq!(
            goals(&s.out().unwrap(), None),
            [Goal::Spawn(0), Goal::Spawn(1)]
        );
        // The player's own number and deaths move the choice on.
        let s = State { me: 1, ..state() };
        assert_eq!(s.spawn(None).unwrap().goal, Goal::Spawn(1));
        let s = State {
            me: 1,
            respawns: 1,
            ..state()
        };
        assert_eq!(s.spawn(None).unwrap().goal, Goal::Spawn(0));
    }

    fn held(s: &State, d: Dest) -> Held {
        let now = Instant::now();
        Held {
            hold: Hold::new(d, s.next(&d, None), now),
            why: Why::Join,
            body: Guid::NONE,
            car: false,
            clearance: 0.9,
            began: now,
            clock: hold::Clock::new(now),
            looked: None,
            kept: Keep::default(),
            looks: Some(Vec::new()),
            asleep: hold::Asleep::default(),
            scene: None,
            counted: None,
            left: Some(3),
            most: 10,
            ground: None,
            said: false,
        }
    }

    #[test]
    fn every_spawn_is_tried_before_one_twice() {
        let spawn = |k: usize| format!(r#"{{"pos":[{},0,1],"heading":0}}"#, 20 * k);
        let w = world(&format!(
            r#"{{"version":1,"name":"H","bounds":[[-100,-100,-10],[100,100,50]],"spawns":[{}]}}"#,
            (0..5).map(spawn).collect::<Vec<_>>().join(",")
        ));
        let s = State {
            world: Some(("h".into(), w)),
            me: 3,
            ..state()
        };
        let first = s.spawn(None).unwrap();
        let goals = s
            .next(&first, None)
            .iter()
            .map(|d| d.goal)
            .collect::<Vec<_>>();
        let at = |i| Goal::Spawn(i);
        assert_eq!(first.goal, at(3));
        assert_eq!(goals, [at(4), at(0), at(1), at(2), Goal::Out]);
    }

    #[test]
    fn leaving_the_server_takes_them_off_the_map_from_a_hold_too() {
        // Held on the way in, not on the map yet.
        let mut s = State {
            arrived: false,
            join: false,
            ..state()
        };
        s.held = Some(held(&s, s.spawn(None).unwrap()));
        let out = s.out().unwrap();
        assert_eq!(s.leave(OFF, || false), Way::Back(out));
        assert!(s.world.is_none() && !s.arrived && s.stock().is_none());
        // Said again (the resources stop after it): nothing more to do on the way out.
        s.held = Some(held(&s, out));
        assert_eq!(s.leave(ON_IT, || false), Way::Stay);
        // Standing on it, and off it.
        assert_eq!(state().leave(ON_IT, || false), Way::Back(out));
        assert_eq!(state().leave(OFF, || true), Way::Stay);
        // Nowhere known to go back to: let go rather than held for good.
        let mut s = State {
            outside: None,
            ..state()
        };
        s.held = Some(held(&s, s.spawn(None).unwrap()));
        assert_eq!(s.leave(ON_IT, || false), Way::Free);
        // The next server's map is arrived at anew.
        let w = state().world.unwrap().1;
        s.held = None;
        s.came("harbor", w, || true);
        assert!(s.join && s.first.is_some());
    }

    #[test]
    fn a_restart_keeps_a_hold_and_gives_it_the_maps_places_again() {
        let mut s = state();
        let first = s.spawn(None).unwrap();
        s.held = Some(held(&s, first));
        let (_, w) = s.world.take().unwrap();
        s.was = Some(w.clone());
        let before = s.serial;
        s.came("harbor", w.clone(), || false);
        assert!(!s.join, "held already");
        assert_ne!(s.serial, before);
        let h = &mut s.held.as_mut().unwrap().hold;
        assert_eq!(h.dest, first);
        let gone = Seen {
            alive: true,
            z: 0.0,
            left: Some(0),
            ground: None,
            world: true,
            elsewhere: false,
        };
        let t = Instant::now();
        h.step(t, &gone);
        assert!(
            matches!(h.step(t + hold::NO_GROUND, &gone), Act::Go(d) if d.goal == Goal::Spawn(1))
        );

        // On the map, not held: left alone. Fallen off meanwhile: they arrive again.
        for (on_it, join) in [(true, false), (false, true)] {
            let mut s = State {
                was: Some(w.clone()),
                world: None,
                ..state()
            };
            s.came("harbor", w.clone(), || on_it);
            assert_eq!(s.join, join);
        }
        // Sent off it by a script: left alone too.
        let mut s = State {
            was: Some(w.clone()),
            world: None,
            ..state()
        };
        s.edge.away = true;
        s.came("harbor", w.clone(), || false);
        assert!(!s.join);
        // Another map: arrived at, wherever they are.
        let mut other = (*w).clone();
        other.bounds[1][0] = 200.0;
        let mut s = State {
            was: Some(w),
            world: None,
            ..state()
        };
        s.came("harbor", Arc::new(other), || true);
        assert!(s.join);
    }

    #[test]
    fn a_death_inside_the_bounds_is_never_answered_with_that_place() {
        // As it went live: sent off the map as they joined, then moved into it by a plain move.
        let mut s = State {
            arrived: false,
            ..state()
        };
        s.edge.away = true;
        let died = [21.0, 4.5, 13.1];
        let t = Instant::now();
        s.row.died(t, false);
        let first = s.after_death(died).unwrap();
        assert!(matches!(first.goal, Goal::Spawn(_)));
        // Dead again within 40 ms: the other spawn, then the game's own world, then no more.
        s.row.put(t, first.pos);
        s.row.died(t + Duration::from_millis(40), false);
        let second = s.after_death(first.pos).unwrap();
        assert!(matches!(second.goal, Goal::Spawn(_)) && second != first);
        s.row.put(t, second.pos);
        s.row.died(t + Duration::from_millis(40), false);
        let out = s.after_death(second.pos).unwrap();
        assert_eq!(out.goal, Goal::Out);
        assert!(s.failed && !s.leave && s.stock().is_none());
        s.row.put(t, out.pos);
        s.row.died(t + Duration::from_millis(40), false);
        assert_eq!(s.after_death(out.pos).unwrap().goal, Goal::Out);
        assert!(s.leave);
    }

    #[test]
    fn a_fight_at_the_spawns_throws_nobody_off_the_map() {
        let mut s = state();
        let t = Instant::now();
        let mut last = None;
        for _ in 0..6 {
            s.row.died(t, true);
            let d = s.after_death([0.0, 0.0, 1.0]).unwrap();
            assert!(matches!(d.goal, Goal::Spawn(_)) && Some(d) != last);
            s.row.put(t, d.pos);
            last = Some(d);
        }
        // One spawn only: that one.
        let mut w = (*s.world.as_ref().unwrap().1).clone();
        w.spawns.truncate(1);
        s.world = Some(("harbor".into(), Arc::new(w)));
        s.row.put(t, [0.0, 0.0, 1.0]);
        s.row.died(t, true);
        assert_eq!(s.after_death([0.0; 3]).unwrap().goal, Goal::Spawn(0));
        assert!(!s.failed && !s.leave);
    }

    #[test]
    fn a_map_that_stops_leaves_nobody_dead_in_the_void() {
        let mut s = state();
        let (_, w) = s.world.take().unwrap();
        s.was = Some(w);
        assert_eq!(s.after_death([5.0, 5.0, 1.0]), s.out());
        // Off that map: where they died.
        assert_eq!(s.after_death([900.0, 5.0, 1.0]), None);
    }

    #[test]
    fn the_way_back_is_never_a_place_on_the_map() {
        let mut s = state();
        let from = s.outside;
        s.came_from([10.0, 0.0, 1.0], 0.0);
        assert_eq!(s.outside, from);
        s.came_from([700.0, 0.0, 1.0], 5.0);
        assert_eq!(s.outside, Some(([700.0, 0.0, 1.0], 5.0)));
    }

    #[test]
    fn who_gets_onto_the_map_by_themselves_is_on_it() {
        let mut s = State {
            arrived: false,
            ..state()
        };
        s.edge.away = true;
        assert!(
            !s.stands_on_it([0.0, 0.0, 1.0], false),
            "in the air over it"
        );
        assert!(s.stands_on_it([0.0, 0.0, 1.0], true));
        assert!(
            s.stands_on_it([400.0, 0.0, 1.0], false),
            "off it since: its edges count"
        );
        // Let go where they came from, which lies inside the bounds: left alone there.
        let mut s = State {
            failed: true,
            outside: Some(([20.0, 0.0, 1.0], 0.0)),
            ..state()
        };
        assert!(!s.stands_on_it([25.0, 0.0, 1.0], true));
        assert!(s.stands_on_it([90.0, 0.0, 1.0], true));
    }

    #[test]
    fn a_script_gets_its_moment_before_the_way_in_begins() {
        let t = Instant::now();
        let mut s = State {
            arrived: false,
            join: true,
            ..state()
        };
        assert!(!s.may_begin(t));
        s.scripts = Some(t + Duration::from_secs(2));
        assert!(!s.may_begin(t + Duration::from_millis(2900)));
        assert!(s.may_begin(t + Duration::from_secs(3)));
        // A resource that never comes holds nobody up.
        s.scripts = None;
        assert!(!s.may_begin(t + Duration::from_millis(4900)));
        assert!(s.may_begin(t + SCRIPTS_MOST));
        // Back on a map they were on: at once.
        s.waiting = None;
        s.arrived = true;
        assert!(s.may_begin(t));
    }

    #[test]
    fn a_script_that_sends_them_before_the_way_in_began_says_where_it_ends() {
        let t = Instant::now();
        let mut s = State {
            arrived: false,
            join: true,
            ..state()
        };
        assert!(!s.may_begin(t));
        // Off the map is a teleport like any other.
        assert!(!s.redirect([700.0, 0.0, 1.0], false));
        assert!(!s.may_begin(t));
        assert!(s.redirect([50.0, 7.0, 3.0], false));
        assert!(s.may_begin(t));
        let d = s.first.unwrap();
        assert_eq!((d.pos, d.goal), ([50.0, 7.0, 3.0], Goal::Place));
        // The last one counts; without a height, from about where players arrive.
        assert!(s.redirect([60.0, 7.0, 900.0], true));
        let d = s.first.unwrap();
        assert_eq!((d.pos[0], d.goal), (60.0, Goal::Top));
        assert_eq!(d.pos[2], s.spawns()[0][2] + 2.0);
        // Once they are there it is a teleport too.
        s.join = false;
        assert!(!s.redirect([50.0, 7.0, 3.0], false));
    }

    #[test]
    fn who_dies_on_the_way_in_still_comes_back_at_a_spawn() {
        let mut s = State {
            arrived: false,
            join: false,
            ..state()
        };
        s.held = Some(held(&s, s.spawn(None).unwrap()));
        s.held = None;
        s.died();
        let d = s.after_death([0.0, 0.0, 1.0]).unwrap();
        assert!(matches!(d.goal, Goal::Spawn(_)) && s.respawn == Some(d));
        // Off the map by a script's doing: where they died, as ever.
        s.edge.away = true;
        s.died();
        assert!(!s.join && s.after_death([900.0, 0.0, 30.0]).is_none());
    }

    #[test]
    fn the_games_own_world_is_back_before_they_stand_in_it() {
        let mut s = state();
        let stock = s.stock().unwrap();
        assert_eq!((stock.hidden, stock.water), (true, Some(2.0)));
        s.held = Some(held(&s, s.spawn(None).unwrap()));
        assert!(s.stock().is_some());
        s.held = Some(held(&s, s.out().unwrap()));
        assert!(s.stock().is_none());
        let s = State {
            failed: true,
            ..state()
        };
        assert!(s.stock().is_none());
    }

    #[test]
    fn a_body_goes_over_a_spawns_ground_and_exactly_where_it_stood() {
        let s = state();
        let h = held(&s, s.spawn(None).unwrap());
        assert_eq!(h.body_at(), [0.0, 0.0, 1.9]);
        assert_eq!(h.text(Some("Harbor")), "Loading Harbor: 7 of 10");
        let h = held(&s, s.out().unwrap());
        assert_eq!(h.body_at(), [900.0, 0.0, 30.0]);
        assert_eq!(h.text(None), "Taking you back...");
    }

    // ---- a map beside the game's own world

    /// The map from x 1000 on, its bridge from the game's own ground at x 0.
    fn beside() -> State {
        let w = world(
            r#"{"version":1,"name":"Island","bounds":[[1000,-500,-10],[2000,500,50]],
            "spawns":[{"pos":[1500,0,1],"heading":0},{"pos":[1600,0,1],"heading":90}],"stock_world":"beside","water":{"level":2},
            "landings":[{"pos":[0,0,5],"heading":270},{"pos":[1500,1500,8],"heading":0}]}"#,
        );
        let mut s = State::default();
        s.came("island", w, || false);
        s
    }

    const CITY: [f32; 3] = [-3000.0, 700.0, 12.0];
    const BRIDGE: [f32; 3] = [500.0, 0.0, 15.0];
    const ISLAND: [f32; 3] = [1400.0, 20.0, 2.0];

    #[test]
    fn joining_beside_the_games_own_world_moves_nobody() {
        let mut s = beside();
        assert!(!s.join && s.first.is_none() && s.held.is_none());
        // Dead and back in the game's own world: the game's own matter, however often.
        let t = Instant::now();
        for _ in 0..4 {
            s.row.died(t, false);
            s.died();
            assert!(!s.join && s.after_death(CITY).is_none() && s.after_death(BRIDGE).is_none());
            s.row.put(t, CITY);
        }
        // A script's teleport is not the way in either.
        assert!(!s.redirect(ISLAND, false));
        // Leaving the server there changes nothing.
        assert_eq!(s.leave(Some(CITY), || true), Way::Stay);
    }

    #[test]
    fn who_drove_over_belongs_to_the_map_until_they_drive_back() {
        let mut s = beside();
        s.off_it(BRIDGE);
        assert!(s.stands_on_it(ISLAND, true) && s.arrived);
        assert!(matches!(
            s.after_death(ISLAND).unwrap().goal,
            Goal::Spawn(_)
        ));
        // Back over the bridge: the edges and the spawns are the map's, not theirs.
        s.off_it(BRIDGE);
        assert!(!s.arrived && s.edge.last().is_none() && s.after_death(CITY).is_none());
        assert_eq!(s.leave(Some(CITY), || false), Way::Stay);
    }

    #[test]
    fn who_loses_the_map_under_them_goes_to_the_nearest_landing() {
        for (at, things, landing) in [
            (ISLAND, false, 0),
            ([1500.0, 480.0, 2.0], false, 1),
            (BRIDGE, true, 0),
        ] {
            let mut s = beside();
            s.off_it(BRIDGE);
            let Way::Back(d) = s.leave(Some(at), || things) else {
                panic!("{at:?}")
            };
            assert_eq!(d.goal, Goal::Landing(landing));
            assert!(d.goal.off_map() && d.goal.on_ground());
            // Held there, nothing of the map is left to try, and no rule of it is kept up.
            assert!(s.world.is_none() && s.stock().is_none() && s.next(&d, None).is_empty());
            s.held = Some(held(&s, d));
            assert_eq!(s.held.as_ref().unwrap().body_at()[2], d.pos[2] + 0.9);
            assert_eq!(s.leave(Some(at), || true), Way::Stay, "said again");
        }
        // In a boat on the way over, no part of the bridge near: left in the sea.
        assert_eq!(beside().leave(Some(BRIDGE), || false), Way::Stay);
        // Teleported there: back where that was, and the landing if that has no ground.
        let mut s = beside();
        s.came_from(CITY, 10.0);
        let Way::Back(d) = s.leave(Some(ISLAND), || false) else {
            panic!()
        };
        assert_eq!((d.goal, d.pos), (Goal::Out, CITY));
        assert_eq!(s.next(&d, None)[0].goal, Goal::Landing(0));
        // The bridge itself is no place to come back to.
        let mut s = beside();
        s.came_from(BRIDGE, 10.0);
        assert!(s.outside.is_none());
    }

    #[test]
    fn a_landing_is_stood_on_only_once_it_has_ground() {
        let mut s = beside();
        let Way::Back(d) = s.leave(Some(ISLAND), || false) else {
            panic!()
        };
        let mut h = held(&s, d).hold;
        let t = Instant::now();
        let mut seen = Seen {
            alive: true,
            z: 5.9,
            left: Some(0),
            ground: None,
            world: false,
            elsewhere: false,
        };
        let ms = Duration::from_millis;
        for k in 0..100 {
            assert_eq!(
                h.step(t + ms(100 * k), &seen),
                Act::Wait,
                "no ground: still held"
            );
        }
        seen.ground = Some(5.1);
        assert_eq!(h.step(t + ms(10_000), &seen), Act::Wait, "read once");
        assert_eq!(h.step(t + ms(10_500), &seen), Act::LetGo(Some(5.1)));
        assert_eq!(h.step(t + ms(12_000), &seen), Act::Done);
    }

    #[test]
    fn a_restart_of_the_map_beside_leaves_who_is_not_on_it_alone() {
        for held_there in [false, true] {
            let mut s = beside();
            s.off_it(BRIDGE);
            if held_there {
                let here = Dest {
                    pos: ISLAND,
                    heading: None,
                    goal: Goal::Place,
                };
                s.held = Some(held(&s, here));
            }
            let (_, w) = s.world.take().unwrap();
            s.was = Some(w.clone());
            assert!(s.stock().is_none());
            assert_eq!(
                s.out().unwrap().goal,
                Goal::Landing(0),
                "known without the map"
            );
            s.came("island", w, || false);
            assert!(!s.join && s.held.is_some() == held_there);
        }
    }

    #[test]
    fn what_a_map_beside_asks_of_the_game_depends_on_where_the_player_is() {
        let mut s = beside();
        assert_eq!(
            s.stock().unwrap().beside,
            Some(Beside {
                ours: false,
                water: 0.0
            }),
            "not known yet"
        );
        for (at, ours, water) in [
            (CITY, false, 0.0),
            ([0.0, 0.0, 5.0], true, 0.0),
            (BRIDGE, true, 0.5),
            (ISLAND, true, 1.0),
            ([2900.0, 0.0, 0.0], true, 0.028),
            ([3100.0, 0.0, 0.0], false, 0.0),
        ] {
            s.at = Some(at);
            let t = s.stock().unwrap();
            let b = t.beside.unwrap();
            assert!(
                !t.hidden && b.ours == ours && (b.water - water).abs() < 1e-3,
                "{at:?} {b:?}"
            );
        }
        // The other two are the same everywhere.
        assert!(state().stock().unwrap().beside.is_none());
    }
}
