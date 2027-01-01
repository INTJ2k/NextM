//! `roads = "maps/x.roads.json"`: the roads of a server's own map ([`sixm_script::roads`]), sent
//! to every game with the resource, and the traffic the server drives on them when a script asks
//! (`roads.traffic`). The simulation is [`sixm_script::roads::traffic`]; the cars go out as
//! shared NPC drivers ([`larp_net::server::road_cars`]).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use larp_net::proto::{PlayerState, VehicleLights, flags, light_flags};
use larp_net::server::Handle;
use larp_net::server::road_cars::{self, RoadThing, RoadView};
use mlua::{Table, Value};
use sixm_script::Vm;
use sixm_script::roads::traffic::{CAR_LENGTH, CarView, Obstacle, Options, TICK, Traffic, Watcher};
use sixm_script::roads::{ENTRY, MAX_BYTES, Roads, dist2, valid_path};

use super::Manifest;

const PEDS: &str = include_str!("../../resources/peds/peds.txt");
const CARS: &str = include_str!("../../resources/peds/vehicles.txt");
/// The most models a script may name for its cars, or their drivers.
const MOST_MODELS: usize = 64;
/// How high a car's own middle is over the road under it (m).
const LIFT: f32 = 0.6;
/// A player this near (m) gets every state, as of a game's own shared drivers; the rest a
/// quarter of them.
const WATCHED: f32 = 100.0;
const UNWATCHED: u32 = 4;
/// Half a car of unknown size, for keeping clear of it.
const HALF_LENGTH: f32 = 2.5;
const HALF_WIDTH: f32 = 1.0;

/// Reads and checks resource `dir`'s roads: the bundle entry that carries them.
pub(super) fn load(dir: &Path, m: &Manifest) -> Result<Option<String>, String> {
    let Some(p) = &m.roads else { return Ok(None) };
    if !valid_path(p) {
        return Err(format!("roads: expected maps/<name>.roads.json, got {p:?}"));
    }
    if m.maps.iter().chain(&m.models).chain(&m.files).chain(&m.server_scripts).chain(&m.client_scripts).chain(&m.ui_page)
        .any(|s| s.replace('\\', "/").eq_ignore_ascii_case(p)) {
        return Err(format!("{p}: declared elsewhere too"));
    }
    // As maps: adding roads to a server-only resource must not send players its other files.
    if m.client_scripts.is_empty() && m.ui_page.is_none() && !m.files.is_empty() {
        return Err("roads: a resource with no client script or page cannot also declare files".into());
    }
    let bytes = super::bounded_file(dir, p, MAX_BYTES, "a roads file is at most 8 MiB").map_err(|e| format!("{p}: {e}"))?;
    let text = String::from_utf8(bytes).map_err(|e| format!("{p}: {e}"))?;
    Roads::parse(&text).map_err(|e| format!("{p}: {e}"))?;
    Ok(Some(text))
}

/// The roads of the running map, for every resource's scripts. A resource that is started again
/// has its new ones here beside its old ones until it stopped: the last count.
#[derive(Clone, Default)]
pub(super) struct Here(Arc<Mutex<Vec<(String, Arc<()>, Arc<Roads>)>>>);

impl Here {
    fn now(&self) -> Option<Arc<Roads>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).last().map(|r| r.2.clone())
    }
}

/// A running resource's roads and traffic: gone with it.
pub(super) struct Kept {
    here: Here,
    instance: Arc<()>,
    traffic: Running,
}

/// The thread that drives the cars, and the word that ends it.
type Running = Arc<Mutex<Option<Arc<AtomicBool>>>>;

fn stop(traffic: &Running) {
    if let Some(over) = traffic.lock().unwrap_or_else(|e| e.into_inner()).take() {
        over.store(true, Ordering::Release);
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        stop(&self.traffic);
        self.here.0.lock().unwrap_or_else(|e| e.into_inner()).retain(|r| !Arc::ptr_eq(&r.1, &self.instance));
    }
}

/// `roads.*` for `vm`, whose resource brings roads if `files` has them. One resource at a time:
/// a game shows one map's.
pub(super) fn bind(vm: &Vm, here: &Here, files: &BTreeMap<String, String>, handle: &Handle) -> Result<Option<Kept>, String> {
    let now = here.clone();
    sixm_script::roads::bind(vm, move || now.now())?;
    let name = vm.name().to_owned();
    let Some(text) = files.get(ENTRY) else {
        return vm.function("roads", "traffic", |_, _: Value| -> mlua::Result<()> {
            Err(mlua::Error::runtime("roads.traffic: only the resource with the roads (`roads = ` in its resource.toml) runs traffic on them"))
        }).map(|()| None);
    };
    let instance = Arc::new(());
    let roads = Arc::new(Roads::parse(text).map_err(|e| format!("roads: {e}"))?);
    {
        let mut all = here.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((other, ..)) = all.iter().find(|r| r.0 != name) {
            return Err(format!("resource {other} already gives this server's roads: one at a time"));
        }
        all.push((name.clone(), instance.clone(), roads.clone()));
    }
    let kept = Kept { here: here.clone(), instance, traffic: Running::default() };
    let (running, handle) = (kept.traffic.clone(), handle.clone());
    vm.function("roads", "traffic", move |_, options: Option<Table>| {
        let Some(t) = options else {
            stop(&running);
            return Ok(());
        };
        let mut fleet = Fleet::new(&roads, Plan::read(&t, &name)?);
        if !fleet.traffic.any_road() {
            return Err(mlua::Error::runtime("roads.traffic: no road here has a lane for cars (2.6 m wide, with a way on at its end)"));
        }
        stop(&running);
        let over = Arc::new(AtomicBool::new(false));
        *running.lock().unwrap_or_else(|e| e.into_inner()) = Some(over.clone());
        let handle = handle.clone();
        std::thread::Builder::new().name("road traffic".into()).spawn(move || {
            // The cars are this run's own: an earlier one's go before these come.
            let mine = Arc::new(());
            fleet.run(&handle, &mine, &over);
            handle.stop_road_cars(&mine);
        }).map_err(|e| mlua::Error::runtime(format!("roads.traffic: {e}")))?;
        Ok(())
    })?;
    Ok(Some(kept))
}

/// What a script asked for.
struct Plan {
    options: Options,
    zone: u32,
    /// Models by [`CarView::kind`].
    cars: Vec<u64>,
    drivers: Vec<u64>,
}

fn listed<'a>(text: &'a str, pick: impl Fn(&str, &str) -> bool + 'a) -> impl Iterator<Item = u64> + 'a {
    text.lines().filter(|l| !l.starts_with('#')).filter_map(move |line| {
        let mut parts = line.split('|');
        let (category, name, model) = (parts.next()?, parts.next()?, parts.next()?);
        if !pick(category, name) { return None; }
        u64::from_str_radix(model.trim(), 16).ok()
    })
}

/// A model by its listed name or its 16 hex digits.
fn model(text: &'static str, said: &str) -> Option<u64> {
    listed(text, |_, name| name.eq_ignore_ascii_case(said)).next().or_else(|| {
        let digits = said.strip_prefix("0x").unwrap_or(said);
        (digits.len() == 16).then(|| u64::from_str_radix(digits, 16).ok()).flatten().filter(|&m| m != 0)
    })
}

fn seed_of(name: &str) -> u64 {
    // FNV-1a.
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

impl Plan {
    fn read(t: &Table, name: &str) -> mlua::Result<Plan> {
        let fail = |why: String| mlua::Error::runtime(format!("roads.traffic: {why}"));
        let mut plan = Plan {
            options: Options { density: 0.0, most: road_cars::MOST, seed: seed_of(name), lengths: Vec::new() },
            zone: 0, cars: Vec::new(), drivers: Vec::new(),
        };
        let whole = |v: &Value, most: f64| match v {
            Value::Integer(n) => Some(*n as f64),
            Value::Number(n) => Some(*n),
            _ => None,
        }.filter(|n| n.fract() == 0.0 && (0.0..=most).contains(n));
        let mut density = None;
        for pair in t.clone().pairs::<Value, Value>() {
            let (k, v) = pair?;
            let k = k.as_string().map(|s| s.to_string_lossy()).ok_or_else(|| fail("options go by name".into()))?;
            match k.as_str() {
                "density" => density = Some(match v {
                    Value::Integer(n) => n as f64,
                    Value::Number(n) => n,
                    _ => f64::NAN,
                }),
                "most" => plan.options.most = whole(&v, road_cars::MOST as f64).ok_or_else(|| fail(format!("most is a whole number up to {}", road_cars::MOST)))? as usize,
                "zone" => plan.zone = whole(&v, f64::from(u32::MAX)).ok_or_else(|| fail("zone is a whole number from 0".into()))? as u32,
                "seed" => plan.options.seed = whole(&v, 9e15).ok_or_else(|| fail("seed is a whole number from 0".into()))? as u64,
                "cars" | "drivers" => {
                    let Value::Table(list) = v else { return Err(fail(format!("{k} is a list"))) };
                    if list.raw_len() == 0 || list.raw_len() > MOST_MODELS {
                        return Err(fail(format!("{k} lists 1 to {MOST_MODELS} models")));
                    }
                    for v in list.sequence_values::<Value>() {
                        let (said, length) = match v? {
                            Value::String(s) => (s.to_string_lossy(), None),
                            Value::Table(t) if k == "cars" => {
                                let length: f32 = t.raw_get("length").map_err(|_| fail("a car's length is in metres".into()))?;
                                if !(2.0..=12.0).contains(&length) {
                                    return Err(fail("a car's length is 2 to 12 m".into()));
                                }
                                (t.raw_get::<String>("model").map_err(|_| fail("a car is a model, or {model =, length =}".into()))?, Some(length))
                            }
                            _ => return Err(fail(format!("{k} lists models by name or 16 hex digits"))),
                        };
                        let of = model(if k == "cars" { CARS } else { PEDS }, &said).ok_or_else(|| fail(format!("{k}: no model {said:?}")))?;
                        if k == "cars" {
                            plan.cars.push(of);
                            plan.options.lengths.push(length.unwrap_or(CAR_LENGTH));
                        } else {
                            plan.drivers.push(of);
                        }
                    }
                }
                _ => return Err(fail(format!("no option {k:?}"))),
            }
        }
        let density = density.filter(|d| (0.0..=1.0).contains(d)).ok_or_else(|| fail("density is a number from 0 to 1".into()))?;
        plan.options.density = density as f32;
        if plan.cars.is_empty() {
            const EVERYDAY: [&str; 12] = ["asterope2", "blista2", "emperor", "feroci", "fr36", "futo", "intruder", "penumbra", "primo", "stanier", "sultan", "willard"];
            plan.cars = listed(CARS, |_, name| EVERYDAY.contains(&name)).collect();
            plan.options.lengths = vec![CAR_LENGTH; plan.cars.len()];
        }
        if plan.drivers.is_empty() {
            plan.drivers = listed(PEDS, |_, name| name.contains("_genpop_casual_")).collect();
        }
        Ok(plan)
    }
}

/// The simulated cars and the shared objects that show them.
struct Fleet {
    traffic: Traffic,
    plan: Plan,
    /// The object of each simulated car, and how many states it had.
    objects: BTreeMap<u32, (u32, u32)>,
    /// Milliseconds of driving: the time in the states.
    clock: u32,
    ticks: u32,
}

impl Fleet {
    fn new(roads: &Roads, plan: Plan) -> Fleet {
        Fleet { traffic: Traffic::new(roads, plan.options.clone()), plan, objects: BTreeMap::new(), clock: 0, ticks: 0 }
    }

    /// Drives until `over`.
    fn run(&mut self, handle: &Handle, instance: &Arc<()>, over: &AtomicBool) {
        let tick = Duration::from_secs_f32(TICK);
        let mut next = Instant::now();
        while !over.load(Ordering::Acquire) {
            // One that was stopped just now may still have its cars out.
            if !handle.keep_road_cars(instance, self.plan.zone) {
                std::thread::sleep(tick * 4);
                next = Instant::now();
                continue;
            }
            let busy = self.step(handle, instance);
            next += if busy { tick } else { tick * 5 };
            let now = Instant::now();
            if now > next + tick * 5 {
                // Held up (a busy PC): on from here, not all of it at once.
                self.late(now - next);
                next = now;
            }
            std::thread::sleep(next.saturating_duration_since(now));
        }
    }

    fn late(&mut self, by: Duration) {
        self.clock = self.clock.wrapping_add(by.as_millis() as u32);
    }

    /// One tick. False: nobody is there and nothing drives.
    fn step(&mut self, handle: &Handle, instance: &Arc<()>) -> bool {
        let Some(view) = handle.road_view(instance) else { return false };
        if view.players.is_empty() && self.traffic.is_empty() {
            return false;
        }
        for id in &view.lost {
            if let Some((&car, _)) = self.objects.iter().find(|(_, o)| o.0 == *id) {
                self.objects.remove(&car);
                self.traffic.release(car);
            }
        }
        let (watchers, things) = around(&view);
        let step = self.traffic.step(&watchers, &things);
        self.ticks = self.ticks.wrapping_add(1);
        self.clock = self.clock.wrapping_add((TICK * 1000.0) as u32);
        for (car, player) in step.hit {
            if let Some((object, _)) = self.objects.remove(&car) {
                handle.give_road_car(instance, object, player);
            }
        }
        let gone: Vec<u32> = step.went.iter().filter_map(|car| self.objects.remove(car)).map(|o| o.0).collect();
        if !gone.is_empty() {
            handle.remove_road_cars(instance, &gone);
        }
        let night = { let hour = handle.world().hour; !(6..20).contains(&hour) };
        if !step.came.is_empty() {
            let views: BTreeMap<u32, CarView> = self.traffic.cars().map(|c| (c.id, *c)).collect();
            let new: Vec<(u32, (u64, PlayerState))> = step.came.iter().filter_map(|car| {
                let state = self.state(views.get(car)?, 0, night);
                Some((*car, (state.model, state)))
            }).collect();
            let states: Vec<(u64, PlayerState)> = new.iter().map(|n| n.1).collect();
            let ids = handle.add_road_cars(instance, &states);
            for ((car, _), id) in new.iter().zip(ids) {
                match id {
                    Some(id) => { self.objects.insert(*car, (id, 0)); }
                    None => self.traffic.release(*car),
                }
            }
        }
        let mut states = Vec::new();
        for c in self.traffic.cars() {
            let Some(&(object, seq)) = self.objects.get(&c.id) else { continue };
            let watched = watchers.iter().any(|w| dist2(w.pos, c.pos) < WATCHED);
            if watched || seq == 0 || self.ticks.wrapping_add(c.id).is_multiple_of(UNWATCHED) {
                states.push((c.id, object, self.state(c, seq + 1, night)));
            }
        }
        for (car, _, s) in &states {
            if let Some(o) = self.objects.get_mut(car) {
                o.1 = s.seq;
            }
        }
        handle.drive_road_cars(instance, states.into_iter().map(|(_, object, s)| (object, s)).collect());
        true
    }

    fn state(&self, c: &CarView, seq: u32, night: bool) -> PlayerState {
        let mut lights = 0;
        if night { lights |= light_flags::HEADLIGHTS; }
        if c.braking { lights |= light_flags::BRAKE_LIGHTS; }
        // The same driver for a car all its life.
        let driver = seed_of("driver").wrapping_add(u64::from(c.id)).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
        PlayerState {
            seq,
            time: self.clock,
            pos: [c.pos[0], c.pos[1], c.pos[2] + LIFT],
            heading: c.heading,
            pitch: c.pitch,
            speed: c.speed,
            velocity: c.velocity,
            health: 200,
            flags: flags::IN_VEHICLE | flags::DRIVER | flags::ENGINE,
            model: self.plan.drivers[driver as usize % self.plan.drivers.len()],
            vehicle: self.plan.cars[c.kind % self.plan.cars.len()],
            seat: -1,
            lights: Some(VehicleLights { flags: lights, siren: 0 }),
            ..PlayerState::default()
        }
    }
}

fn around(view: &RoadView) -> (Vec<Watcher>, Vec<Obstacle>) {
    let watchers = view.players.iter().map(|p| Watcher { id: p.id, pos: p.sees, most: view.drivers.saturating_sub(p.others) }).collect();
    let thing = |t: &RoadThing, driver: Option<u32>| Obstacle {
        pos: t.pos, velocity: t.velocity, heading: t.heading,
        half_length: if t.car { HALF_LENGTH } else { 0.0 },
        half_width: if t.car { HALF_WIDTH } else { 0.35 },
        driver,
    };
    let things = view.players.iter().filter_map(|p| Some(thing(p.body.as_ref()?, p.driving.then_some(p.id))))
        .chain(view.things.iter().map(|t| thing(t, None))).collect();
    (watchers, things)
}

#[cfg(test)]
mod tests;
