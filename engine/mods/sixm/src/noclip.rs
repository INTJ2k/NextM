//! Noclip, for staff: a server script turns it on, and the view flies where the
//! mouse looks, passing through everything. W, A, S and D move, Space and Ctrl
//! go up and down, Shift goes faster. Turned off, the player (or the car they
//! drive) is put on the ground below. A passenger flies nothing: the car is its
//! driver's. It belongs to the resource that turned it on, and goes off when
//! that resource ends.
//!
//! NextM: only the camera flies, and the world is loaded around it. The body
//! stands where it was, held still, and is moved once, at the end. With the
//! body moved every frame the game crashed within a minute or so
//! (title+17DC7F, title+C473E5, 2026-12-19; FasterMP's #562 lists the same
//! places, and walking during noclip as the other way there).

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, Vector3, game, natives as n, script::{camera, entity}, vk};

use crate::{script_cam, sky_cam::{self, Shot}, tp, world};

/// The body that waits, and how it was before, to put back.
#[derive(Clone, Copy, Debug)]
struct Held {
    body: Guid,
    frozen: bool,
}

/// A flight, from the first frame until the body is free again.
#[derive(Clone, Debug)]
struct Flight {
    owner: String,
    /// The player's ped; its end (a death, a new character) ends the flight.
    me: Guid,
    /// Where the body stands, and how high above the ground.
    start: Vector3,
    clearance: f32,
    /// Where the camera set off from, and where it is.
    first: [f32; 3],
    shot: Shot,
    /// The game's own camera at the last frame: what the mouse turned since.
    turned: Option<(f32, f32)>,
    /// Around where the world was last asked for.
    focus: Option<Vector3>,
    landing: Option<Landing>,
}

#[derive(Clone, Copy, Debug)]
struct Landing {
    since: Instant,
    seen: Option<(f32, Instant)>,
    /// When the body was set down, or sent back to where it was.
    down: Option<Instant>,
    water: bool,
    back: bool,
}

struct State {
    on: Option<String>,
    held: Option<Held>,
    flight: Option<Flight>,
    last: Option<Instant>,
}

static STATE: Mutex<State> = Mutex::new(State { on: None, held: None, flight: None, last: None });

/// The world is asked for again once the camera is this far on (m).
const REFOCUS: f32 = 15.0;
/// Two readings of the ground this far apart have to agree.
const STEADY: Duration = Duration::from_millis(300);
/// How long the ground is looked for below only, then from above too, and how
/// long the body is held where it was put for the ground there to load.
const BELOW: Duration = Duration::from_secs(2);
const LOOK: Duration = Duration::from_secs(6);
const HOLD: Duration = Duration::from_secs(5);
/// Radians a second at full look input, where the game's camera doesn't turn.
const TURN: f32 = 2.5;
const STEEPEST: f32 = 1.48;
/// What the body must not do meanwhile.
const CONTROLS: [&str; 14] = [
    "INPUT_MOVE_LR", "INPUT_MOVE_UD", "INPUT_MOVE_UP_ONLY", "INPUT_JUMP", "INPUT_SPRINT", "INPUT_DUCK", "INPUT_ATTACK",
    "INPUT_MELEE_ATTACK", "INPUT_MELEE_GRAPPLE", "INPUT_ENTER", "INPUT_VEH_EXIT", "INPUT_VEH_ACCELERATE",
    "INPUT_VEH_BRAKE", "INPUT_VEH_MOVE_LR",
];

/// Metres a second: with no key held, with Shift, and with Alt. `step` is only
/// told back to scripts: the camera waits for nothing, so no step is cut short.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Speeds {
    pub normal: f32,
    pub fast: f32,
    pub slow: f32,
    pub step: f32,
}

impl Speeds {
    pub const DEFAULT: Speeds = Speeds { normal: 12.0, fast: 72.0, slow: 3.0, step: 1.0 };
}

/// The range a script's speed is kept in (m/s), and the longest step (m).
const SLOWEST: f32 = 0.1;
const FASTEST: f32 = 200.0;
const LONGEST_STEP: f32 = 10.0;
/// Left Alt's virtual key.
const ALT: u32 = 0xA4;
static SPEEDS: Mutex<(Speeds, Option<String>)> = Mutex::new((Speeds::DEFAULT, None));

/// The speeds a script's table names; those left out are the defaults. One bad
/// key or value refuses the lot.
pub fn speeds_from(pairs: impl IntoIterator<Item = (String, Option<f64>)>) -> Result<Speeds, String> {
    let mut out = Speeds::DEFAULT;
    for (key, value) in pairs {
        let (slot, most) = match key.as_str() {
            "normal" => (&mut out.normal, FASTEST),
            "fast" => (&mut out.fast, FASTEST),
            "slow" => (&mut out.slow, FASTEST),
            "step" => (&mut out.step, LONGEST_STEP),
            _ => return Err(format!("unknown speed '{key}' (normal, fast, slow, step)")),
        };
        let v = value.filter(|v| v.is_finite() && *v > 0.0).ok_or_else(|| format!("{key}: a number above 0"))?;
        *slot = (v as f32).clamp(SLOWEST, most);
    }
    Ok(out)
}

/// `owner` sets the speeds (`None`: back to the defaults).
pub fn set_speeds(owner: &str, speeds: Option<Speeds>) {
    *SPEEDS.lock().unwrap_or_else(PoisonError::into_inner) = (speeds.unwrap_or(Speeds::DEFAULT), speeds.map(|_| owner.to_owned()));
}

pub fn speeds() -> Speeds {
    SPEEDS.lock().unwrap_or_else(PoisonError::into_inner).0
}

#[test]
fn speeds_a_script_gives_are_kept_in_range() {
    let one = |k: &str, v: Option<f64>| speeds_from([(k.to_owned(), v)]);
    assert_eq!(one("fast", Some(9999.0)).unwrap().fast, FASTEST);
    assert_eq!(one("normal", Some(20.0)).unwrap(), Speeds { normal: 20.0, ..Speeds::DEFAULT });
    for bad in [one("normal", None), one("normal", Some(-1.0)), one("slow", Some(f64::NAN)), one("up", Some(1.0))] {
        assert!(bad.is_err());
    }
}

pub fn set(owner: &str, on: bool) {
    let mut s = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    s.on = on.then(|| owner.to_owned());
}

pub fn on() -> bool {
    STATE.lock().unwrap_or_else(PoisonError::into_inner).on.is_some()
}

/// The resource ended: noclip it turned on goes off (the next tick puts the
/// body back).
pub fn release(owner: &str) {
    if SPEEDS.lock().unwrap_or_else(PoisonError::into_inner).1.as_deref() == Some(owner) {
        set_speeds(owner, None);
    }
    let mut s = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    if s.on.as_deref() == Some(owner) {
        s.on = None;
    }
}

/// `g` is free again as far as another part of sixm is concerned (`ped.hide`
/// let go of it). Whether noclip has it: then it stays as noclip wants it, and
/// goes back free, not as it was when noclip took it.
pub(crate) fn let_go_later(g: Guid) -> bool {
    free_after(&mut STATE.lock().unwrap_or_else(PoisonError::into_inner).held, g)
}

fn free_after(held: &mut Option<Held>, g: Guid) -> bool {
    let Some(h) = held.as_mut().filter(|h| h.body == g) else { return false };
    h.frozen = false;
    true
}

/// The mod is going, with no tick to come: the body is let go now, where it is.
pub fn stop(m: &Mod) {
    let mut s = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    s.on = None;
    s.last = None;
    if s.flight.take().is_some_and(|f| f.focus.is_some()) {
        tp::focus(m, None);
    }
    if let Some(h) = s.held.take() {
        let _ = (0..3).any(|_| put_back(m, &h));
    }
}

/// What noclip should hold.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Want {
    /// Something could not be read: nothing changes, nothing moves.
    Unsure,
    Nothing,
    Body(Guid),
}

/// The player's ped on foot, or the car they drive; nothing for a passenger.
/// `in_car` and `driver` are `None` when unreadable, and then it waits.
fn pick(ped: Guid, in_car: Option<bool>, car: Option<Guid>, driver: Option<Option<Guid>>) -> Want {
    match (in_car, car, driver) {
        (Some(false), _, _) => Want::Body(ped),
        (Some(true), Some(car), Some(driver)) if driver == Some(ped) => Want::Body(car),
        (Some(true), Some(_), Some(_)) => Want::Nothing,
        _ => Want::Unsure,
    }
}

fn want(m: &Mod, on: bool) -> Want {
    if !on {
        return Want::Nothing;
    }
    let Some(ped) = game::player_ped(m) else { return Want::Unsure };
    let in_car = game::in_any_vehicle(m, ped);
    let car = (in_car == Some(true))
        .then(|| m.call(n::GET_VEHICLE_PED_IS_USING, &Args::new().guid(ped).int(0)).map(|r| r.guid()))
        .flatten()
        .filter(|g| g.is_some());
    let driver = car.and_then(|car| world::seat_occupant(m, car, -1));
    pick(ped, in_car, car, driver)
}

/// Puts the freeze back as it was; `false` if the call failed, to try again. A
/// body that is gone needs nothing.
fn put_back(m: &Mod, h: &Held) -> bool {
    world::existence(m, h.body) == Some(false)
        || m.call(n::FREEZE_ENTITY_POSITION, &Args::new().guid(h.body).bool(h.frozen)).is_some()
}

/// The way the camera faces and its right-hand side, from its rotation in
/// radians (x pitch, z heading; heading 0 faces north, `(-sin h, cos h)`).
fn axes(pitch: f32, heading: f32) -> (Vector3, Vector3) {
    let ahead = Vector3::new(-heading.sin() * pitch.cos(), heading.cos() * pitch.cos(), pitch.sin());
    (ahead, Vector3::new(heading.cos(), heading.sin(), 0.))
}

/// An angle's shortest way, in radians.
fn wrap(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (a + PI).rem_euclid(TAU) - PI
}

/// How far one axis turns in a frame: as the game's own camera did, which the
/// mouse may still turn; where that stands still (its steepest, or not turned
/// at all behind ours), by the look input.
fn turn(before: f32, now: f32, input: f32, dt: f32) -> f32 {
    let by = wrap(now - before);
    if by.abs() > 1e-5 { by } else { -input * TURN * dt }
}

/// Where the camera is after a frame's keys.
fn step(at: [f32; 3], (ahead, right): (Vector3, Vector3), fwd: f32, side: f32, up: f32, by: f32) -> [f32; 3] {
    [
        (at[0] + (ahead.x * fwd + right.x * side) * by).clamp(-20_000., 20_000.),
        (at[1] + (ahead.y * fwd + right.y * side) * by).clamp(-20_000., 20_000.),
        (at[2] + (ahead.z * fwd + up) * by).clamp(-100., 2_000.),
    ]
}

/// Whether the camera went anywhere: else the body stays as it is.
fn left(first: [f32; 3], now: [f32; 3]) -> bool {
    first.iter().zip(now).map(|(a, b)| (a - b) * (a - b)).sum::<f32>() > 1.
}

/// The body waits and the camera sets off from what the player sees.
fn take(m: &Mod, owner: &str, me: Guid, g: Guid) -> Option<(Held, Flight)> {
    let frozen = entity::is_entity_frozen(m, g)?;
    let start = game::coords(m, g)?;
    let shot = sky_cam::view(m)?;
    let clearance = tp::altitude(m, g).filter(|h| (0.0..=3.0).contains(h)).unwrap_or(1.0);
    let held = Held { body: g, frozen };
    if !tp::freeze(m, g, true) {
        let _ = put_back(m, &held);
        return None;
    }
    let owner = owner.to_owned();
    Some((held, Flight { owner, me, start, clearance, first: shot.pos, shot, turned: None, focus: None, landing: None }))
}

/// Shows the camera at the flight's shot; `false` if this build has none.
fn show(m: &Mod, f: &Flight) -> bool {
    let (ahead, _) = axes(f.shot.pitch, f.shot.heading);
    let p = f.shot.pos;
    let look = [p[0] + ahead.x * 10., p[1] + ahead.y * 10., p[2] + ahead.z * 10.];
    script_cam::set(m, &f.owner, p, look, None, Duration::ZERO).is_ok()
}

/// A frame of the flight itself: the mouse, the keys, and the world around.
fn fly(m: &Mod, f: &mut Flight, dt: f32) {
    let rot = camera::get_gameplay_cam_rot(m, 2).filter(|r| r.x.is_finite() && r.z.is_finite()).map(|r| (r.x, r.z));
    let before = std::mem::replace(&mut f.turned, rot);
    if crate::console::is_open() || crate::menu::is_open() || crate::nui::captures_game_input() { return; }
    let input = |name: &str| m
        .call(n::GET_CONTROL_NORMAL, &Args::new().int(0).hash(crate::script_markers::joaat(name)))
        .map(|r| r.float()).filter(|v| v.is_finite()).map_or(0., |v| v.clamp(-5., 5.));
    let (was, is) = (before.or(rot).unwrap_or_default(), rot.unwrap_or_default());
    f.shot.pitch = (f.shot.pitch + turn(was.0, is.0, input("INPUT_LOOK_UD"), dt)).clamp(-STEEPEST, STEEPEST);
    f.shot.heading = wrap(f.shot.heading + turn(was.1, is.1, input("INPUT_LOOK_LR"), dt));
    let key = |c: char| m.key_down(vk::key(c));
    let axis = |plus: bool, minus: bool| f32::from(u8::from(plus)) - f32::from(u8::from(minus));
    let sp = speeds();
    let by = dt * if m.key_down(vk::SHIFT) { sp.fast } else if m.key_down(ALT) { sp.slow } else { sp.normal };
    f.shot.pos = step(
        f.shot.pos, axes(f.shot.pitch, f.shot.heading), axis(key('w'), key('s')), axis(key('d'), key('a')),
        axis(m.key_down(vk::SPACE), m.key_down(vk::CTRL)), by,
    );
    let at = sky_cam::vector(f.shot.pos);
    if f.focus.unwrap_or(f.start).distance(at) >= REFOCUS {
        tp::focus(m, Some(at));
        f.focus = Some(at);
    }
}

/// What to stand on: the ground below the camera, else (`late`) the highest
/// there, with water over it or alone; and whether that is the water.
fn floor(below: Option<f32>, top: Option<f32>, water: Option<f32>, late: bool) -> Option<(f32, bool)> {
    match (below.or(top.filter(|_| late)), water) {
        (Some(g), Some(w)) if w > g + 1. => Some((w, true)),
        (Some(g), _) => Some((g, false)),
        (None, Some(w)) if late => Some((w, true)),
        _ => None,
    }
}

/// The same [`floor`] read twice, [`STEADY`] apart; `None`: not known yet.
fn ground(m: &Mod, f: &Flight, l: &mut Landing) -> Option<(f32, bool)> {
    let now = Instant::now();
    let at = sky_cam::vector(f.shot.pos);
    let late = l.since.elapsed() >= BELOW;
    let below = tp::ground_from(m, at);
    let top = if below.is_none() && late { tp::ground_far(m, at) } else { None };
    let Some((z, wet)) = floor(below, top, tp::water_height(m, at), late) else {
        l.seen = None;
        return None;
    };
    match l.seen {
        Some((was, since)) if (was - z).abs() < 0.1 => (now.duration_since(since) >= STEADY).then_some((z, wet)),
        _ => {
            l.seen = Some((z, now));
            None
        }
    }
}

/// Nowhere to stand: the body goes back to where the flight began.
fn go_back(m: &Mod, f: &mut Flight, l: &mut Landing, g: Guid) {
    crate::ui::notify(m, "There was nowhere to stand. Back to where you were.", 4000);
    m.log("noclip: no ground there; back to the start");
    if f.focus.take().is_some() { tp::focus(m, None); }
    if game::coords(m, g).is_none_or(|at| at.distance(f.start) > 0.75) {
        let _ = tp::place(m, g, f.start);
    }
    (l.back, l.down) = (true, Some(Instant::now()));
}

/// A frame of the landing; `true` once the body can be let go.
fn land(m: &Mod, f: &mut Flight, g: Guid) -> bool {
    let mut l = match f.landing {
        Some(l) => l,
        None if !left(f.first, f.shot.pos) => return true,
        None => Landing { since: Instant::now(), seen: None, down: None, water: false, back: false },
    };
    let mut over = false;
    match l.down {
        None => {
            if let Some((z, wet)) = ground(m, f, &mut l) {
                // Once only: a move that didn't take is not tried again.
                let to = Vector3::new(f.shot.pos[0], f.shot.pos[1], z + f.clearance + 0.05);
                if tp::place(m, g, to) {
                    let _ = world::set_heading(m, g, f.shot.heading.to_degrees());
                    (l.water, l.down) = (wet, Some(Instant::now()));
                    m.log(&format!("noclip: set down at {to}"));
                } else {
                    go_back(m, f, &mut l, g);
                }
            } else if l.since.elapsed() >= LOOK {
                go_back(m, f, &mut l, g);
            }
        }
        Some(at) => {
            let stands = l.water || tp::altitude(m, g).is_some_and(|h| h <= 3.0);
            if at.elapsed() >= STEADY && stands {
                over = true;
            } else if at.elapsed() >= HOLD {
                if l.back { over = true } else { go_back(m, f, &mut l, g) }
            }
        }
    }
    f.landing = Some(l);
    over
}

pub fn tick(m: &Mod) {
    let mut s = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    if s.on.is_none() && s.held.is_none() {
        s.last = None;
        return;
    }
    let now = Instant::now();
    let dt = s.last.map_or(0., |t| now.duration_since(t).as_secs_f32().min(0.1));
    s.last = Some(now);
    let Some(h) = s.held else {
        let Some(owner) = s.on.clone() else { return };
        // Not over a trip or another camera's: those hold the body themselves.
        if tp::pending() || sky_cam::busy() { return; }
        let (Want::Body(g), Some(me)) = (want(m, true), game::player_ped(m)) else { return };
        if !tp::alive(m, me) { return; }
        if let Some((held, flight)) = take(m, &owner, me, g) {
            if show(m, &flight) {
                m.log(&format!("noclip: the camera flies, the body waits at {}", flight.start));
                (s.held, s.flight) = (Some(held), Some(flight));
            } else {
                let _ = put_back(m, &held);
                s.on = None;
                crate::ui::notify(m, "Noclip doesn't work with this version of the game.", 4000);
            }
        }
        return;
    };
    if let Some(mut f) = s.flight.take() {
        for name in CONTROLS {
            m.call(n::DISABLE_CONTROL_ACTION, &Args::new().int(0).hash(crate::script_markers::joaat(name)).bool(false));
        }
        // Another character, or a dead one: nothing is moved, only let go.
        let same = game::player_ped(m).is_none_or(|p| p == f.me)
            && world::existence(m, h.body) != Some(false)
            && tp::alive(m, f.me);
        let over = if !same {
            s.on = None;
            true
        } else if f.landing.is_some() || s.on.is_none() {
            land(m, &mut f, h.body)
        } else {
            fly(m, &mut f, dt);
            false
        };
        if !over {
            let _ = show(m, &f);
            s.flight = Some(f);
            return;
        }
        script_cam::clear(&f.owner, Duration::ZERO);
        if f.focus.is_some() { tp::focus(m, None); }
    }
    if put_back(m, &h) {
        m.log("noclip: the body is free again");
        s.held = None;
    }
}

#[cfg(test)]
mod tests {
    use larp_mod_api::Guid;

    use super::{TURN, Want, axes, floor, left, on, pick, release, set, step, turn, wrap};

    #[test]
    fn a_body_let_go_meanwhile_is_put_back_free() {
        let (me, car) = (Guid { low: 1, high: 1 }, Guid { low: 2, high: 1 });
        // Taken while it was hidden: held still.
        let mut held = Some(super::Held { body: me, frozen: true });
        assert!(!super::free_after(&mut held, car), "another body is not noclip's");
        assert!(held.is_some_and(|h| h.frozen));
        assert!(super::free_after(&mut held, me));
        assert!(held.is_some_and(|h| !h.frozen));
        assert!(!super::free_after(&mut None, me));
    }

    #[test]
    fn the_mouse_turns_it_the_short_way_and_the_input_fills_in() {
        use std::f32::consts::PI;
        assert!((turn(PI - 0.1, -PI + 0.1, 5., 0.1) - 0.2).abs() < 1e-4, "across the back, the input not added");
        assert_eq!(turn(1., 1., 0., 0.1), 0., "nobody touches the mouse");
        assert!((turn(1., 1., 1., 0.1) + TURN * 0.1).abs() < 1e-6, "the game's camera stands still");
        assert!(wrap(3. * PI).abs() <= PI + 1e-4);
    }

    #[test]
    fn the_keys_move_it_and_it_stays_in_the_world() {
        let north = || axes(0., 0.);
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3);
        assert!(near(step([1., 2., 3.], north(), 1., 0., 0., 5.), [1., 7., 3.]), "W");
        assert!(near(step([1., 2., 3.], north(), 0., -1., 0., 5.), [-4., 2., 3.]), "A");
        assert!(near(step([1., 2., 3.], north(), 0., 0., 1., 5.), [1., 2., 8.]), "Space");
        assert!(near(step([0., 19_999., 1_999.], north(), 1., 0., 1., 50.), [0., 20_000., 2_000.]));
        assert!(!left([1., 2., 3.], [1., 2., 3.5]) && left([1., 2., 3.], [1., 5., 3.]));
    }

    #[test]
    fn it_lands_below_the_camera_first_and_on_water_if_that_is_all() {
        assert_eq!(floor(Some(5.), Some(40.), None, true), Some((5., false)), "in a building, not on its roof");
        assert_eq!(floor(None, Some(40.), None, false), None, "the ground below may still load");
        assert_eq!(floor(None, Some(40.), None, true), Some((40., false)), "it was under the street");
        assert_eq!(floor(Some(-20.), None, Some(0.), false), Some((0., true)), "not on the sea floor");
        assert_eq!(floor(Some(3.), None, Some(0.), false), Some((3., false)), "a bridge");
        assert_eq!(floor(None, None, Some(0.), true), Some((0., true)));
        assert_eq!(floor(None, None, None, true), None);
    }

    #[test]
    fn noclip_holds_only_what_it_is_sure_of() {
        let g = |low| Guid { low, high: 0 };
        let (ped, car, other) = (g(1), g(2), g(3));
        assert_eq!(pick(ped, Some(false), None, None), Want::Body(ped));
        assert_eq!(pick(ped, Some(true), Some(car), Some(Some(ped))), Want::Body(car), "the driver's car");
        assert_eq!(pick(ped, Some(true), Some(car), Some(Some(other))), Want::Nothing, "a passenger");
        assert_eq!(pick(ped, Some(true), Some(car), Some(None)), Want::Nothing, "no driver");
        assert_eq!(pick(ped, None, None, None), Want::Unsure, "in a car or not, unread");
        assert_eq!(pick(ped, Some(true), None, None), Want::Unsure, "the car unread");
        assert_eq!(pick(ped, Some(true), Some(car), None), Want::Unsure, "the driver's seat unread");
    }

    #[test]
    fn noclip_goes_off_with_the_resource_that_turned_it_on() {
        set("staff", true);
        release("other");
        assert!(on(), "another resource ending leaves it on");
        release("staff");
        assert!(!on());
        set("staff", true);
        set("staff", false);
        assert!(!on());
    }

    #[test]
    fn the_camera_axes_follow_the_game_heading() {
        let (ahead, right) = axes(0., 0.);
        assert!(ahead.x.abs() < 1e-6 && (ahead.y - 1.).abs() < 1e-6, "heading 0 faces north");
        assert!((right.x - 1.).abs() < 1e-6 && right.y.abs() < 1e-6, "with east on the right");
        let (ahead, _) = axes(std::f32::consts::FRAC_PI_2, 0.);
        assert!((ahead.z - 1.).abs() < 1e-6, "looking up flies up");
        let (ahead, _) = axes(0., std::f32::consts::FRAC_PI_2);
        assert!((ahead.x + 1.).abs() < 1e-6, "heading 90 faces west");
    }
}
