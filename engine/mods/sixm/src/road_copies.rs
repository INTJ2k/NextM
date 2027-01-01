//! Copies of the cars a server drives on its own roads (`larp_net::server::road_cars`).
//!
//! Such a car is a body of the game's like any copy: its velocity is set each tick, its own
//! wheels and springs carry it over the road. Its owner is no game but the server, which moves it
//! along a lane and keeps every one of its cars clear of the others and of everybody. So the copy
//! has nothing to work out for itself: it is to be where the server says, and here is what keeps
//! it there.
//!
//! - Between two states, or while none come, it goes on along its lane ([`shown`]): the game has
//!   the same roads file.
//! - A body that came to rest sleeps: the velocity set on it reads back 0 and it stands (first
//!   run on a map of a server's own, 2026-12-23: 110 stalls of 110, none frozen, static or
//!   halted). SET_VEHICLE_FORWARD_SPEED wakes it (17 of 17, at once), so it is woken as soon as
//!   the server's car sets off. Street traffic is woken only straight behind its place and with a
//!   free road ahead, as each game has other cars there: 106 of the 110 were refused for that.
//! - One the game does not move all the same (no ground loaded so far off) is moved along the
//!   lane every tick, and the game asked again each second.
//! - One that is well off its place is put there: at once where nobody sees it or it is far off,
//!   else after a second.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, Vector3, natives as n};
use larp_net::PlayerState;
use larp_net::proto::light_flags;
use sixm_script::roads::traffic::lanes::{Lanes, Pose};

use crate::world;

/// How long a car goes on along its lane with no word of it, and how hard one that brakes then
/// slows (m/s2; the server's own cars').
const ON_ALONE: f32 = 1.5;
const BRAKES: f32 = 3.5;
const STRAIGHT: f32 = 0.3;
/// A state this old still says where the car is.
pub(crate) const FRESH: Duration = Duration::from_millis(1500);

/// Off its place by this (m along the ground, m up or down, degrees): not where it belongs.
const OFF: f32 = 6.0;
const OFF_HEIGHT: f32 = 1.5;
const OFF_TURN: f32 = 50.0;
/// Asleep, a car turned this far (degrees) from its lane would be pushed off it.
const PUSH_TURN: f32 = 20.0;
/// Farther off than this it is put in place at once, seen or not; so is one this far from us.
const FAR_OFF: f32 = 25.0;
const FAR_FROM_US: f32 = 60.0;
/// Seen and near, it is given this long to get there by itself.
const OFF_FOR: Duration = Duration::from_secs(1);
const PUT_AGAIN: Duration = Duration::from_millis(500);
/// A body made a moment ago is left alone: waking one crashed the game (2026-12-12).
const NEW: Duration = Duration::from_secs(1);
/// Below this (m/s) a body rests; above this its car should be driving.
const RESTS: f32 = 0.3;
const DRIVES: f32 = 0.5;
const WAKE_AGAIN: Duration = Duration::from_millis(120);
/// Woken so often in a row and still at rest: moved along its lane instead.
const WAKES: u8 = 3;
/// How often the game is asked whether it moves such a car again, and not before this after it
/// fell through the road.
const ASK: Duration = Duration::from_secs(1);
const FELL: Duration = Duration::from_secs(8);

/// The state of a server's car to show at `t` seconds (its clock), where its newest state is
/// older than that: on along its lane. `shown`: what goes on straight from that state.
pub(crate) fn shown(lanes: Option<&Lanes>, history: &VecDeque<(PlayerState, Instant)>, t: f64, mut shown: PlayerState) -> PlayerState {
    let Some((last, _)) = history.back() else { return shown };
    let past = (t - f64::from(last.time) / 1000.0) as f32;
    if !(past > 0.0) || last.vehicle == 0 || last.vehicle != shown.vehicle { return shown; }
    let Some(lanes) = lanes else { return shown };
    let past = past.min(ON_ALONE);
    let braking = last.lights.is_some_and(|l| l.flags & light_flags::BRAKE_LIGHTS != 0);
    let v = last.speed.max(0.0);
    let (by, speed) = if braking {
        let d = past.min(v / BRAKES);
        (v * d - 0.5 * BRAKES * d * d, v - BRAKES * d)
    } else {
        (v * past, v)
    };
    let Some((at, got)) = lanes.ahead(&Pose { pos: last.pos, heading: last.heading, pitch: last.pitch }, by) else { return shown };
    let stops = got < by - 0.01;
    // Into a junction, its way not known yet: straight on for a moment.
    if stops && past < STRAIGHT { return shown; }
    // Not to be pushed on against a place that stays: no word for so long, or no way known.
    let speed = if past >= ON_ALONE || stops { 0.0 } else { speed };
    let (sin, cos) = at.heading.to_radians().sin_cos();
    let (up, flat) = at.pitch.to_radians().sin_cos();
    (shown.pos, shown.heading, shown.pitch, shown.speed) = (at.pos, at.heading, at.pitch, speed);
    shown.velocity = [-sin * flat * speed, cos * flat * speed, up * speed];
    shown
}

/// What is known of a copy this tick.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seen {
    /// From the copy to its place: ahead (along the lane), across, and up (m).
    pub ahead: f32,
    pub across: f32,
    pub up: f32,
    /// Degrees from how it points to how it should.
    pub turn: f32,
    /// How fast the body moves (none: unread), and how fast its nose is to move.
    pub read: Option<f32>,
    pub want: f32,
    pub from_us: Option<f32>,
    /// Our player, on foot, stands right ahead of it.
    pub person: bool,
    /// One of us sits in it: it is only ever woken.
    pub aboard: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Do {
    /// Steered by its velocity.
    Steer,
    /// Woken at this speed (m/s), then steered.
    Wake(f32),
    /// Put on its place.
    Put,
    /// Moved along its lane.
    Glide,
}

/// What is kept of a copy from tick to tick.
#[derive(Debug, Default)]
pub(crate) struct Follow {
    car: Option<Guid>,
    since: Option<Instant>,
    off: Option<Instant>,
    put: Option<Instant>,
    woke: Option<Instant>,
    wakes: u8,
    /// Moved along its lane since the game was last asked for it, or may next be.
    glide: Option<Instant>,
    fell: Option<Instant>,
}

impl Follow {
    /// `on_screen`, `ground` (whether it is loaded there): read only when they matter.
    pub(crate) fn next(&mut self, car: Guid, seen: &Seen, now: Instant, on_screen: impl FnOnce() -> Option<bool>, ground: impl FnOnce() -> Option<bool>) -> Do {
        if self.car != Some(car) { *self = Follow { car: Some(car), since: Some(now), ..Follow::default() }; }
        let after = |t: Option<Instant>, d: Duration| t.is_none_or(|t| now.saturating_duration_since(t) >= d);
        if !after(self.since, NEW) { return Do::Steer; }
        let moves = seen.read.is_some_and(|r| r >= DRIVES);
        if moves { self.wakes = 0; }
        let gap = seen.ahead.hypot(seen.across);
        let asleep = seen.read.is_some_and(|r| r < RESTS);
        if !seen.aboard {
            let off = gap > OFF || seen.up.abs() > OFF_HEIGHT || seen.turn.abs() > OFF_TURN
                || asleep && seen.want > DRIVES && seen.turn.abs() > PUSH_TURN;
            if !off { self.off = None; }
            else {
                let since = *self.off.get_or_insert(now);
                let due = gap > FAR_OFF || seen.from_us.is_none_or(|d| d > FAR_FROM_US)
                    || after(Some(since), OFF_FOR) || on_screen() == Some(false);
                if due && after(self.put, PUT_AGAIN) {
                    self.put = Some(now);
                    // Under the road: there is nothing there to stand on.
                    if seen.up > OFF_HEIGHT { self.fell = Some(now); self.glide = Some(now); }
                    return Do::Put;
                }
            }
            if let Some(asked) = self.glide {
                if seen.person { return Do::Steer; }
                if after(Some(asked), ASK) && after(self.fell, FELL) && seen.want > DRIVES {
                    self.glide = Some(now);
                    if ground() != Some(false) { return Do::Wake(seen.want); }
                }
                return Do::Glide;
            }
        }
        if !asleep || seen.want <= DRIVES || seen.person { return Do::Steer; }
        // A little short of where the server's car stands is where it stands.
        if !after(self.woke, WAKE_AGAIN) { return Do::Steer; }
        if !seen.aboard && (self.wakes >= WAKES || ground() == Some(false)) {
            self.glide = Some(now);
            return Do::Glide;
        }
        (self.woke, self.wakes) = (Some(now), self.wakes.saturating_add(1));
        Do::Wake(seen.want)
    }

    /// The body was woken and read back `read` m/s for the `want` it was given.
    pub(crate) fn woken(&mut self, want: f32, read: Option<f32>) {
        if read.is_some_and(|r| r >= 0.5 * want) { self.glide = None; }
    }

    fn gliding(&self) -> bool { self.glide.is_some() }
}

/// The copies here, for [`report`] and for whether a place is taken. All on the game tick.
#[derive(Clone, Copy)]
struct Row {
    id: u32,
    car: Guid,
    /// Where the server has it, and which way it faces.
    place: [f32; 4],
    gap: f32,
    up: f32,
    from_us: f32,
    owner: f32,
    /// Since when it has stood while the server's drives; the longest it did (s).
    stood: Option<Instant>,
    longest: f32,
    /// The farthest it was off (m), once it had been in place.
    worst: f32,
    settled: bool,
    puts: u32,
    wakes: u32,
    glides: bool,
    seen: Instant,
}

static ROWS: Mutex<Vec<Row>> = Mutex::new(Vec::new());
/// How much higher than the server's word a model's middle is on its wheels (m).
static HEIGHT: Mutex<Vec<(u64, f32)>> = Mutex::new(Vec::new());

fn rows() -> MutexGuard<'static, Vec<Row>> { ROWS.lock().unwrap_or_else(|e| e.into_inner()) }

/// What is measured of copy `id` this tick.
pub(crate) fn note(id: u32, car: Guid, place: [f32; 4], seen: &Seen, owner: f32, follow: &Follow, did: Do, now: Instant) {
    let mut all = rows();
    all.retain(|r| r.id == id || now.saturating_duration_since(r.seen) < Duration::from_secs(5));
    let i = all.iter().position(|r| r.id == id).unwrap_or_else(|| {
        all.push(Row { id, car, place, gap: 0.0, up: 0.0, from_us: 0.0, owner: 0.0, stood: None, longest: 0.0, worst: 0.0, settled: false, puts: 0, wakes: 0, glides: false, seen: now });
        all.len() - 1
    });
    let r = &mut all[i];
    if r.car != car { (r.car, r.stood, r.settled) = (car, None, false); }
    r.place = place;
    (r.gap, r.up, r.from_us, r.owner, r.glides, r.seen) = (seen.ahead.hypot(seen.across), seen.up, seen.from_us.unwrap_or(-1.0), owner, follow.gliding(), now);
    if r.gap < 1.5 { r.settled = true; }
    if r.settled { r.worst = r.worst.max(r.gap); }
    match did { Do::Put => r.puts += 1, Do::Wake(_) => r.wakes += 1, _ => {} }
    // The game's velocity of one that is moved along says nothing.
    let stands = owner > 1.0 && !matches!(did, Do::Glide | Do::Put) && seen.read.is_some_and(|v| v < RESTS);
    r.stood = if stands { r.stood.or(Some(now)) } else { None };
    if let Some(t) = r.stood { r.longest = r.longest.max(now.saturating_duration_since(t).as_secs_f32()); }
}

/// Whether `car` is a copy of a server's car that is off its place: it is about to leave.
pub(crate) fn leaving(car: Guid) -> bool {
    rows().iter().any(|r| r.car == car && r.gap > OFF * 0.5)
}

/// `model`'s middle on its wheels was `up` m over the server's word for it.
pub(crate) fn note_height(model: u64, up: f32) {
    let mut all = HEIGHT.lock().unwrap_or_else(|e| e.into_inner());
    match all.iter().position(|h| h.0 == model) {
        Some(i) => all[i].1 += (up - all[i].1) * 0.05,
        None if all.len() < 256 => all.push((model, up)),
        None => {}
    }
}

pub(crate) fn height(model: u64) -> f32 {
    HEIGHT.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|h| h.0 == model).map_or(0.0, |h| h.1)
}

/// `mod sixm roadcars [reset]`: each copy of a server's car here against its place.
pub(crate) fn report(reset: bool) -> String {
    let now = Instant::now();
    let mut all = rows();
    if reset {
        all.clear();
        return "road cars: measured anew".into();
    }
    all.sort_unstable_by(|a, b| a.from_us.total_cmp(&b.from_us));
    let live: Vec<&Row> = all.iter().filter(|r| now.saturating_duration_since(r.seen) < Duration::from_secs(1)).collect();
    let standing = live.iter().filter(|r| r.stood.is_some_and(|t| now.saturating_duration_since(t) > Duration::from_secs(2))).count();
    let mut gaps: Vec<f32> = live.iter().map(|r| r.gap).collect();
    gaps.sort_unstable_by(f32::total_cmp);
    let at = |share: usize| gaps.get((gaps.len() * share / 100).min(gaps.len().saturating_sub(1))).copied().unwrap_or(0.0);
    let mut out = format!("road cars: {} here, off their place {:.1} m at the median, {:.1} at the 90th, {:.1} at most; {standing} stand while theirs drives; {} moved along",
        live.len(), at(50), at(90), at(100), live.iter().filter(|r| r.glides).count());
    for r in live {
        out.push_str(&format!("\ncar={} at={:.1},{:.1},{:.1},{:.0} away={:.0} off={:.1} up={:.2} theirs_mps={:.1} stands={:.1} longest={:.1} worst={:.1} puts={} wakes={} moved={}",
            r.id, r.place[0], r.place[1], r.place[2], r.place[3], r.from_us, r.gap, r.up, r.owner, r.stood.map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32()), r.longest, r.worst, r.puts, r.wakes, u8::from(r.glides)));
    }
    let heights = HEIGHT.lock().unwrap_or_else(|e| e.into_inner());
    if !heights.is_empty() {
        out.push_str("\nheight over the server's word:");
        for (model, up) in heights.iter() { out.push_str(&format!(" {model:016x}={up:.2}")); }
    }
    out
}

/// Whether the game says it draws `car` now.
pub(crate) fn on_screen(m: &Mod, car: Guid) -> Option<bool> {
    m.call(n::IS_ENTITY_ON_SCREEN, &Args::new().guid(car)).map(|r| r.bool())
}

pub(crate) fn ground(m: &Mod, car: Guid) -> Option<bool> {
    m.call(n::HAS_COLLISION_LOADED_AROUND_ENTITY, &Args::new().guid(car)).map(|r| r.bool())
}

/// Whether `car` can be put at `at`: we are not there, nor a car that stays there. Another of
/// the server's cars has its own place, and the server keeps those apart.
pub(crate) fn free(m: &Mod, car: Guid, at: Vector3, from_us: Option<f32>) -> bool {
    from_us.is_some_and(|d| d > 4.0) && match world::closest_vehicle_read(m, at, 2.5, 0) {
        Some(None) => true,
        Some(Some(g)) => g == car || leaving(g),
        None => false,
    }
}

/// Wakes `car` at `speed` m/s along its nose: what it then reads.
pub(crate) fn wake(m: &Mod, car: Guid, speed: f32) -> Option<f32> {
    // Never seen set on such a copy, but a body that is held stays where it is.
    for (held, native, off) in [(n::_IS_ENTITY_FROZEN, n::FREEZE_ENTITY_POSITION, true), (n::_IS_VEHICLE_BROUGHT_TO_HALT, n::STOP_BRINGING_VEHICLE_TO_HALT, false)] {
        if m.call(held, &Args::new().guid(car)).is_some_and(|r| r.bool()) {
            let args = Args::new().guid(car);
            m.call(native, &if off { args.bool(false) } else { args });
        }
    }
    m.call(n::SET_VEHICLE_FORWARD_SPEED, &Args::new().guid(car).float(speed).bool(false))?;
    world::velocity_read(m, car).map(|v| v.x.hypot(v.y))
}

#[cfg(test)]
mod tests;
