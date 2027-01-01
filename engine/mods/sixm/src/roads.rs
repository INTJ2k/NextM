//! The roads of a server's own map in this player's game ([`sixm_script::roads`]): read from the
//! resource that brings them, the way to the player's waypoint kept up to date along them, and
//! the server's own traffic once one of its cars is this game's ([`larp_net::server::road_cars`]).
//!
//! The game's own GPS knows only its own roads, so on such a map its line has no way to show:
//! [`current_route`] is the line for whatever draws the map. Nothing here draws.
//!
//! On a map beside the game's own world the way to a waypoint back there leads to the landing,
//! where the game's own GPS takes over ([`sixm_script::world_file::World::toward`]).
//!
//! The game has no path nodes on such a map either: a driver handed to this game can't be told
//! to wander on. It stays at the wheel where the car comes to a stop, and is taken away once
//! nobody has been near for a while.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use larp_mod_api::{Guid, Mod, Vector3, game};
use sixm_script::Vm;
use sixm_script::roads::traffic::lanes::Lanes;
use sixm_script::roads::{ENTRY, LINE_POINTS, P3, Roads, along, dist2, dist3, lerp, points_table};

use crate::{puppets, world};

/// Farther than this (m) from the way: a new one is worked out.
const OFF_ROUTE: f32 = 30.0;
/// The way is looked at so often, and a new one is asked for no more often than this.
const EVERY: Duration = Duration::from_millis(250);
const AGAIN: Duration = Duration::from_secs(2);
/// The waypoint at least so far (m) from where it was: a new one.
const MOVED: f32 = 1.0;
/// The player this near (m) to the end is there: no line.
const THERE: f32 = 15.0;
/// A road car of ours goes when nobody has been this near (m) for so long.
const NEAR: f32 = 150.0;
const ALONE: Duration = Duration::from_secs(20);
/// One that still stands in the road as it was hit holds up the server's traffic behind it: it
/// goes sooner, with us not this near (m) and not seeing it, and nobody else in reach to.
const BESIDE: f32 = 25.0;
const IN_SIGHT: f32 = 60.0;

/// Whether somebody is there for a kept car: how far we and the nearest other player are (m).
/// `driven`: its own driver is still at the wheel; `seen`: it is on our screen, or that can't be
/// told.
fn wanted(us: f32, others: f32, driven: bool, seen: impl FnOnce() -> bool) -> bool {
    us.min(others) < NEAR && (!driven || us < BESIDE || others < IN_SIGHT || seen())
}

/// The GPS line now.
#[derive(Clone, Debug)]
pub(crate) struct RouteLine {
    /// World metres, z up, from the player's road to the waypoint, in driving order; at least 2,
    /// at most [`LINE_POINTS`]. What is driven already is off it: the first is beside the player.
    pub points: Arc<[P3]>,
    /// Metres along the roads from the player to the end.
    pub metres: f32,
    /// Another whenever `points` is.
    pub revision: u64,
}

#[derive(Default)]
struct State {
    /// The resource whose roads these are, and which reading of them.
    owner: Option<(String, u64)>,
    roads: Option<Arc<Roads>>,
    /// The lanes of them, as the server's cars drive.
    lanes: Option<Arc<Lanes>>,
    /// Counts up at each load: what an older one's thread brings is dropped.
    loads: u64,
    /// The waypoint the way leads to, the way as worked out, and how far along the player is.
    to: Option<[f32; 2]>,
    way: Option<Way>,
    asked: Option<Instant>,
    /// The number of the last way asked for; one is still worked out while `busy`.
    ask: u64,
    busy: bool,
    line: Option<RouteLine>,
    revision: u64,
    looked: Option<Instant>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

struct Held(MutexGuard<'static, Option<State>>);
impl std::ops::Deref for Held {
    type Target = State;
    fn deref(&self) -> &State { self.0.as_ref().expect("made in state()") }
}
impl std::ops::DerefMut for Held {
    fn deref_mut(&mut self) -> &mut State { self.0.as_mut().expect("made in state()") }
}

fn state() -> Held {
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    s.get_or_insert_with(State::default);
    Held(s)
}

/// A way worked out: its points and how far each is from the end.
struct Way {
    points: Vec<P3>,
    left: Vec<f32>,
    /// The stretch the player is on.
    at: usize,
}

impl Way {
    fn new(points: Vec<P3>) -> Option<Way> {
        if points.len() < 2 { return None; }
        let mut left = vec![0.0; points.len()];
        for i in (0..points.len() - 1).rev() {
            left[i] = left[i + 1] + dist3(points[i], points[i + 1]);
        }
        Some(Way { points, left, at: 0 })
    }

    /// Moves on to where the player at `here` is: how far off the way they are. The stretches
    /// just ahead only, so a way that passes itself on another level is not cut short.
    fn follow(&mut self, here: P3) -> f32 {
        let mut best = (f32::INFINITY, self.at);
        let mut ahead = 0.0;
        for i in self.at..self.points.len() - 1 {
            let (a, b) = (self.points[i], self.points[i + 1]);
            let on = lerp(a, b, along(a, b, here));
            let off = dist2(on, here) + (on[2] - here[2]).abs();
            if off < best.0 { best = (off, i); }
            ahead += dist3(a, b);
            if ahead > 300.0 { break; }
        }
        self.at = best.1;
        best.0
    }

    /// The line from beside `here` on.
    fn rest(&self, here: P3) -> (Vec<P3>, f32) {
        let (a, b) = (self.points[self.at], self.points[self.at + 1]);
        let on = lerp(a, b, along(a, b, here));
        let mut points = vec![on];
        points.extend(self.points[self.at + 1..].iter().take(LINE_POINTS - 1));
        (points, dist3(on, b) + self.left[self.at + 1])
    }
}

/// The way to the player's waypoint along the running map's roads. None: no such map, no
/// waypoint, no road near one of them, or no way there. Calls no native.
#[allow(dead_code)] // The minimap of a server's own map draws it.
pub(crate) fn current_route() -> Option<RouteLine> {
    state().line.clone()
}

/// The roads of the running map.
pub(crate) fn current() -> Option<Arc<Roads>> {
    state().roads.clone()
}

/// The lanes of the running map's roads.
pub(crate) fn lanes() -> Option<Arc<Lanes>> {
    state().lanes.clone()
}

/// Reads the roads among resource `name`'s files, if it has them, on a thread of its own. The
/// server's word is not taken: the file is checked here as there.
pub(crate) fn load(m: &Mod, name: &str, files: &std::collections::BTreeMap<String, String>) {
    let Some(text) = files.get(ENTRY).cloned() else { return };
    let load = {
        let mut s = state();
        if let Some((other, _)) = s.owner.as_ref().filter(|(other, _)| other != name) {
            m.log(&format!("roads: [{name}] not used: {other} gives this map's roads"));
            return;
        }
        let load = s.loads + 1;
        *s = State { loads: load, owner: Some((name.to_owned(), load)), ask: s.ask + 1, revision: s.revision, ..State::default() };
        load
    };
    let (m, name) = (m.clone(), name.to_owned());
    let _ = std::thread::Builder::new().name("roads".into()).spawn(move || {
        let read = Roads::parse(&text).map(|r| (Lanes::new(&r), r));
        let mut s = state();
        if s.owner.as_ref() != Some(&(name.clone(), load)) { return; }
        match read {
            Ok((lanes, r)) => {
                m.log(&format!("roads: [{name}] {} nodes, {} edges", r.nodes().len(), r.edges().len()));
                s.roads = Some(Arc::new(r));
                s.lanes = lanes.map(Arc::new);
            }
            Err(e) => {
                m.log(&format!("roads: [{name}] not used: {e}"));
                s.owner = None;
            }
        }
    });
}

/// Resource `name` stopped: its roads go.
pub(crate) fn release(name: &str) {
    let mut s = state();
    if s.owner.as_ref().is_some_and(|(owner, _)| owner == name) {
        *s = State { loads: s.loads, ask: s.ask + 1, revision: s.revision, ..State::default() };
    }
}

/// `roads.nearest`, `roads.route` and `roads.gps` for a resource's scripts.
pub(crate) fn bind(vm: &Vm) -> Result<(), String> {
    sixm_script::roads::bind(vm, current)?;
    vm.function("roads", "gps", |lua, ()| {
        let Some(line) = state().line.clone() else { return Ok(None) };
        let t = lua.create_table()?;
        t.raw_set("distance", line.metres)?;
        t.raw_set("points", points_table(lua, &line.points)?)?;
        t.raw_set("revision", line.revision)?;
        Ok(Some(t))
    })
}

/// Keeps the way to the waypoint as the player drives. `waypoint`: read only when it is needed.
pub(crate) fn tick(m: &Mod, waypoint: impl FnOnce() -> Option<Vector3>) {
    let now = Instant::now();
    {
        let mut s = state();
        if s.roads.is_none() || s.looked.is_some_and(|t| now.duration_since(t) < EVERY) { return; }
        s.looked = Some(now);
    }
    let here = game::player_ped(m).and_then(|me| game::coords(m, me)).map(|p| [p.x, p.y, p.z]);
    let to = waypoint().map(|p| [p.x, p.y]);
    let to = match (crate::world_map::current(), here, to) {
        (Some(w), Some(h), Some(t)) if w.beside() => {
            Some(w.toward([h[0].into(), h[1].into()], t.map(f64::from)).map(|v| v as f32))
        }
        _ => to,
    };
    let Some(ask) = look(here, to, now) else { return };
    let _ = std::thread::Builder::new().name("roads way".into()).spawn(move || answer(ask));
}

/// A way to work out.
struct Ask {
    number: u64,
    roads: Arc<Roads>,
    from: P3,
    to: [f32; 2],
}

/// Follows the way, or says which to work out.
fn look(here: Option<P3>, to: Option<[f32; 2]>, now: Instant) -> Option<Ask> {
    let mut s = state();
    let s = &mut *s;
    let (Some(roads), Some(here), Some(to)) = (s.roads.clone(), here, to) else {
        // No waypoint any more: what is still worked out leads nowhere.
        (s.to, s.way, s.line, s.busy, s.asked) = (None, None, None, false, None);
        s.ask += 1;
        return None;
    };
    let other = s.to.is_none_or(|t| (t[0] - to[0]).hypot(t[1] - to[1]) > MOVED);
    if other {
        (s.to, s.way, s.line, s.busy, s.asked) = (Some(to), None, None, false, None);
    }
    let off = s.way.as_mut().map(|w| w.follow(here));
    if let Some(way) = &s.way {
        let (points, metres) = way.rest(here);
        if metres < THERE && off.is_some_and(|d| d < OFF_ROUTE) {
            s.line = None;
        } else if s.line.as_ref().is_none_or(|l| l.points[..] != points[..]) {
            s.revision += 1;
            s.line = Some(RouteLine { points: points.into(), metres, revision: s.revision });
        }
    }
    let wanted = off.is_none_or(|d| d > OFF_ROUTE);
    if !wanted || s.busy || s.asked.is_some_and(|t| now.duration_since(t) < AGAIN) { return None; }
    (s.busy, s.asked) = (true, Some(now));
    s.ask += 1;
    Some(Ask { number: s.ask, roads, from: here, to })
}

fn answer(ask: Ask) {
    let way = ask.roads.route((ask.from[0], ask.from[1], Some(ask.from[2])), (ask.to[0], ask.to[1], None))
        .and_then(|r| Way::new(r.line(usize::MAX)));
    let mut s = state();
    if s.ask != ask.number { return; }
    s.busy = false;
    if way.is_none() { s.line = None; }
    s.way = way;
    s.looked = None;
}

/// A car of the server's traffic that is this game's now.
struct Given { object: u32, ped: Guid, car: Guid, near: Instant }

static GIVEN: Mutex<Vec<Given>> = Mutex::new(Vec::new());

/// The driver `ped` of `car`, object `object`, was the server's and is ours now: it stays as it
/// is made (not let go to the game's own street life, which a server with a map of its own keeps
/// cleared) until [`step_given`] takes it away.
pub(crate) fn keep(object: u32, ped: Guid, car: Guid) {
    let mut g = GIVEN.lock().unwrap_or_else(|e| e.into_inner());
    g.retain(|x| x.object != object);
    g.push(Given { object, ped, car, near: Instant::now() });
}

/// Whether object `id` is one of [`keep`]'s: shared on, whatever else this game does not share.
pub(crate) fn kept(id: u32) -> bool {
    GIVEN.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|g| g.object == id)
}

/// Takes away the kept cars nobody is near any more. A car somebody else sits in now (the player
/// who took it) is only let go. `players`: where everyone is, and
/// whether it is us. Returns the objects that went.
pub(crate) fn step_given(m: &Mod, players: &[(P3, bool)], all: bool) -> Vec<u32> {
    let now = Instant::now();
    let mut gone = Vec::new();
    // Taken out while natives run: none of them comes back here, but a panic would poison it.
    let list = std::mem::take(&mut *GIVEN.lock().unwrap_or_else(|e| e.into_inner()));
    let mut keep = Vec::new();
    for mut g in list {
        let ped = world::exists(m, g.ped);
        let car = world::exists(m, g.car);
        let at = [ped.then_some(g.ped), car.then_some(g.car)].into_iter().flatten().find_map(|e| game::coords(m, e));
        if let Some(at) = at {
            let off = |own: bool| players.iter().filter(|p| p.1 == own).map(|p| dist3(p.0, [at.x, at.y, at.z])).fold(f32::INFINITY, f32::min);
            let driven = ped && car && world::seat_occupant(m, g.car, -1) == Some(Some(g.ped));
            if wanted(off(true), off(false), driven, || crate::road_copies::on_screen(m, g.car) != Some(false)) { g.near = now; }
        }
        if !all && (ped || car) && now.duration_since(g.near) < ALONE {
            keep.push(g);
            continue;
        }
        if car {
            match world::seat_occupant(m, g.car, -1) {
                Some(Some(who)) if who != g.ped => world::release(m, g.car),
                _ => puppets::retire_car(m, g.car),
            }
        }
        if ped { puppets::retire(m, g.ped); }
        gone.push(g.object);
    }
    GIVEN.lock().unwrap_or_else(|e| e.into_inner()).extend(keep);
    gone
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One at a time: the state is the module's.
    static ONE: Mutex<()> = Mutex::new(());

    fn roads() -> Arc<Roads> {
        // 0 to 1 km east, then 1 km north.
        Arc::new(Roads::parse(r#"{"version":1,"nodes":[[0,0,0],[500,0,0],[1000,0,0],[1000,1000,0]],"edges":[
            {"a":0,"b":1,"lanes":[1,1],"speed":50,"width":7},{"a":1,"b":2,"lanes":[1,1],"speed":50,"width":7},
            {"a":2,"b":3,"lanes":[1,1],"speed":50,"width":7}]}"#).unwrap())
    }

    fn reset(roads: Option<Arc<Roads>>) {
        let mut s = state();
        *s = State { roads, owner: Some(("map".into(), 1)), loads: 1, ask: s.ask, revision: s.revision, ..State::default() };
    }

    #[test]
    fn the_line_leads_to_the_waypoint_shortens_and_is_made_anew_off_the_way() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        reset(Some(roads()));
        let t = Instant::now();
        assert!(look(Some([0.0, 2.0, 0.0]), None, t).is_none() && current_route().is_none(), "no waypoint");
        let to = Some([1000.0, 900.0]);
        let ask = look(Some([0.0, 2.0, 0.0]), to, t).expect("a way to work out");
        assert!(look(Some([1.0, 2.0, 0.0]), to, t).is_none(), "one at a time");
        answer(ask);
        assert!(look(Some([10.0, 2.0, 0.0]), to, t).is_none());
        let line = current_route().unwrap();
        assert_eq!(&line.points[..], [[10.0, 0.0, 0.0], [1000.0, 0.0, 0.0], [1000.0, 900.0, 0.0]]);
        assert!((line.metres - 1890.0).abs() < 0.1);
        // Standing still changes nothing; driving on takes the start off.
        look(Some([10.0, 2.0, 0.0]), to, t);
        assert_eq!(current_route().unwrap().revision, line.revision);
        look(Some([200.0, 2.0, 0.0]), to, t);
        let on = current_route().unwrap();
        assert!(on.revision > line.revision && on.points[0] == [200.0, 0.0, 0.0] && (on.metres - 1700.0).abs() < 0.1);
        // Off the road: a new way, but not at every look.
        assert!(look(Some([200.0, 80.0, 0.0]), to, t + Duration::from_secs(1)).is_none());
        let again = look(Some([200.0, 80.0, 0.0]), to, t + Duration::from_secs(3)).expect("a new way");
        // The waypoint is taken off meanwhile: that way comes too late.
        assert!(look(Some([200.0, 80.0, 0.0]), None, t + Duration::from_secs(3)).is_none());
        answer(again);
        assert!(current_route().is_none());
        // Beside the waypoint there is nothing left to show.
        answer(look(Some([1000.0, 895.0, 0.0]), to, t + Duration::from_secs(9)).unwrap());
        look(Some([1000.0, 895.0, 0.0]), to, t + Duration::from_secs(9));
        assert!(current_route().is_none());
    }

    #[test]
    fn a_waypoint_no_road_leads_to_has_no_line_and_the_roads_go_with_their_resource() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        reset(Some(roads()));
        let t = Instant::now();
        answer(look(Some([0.0; 3]), Some([9000.0, 0.0]), t).unwrap());
        look(Some([0.0; 3]), Some([9000.0, 0.0]), t);
        assert!(current_route().is_none());
        release("another");
        assert!(current().is_some());
        let ask = look(Some([0.0; 3]), Some([900.0, 0.0]), t).unwrap();
        release("map");
        answer(ask);
        assert!(current().is_none() && current_route().is_none());
    }

    #[test]
    fn a_car_left_in_the_road_goes_once_nobody_looks_and_a_taken_one_stays() {
        let none = || -> bool { panic!("not looked at") };
        let alone = f32::INFINITY;
        assert!(wanted(149.0, alone, false, none), "taken: as long as somebody is about");
        assert!(!wanted(151.0, 151.0, false, none) && !wanted(151.0, alone, true, none));
        assert!(wanted(24.0, alone, true, none), "beside it");
        assert!(wanted(140.0, 59.0, true, none), "somebody else may see it");
        assert!(wanted(40.0, 140.0, true, || true));
        assert!(!wanted(40.0, 140.0, true, || false), "in nobody's way or sight");
    }

    #[test]
    fn a_way_that_passes_over_itself_is_followed_in_order() {
        // Up a ramp that comes back over its own start, 8 m higher.
        let mut w = Way::new(vec![[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [100.0, 100.0, 4.0], [50.0, 100.0, 6.0], [50.0, -100.0, 8.0]]).unwrap();
        assert!(w.follow([50.0, 1.0, 0.0]) < 2.0);
        assert_eq!(w.at, 0, "under the bridge, not on it");
        w.follow([100.0, 50.0, 2.0]);
        assert_eq!(w.at, 1);
        w.follow([50.0, 0.0, 7.0]);
        assert_eq!((w.at, w.rest([50.0, 0.0, 7.0]).0.len()), (3, 2));
        // It never goes back: a player who does is off the way, and gets a new one.
        assert!(w.follow([0.0, 0.0, 0.0]) > OFF_ROUTE);
    }
}
