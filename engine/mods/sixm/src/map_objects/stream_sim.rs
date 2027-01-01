//! A drive or a flight through an imported map, with no game: the streaming's own code (which
//! areas run, when their keys are made, the placer's whole tick with its budgets) over real map
//! files, against a stand-in for the title that answers its natives with the title's measured
//! rates and limits. It says for every second what a player would have missed: placements within
//! view with neither their near nor any far version there (holes), and things that came into an
//! empty place near the player (pops).
//!
//! What is the real code: `area_reach` (choice, asks), `own_models::staging_due`, the map parser,
//! and all of [`super::tick_placer`]. What is a model of the rest is in [`Costs`], each number with
//! where it was measured.
//!
//! Over a map of your own (its imported resources), written to a table:
//! `SIXM_STREAM_MAP=<folder of resources> cargo test -p sixm --lib stream_sim_map -- --ignored --nocapture`
//! with `SIXM_STREAM_PATH` = `x,y,z;x,y,z;...` (or a `*.check.json` of the test town), and
//! `SIXM_STREAM_SPEED` (m/s), `SIXM_STREAM_TILE` (n: the map n x n times, side by side),
//! `SIXM_STREAM_NORMAL_MAP=1` (the game's own map loaded beside it), `SIXM_STREAM_OUT` (the table),
//! `SIXM_STREAM_PUT=1` (as noclip: the title says the player stands).

use super::*;
use crate::area_reach::{self, Asks, Budget, Cost};
use crate::own_models::{SolidStatus, GIVE_EVERY, GIVE_EVERY_BEHIND};
use larp_mod_api::{Api, CommandFn, RawPad, RawRow, ScriptStartFn, TickFn, VERSION};
use sixm_script::content::Area;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::ffi::{c_char, c_void};

/// As `own_models::release`: a key goes back this long after its last want (20 s of grace, or 2 s
/// while parts wait for the room, and 3 s out of its slot), so many a pass.
const KEY_GRACE: Duration = Duration::from_secs(23);
const KEY_GRACE_NEEDED: Duration = Duration::from_secs(5);
/// Keys that wait for their turn from which they go back that often.
const BEHIND: usize = 256;
/// Measured in the game (a dense downtown at 40 m/s): three a pass of 1 ms, not the 16 it may take.
const GIVE_A_PASS: usize = 3;
/// Measured too (2026-12-23, 0.19 ms a key to free and 0.11 to ask out, of a pass's 2 ms);
/// `SIXM_STREAM_GIVE` tries others.
const GIVE_A_PASS_BEHIND: usize = 7;

/// Parts read at once (`own_models`: a quarter of the computer's threads, 4 at most).
const READERS: usize = 4;

/// The title and this computer, in numbers.
#[derive(Clone, Copy)]
struct Costs {
    frame: Duration,
    /// Models the title streams in a second once asked, and the least one takes. 60 is what was asked of
    /// it, not what it can do: 151 came in one second, 59 of them within 100 ms (live 2026-12-23, a
    /// dense downtown). `SIXM_STREAM_MODELS` tries others.
    models_a_second: f32,
    model_least: Duration,
    /// Frames until a created object is found, and until a deleted one is gone.
    create_frames: u32,
    delete_frames: u32,
    /// The title takes a released object past this (live: 223 to 237 m).
    cull: f32,
    /// The rest of the game's own use of the script rows (a guess) and of the side records (live:
    /// 307 in an empty district, 740 in a busy one).
    rows_used: usize,
    records_used: u32,
    /// Free model slots (live: 3859 with the stock map hidden, 3847 with it loaded) and memory.
    keys: u64,
    bytes: u64,
    /// A served bundle's way here, bytes a second (a guess: from the cache on disk).
    bytes_a_second: f32,
    /// A bundle's models read and planned by the worker, bytes a second (live: about 0.6 s for a
    /// town's part of 11 MB, one after another).
    /// Each of [`READERS`] by itself.
    plan_a_second: f32,
    /// A staging on its worker: at least, and for each new key (guesses).
    stage_least: Duration,
    stage_a_key: Duration,
    /// A key registered on the game's thread (2 ms of a frame go to these).
    key: Duration,
    /// A new model's fit, and its collision (live: 0.4 to 15 ms, mostly about 2).
    fit: Duration,
    collision: Duration,
    /// Keys given back a pass while many wait.
    give_behind: usize,
    /// The player is put along (noclip), so the title says they stand.
    put: bool,
}

impl Costs {
    const TOWN: Self = Self {
        frame: Duration::from_micros(16_667),
        models_a_second: 60.0,
        model_least: Duration::from_millis(80),
        create_frames: 3,
        delete_frames: 2,
        cull: 223.0,
        rows_used: 40,
        records_used: 307,
        keys: 3859,
        bytes: 8 << 30,
        bytes_a_second: 60e6,
        plan_a_second: 18e6,
        stage_least: Duration::from_millis(60),
        stage_a_key: Duration::from_micros(150),
        key: Duration::from_micros(300),
        fit: Duration::from_micros(400),
        collision: Duration::from_micros(2000),
        give_behind: GIVE_A_PASS_BEHIND,
        put: false,
    };
    /// The game's own map stands loaded beside it: more of every pool is the game's.
    const BESIDE_NORMAL_MAP: Self = Self { rows_used: 90, records_used: 740, keys: 3847, bytes: 4 << 30, ..Self::TOWN };
}

// --- The stand-in title ---

struct Object {
    model: u64,
    pos: [f32; 3],
    belongs: bool,
    visible: bool,
    /// Frames until it is there (a create on its way) or gone (a delete on its way).
    coming: u32,
    going: Option<u32>,
}

struct Title {
    costs: Costs,
    at: [f32; 3],
    velocity: [f32; 3],
    next: u64,
    objects: HashMap<u64, Object>,
    of_model: HashMap<u64, Vec<u64>>,
    queue: VecDeque<(u64, Instant)>,
    queued: HashSet<u64>,
    loaded: HashSet<u64>,
    pinned: HashSet<u64>,
    credit: f32,
    fitted: HashSet<u64>,
    keys: HashSet<u64>,
    unknown: BTreeSet<u64>,
    /// Models loaded, and those of them that had been before.
    loads: usize,
    ever: HashSet<u64>,
}

thread_local! {
    static TITLE: RefCell<Option<Title>> = const { RefCell::new(None) };
}

fn title<R>(f: impl FnOnce(&mut Title) -> R) -> R {
    TITLE.with_borrow_mut(|t| f(t.as_mut().expect("a simulation is running")))
}

impl Title {
    fn new(costs: Costs) -> Self {
        Self { costs, at: [0.0; 3], velocity: [0.0; 3], next: 1, objects: HashMap::new(), of_model: HashMap::new(),
            queue: VecDeque::new(), queued: HashSet::new(), loaded: HashSet::new(), pinned: HashSet::new(), credit: 0.0,
            fitted: HashSet::new(), keys: HashSet::new(), unknown: BTreeSet::new(), loads: 0, ever: HashSet::new() }
    }

    fn remove(&mut self, id: u64) {
        let Some(o) = self.objects.remove(&id) else { return };
        let Some(list) = self.of_model.get_mut(&o.model) else { return };
        list.retain(|&x| x != id);
        if list.is_empty() && !self.pinned.contains(&o.model) { self.loaded.remove(&o.model); }
    }

    /// A frame of the title's own: models stream in, objects come, go and are culled.
    fn frame(&mut self, now: Instant, dt: f32) {
        self.credit = (self.credit + dt * self.costs.models_a_second).min(4.0);
        while self.credit >= 1.0 {
            let Some(&(model, asked)) = self.queue.front() else { break };
            if now.saturating_duration_since(asked) < self.costs.model_least { break; }
            self.queue.pop_front();
            self.queued.remove(&model);
            self.loaded.insert(model);
            self.loads += 1;
            self.ever.insert(model);
            self.credit -= 1.0;
        }
        let (at, cull) = (self.at, self.costs.cull);
        let mut gone = Vec::new();
        for (&id, o) in &mut self.objects {
            o.coming = o.coming.saturating_sub(1);
            if let Some(left) = &mut o.going {
                *left = left.saturating_sub(1);
                if *left == 0 { gone.push(id); }
            } else if !o.belongs && o.coming == 0 && dist(o.pos, v3(at)) > cull {
                gone.push(id);
            }
        }
        for id in gone { self.remove(id); }
        TEST_TRACKER.set(Some(TrackerCount {
            used: self.costs.rows_used + self.objects.values().filter(|o| o.belongs).count(), size: 400, free_empty: false }));
        TEST_RECORDS.set(Some(PoolReading::Counts(self.costs.records_used + self.objects.len() as u32, 1850)));
    }

    fn there(&self, id: u64) -> Option<&Object> {
        self.objects.get(&id).filter(|o| o.coming == 0)
    }
}

fn read_vector(a: &[u64]) -> [f32; 3] {
    [f32::from_bits(a[0] as u32), f32::from_bits((a[0] >> 32) as u32), f32::from_bits(a[1] as u32)]
}

extern "C" fn invoke(hash: u64, args: *const u64, count: u32, out: *mut u64) -> bool {
    // SAFETY: as the host is called: `count` argument slots, four slots for the answer.
    let (a, out) = unsafe { (std::slice::from_raw_parts(args, count as usize), std::slice::from_raw_parts_mut(out, 4)) };
    out.fill(0);
    clock::pass(Duration::from_micros(match hash {
        n::CREATE_OBJECT => 60,
        n::REQUEST_MODEL => 30,
        n::DELETE_OBJECT => 20,
        n::GET_CLOSEST_OBJECT_OF_TYPE => 12,
        _ => 1,
    }));
    let vector = |out: &mut [u64], p: [f32; 3]| {
        out[0] = u64::from(p[0].to_bits()) | (u64::from(p[1].to_bits()) << 32);
        out[1] = u64::from(p[2].to_bits());
    };
    title(|t| {
        match hash {
            n::PLAYER_PED_ID => out[..2].copy_from_slice(&[999, 1]),
            n::GET_ENTITY_COORDS => {
                let p = if (a[0], a[1]) == (999, 1) { t.at } else if let Some(o) = t.there(a[0]) { o.pos } else { return false };
                vector(out, p);
            }
            // A level chase camera looking along the simulated route, north at rest.
            n::GET_FINAL_RENDERED_CAM_COORD => vector(out, t.at),
            n::GET_FINAL_RENDERED_CAM_ROT => {
                let [x, y, _] = t.velocity;
                let heading = if x == 0. && y == 0. { 0. } else { (-x).atan2(y) };
                vector(out, [0., 0., heading]);
            }
            n::GET_FINAL_RENDERED_CAM_FOV => out[0] = u64::from(1.1_f32.to_bits()),
            n::GET_ENTITY_VELOCITY => vector(out, if t.costs.put { [0.0; 3] } else { t.velocity }),
            n::IS_SCREEN_FADED_IN | n::IS_MODEL_VALID => out[0] = 1,
            n::IS_PED_IN_ANY_VEHICLE | n::IS_MODEL_A_PED | n::IS_MODEL_A_VEHICLE | n::GET_ENTITY_ATTACHED_TO => {}
            n::HAS_MODEL_LOADED => out[0] = u64::from(t.loaded.contains(&a[0])),
            n::REQUEST_MODEL => {
                t.pinned.insert(a[0]);
                if !t.loaded.contains(&a[0]) && t.queued.insert(a[0]) { t.queue.push_back((a[0], clock::now())); }
            }
            n::SET_MODEL_AS_NO_LONGER_NEEDED => {
                t.pinned.remove(&a[0]);
                if t.of_model.get(&a[0]).is_none_or(Vec::is_empty) { t.loaded.remove(&a[0]); }
                if t.queued.remove(&a[0]) { t.queue.retain(|q| q.0 != a[0]); }
            }
            n::GET_MODEL_DIMENSIONS => {
                for (k, (lo, hi)) in [(-64.0f32, 64.0f32), (-64.0, 64.0), (-15.0, 15.0)].into_iter().enumerate() {
                    // SAFETY: the caller's two arrays of 8 floats.
                    unsafe {
                        (a[1] as *mut f32).add(k).write(lo);
                        (a[2] as *mut f32).add(k).write(hi);
                    }
                }
            }
            n::CREATE_OBJECT => {
                // Of a model that isn't loaded the title makes nothing; past its last side record it stops.
                if !t.loaded.contains(&a[0]) || t.costs.records_used as usize + t.objects.len() >= 1850 {
                    t.unknown.insert(hash);
                    return true;
                }
                let id = t.next;
                t.next += 1;
                t.objects.insert(id, Object { model: a[0], pos: read_vector(&a[1..]), belongs: true, visible: true,
                    coming: t.costs.create_frames, going: None });
                t.of_model.entry(a[0]).or_default().push(id);
            }
            n::GET_CLOSEST_OBJECT_OF_TYPE => {
                let (at, radius, model) = (read_vector(a), f32::from_bits(a[2] as u32), a[3]);
                let best = t.of_model.get(&model).into_iter().flatten()
                    .filter_map(|&id| t.there(id).map(|o| (dist(o.pos, v3(at)), id)))
                    .filter(|&(d, _)| d <= radius)
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                if let Some((_, id)) = best { out[..2].copy_from_slice(&[id, 7]); }
            }
            n::DOES_ENTITY_EXIST => out[0] = u64::from(t.there(a[0]).is_some()),
            n::GET_ENTITY_MODEL => { let Some(o) = t.there(a[0]) else { return false }; out[0] = o.model; }
            n::GET_ENTITY_TYPE => { if t.there(a[0]).is_none() { return false; } out[0] = 3; }
            n::IS_ENTITY_A_MISSION_ENTITY | n::DOES_ENTITY_BELONG_TO_THIS_SCRIPT => {
                let Some(o) = t.there(a[0]) else { return false };
                out[0] = u64::from(o.belongs);
            }
            n::SET_ENTITY_AS_MISSION_ENTITY => { let Some(o) = t.objects.get_mut(&a[0]) else { return false }; o.belongs = true; }
            n::SET_ENTITY_VISIBLE => { let Some(o) = t.objects.get_mut(&a[0]) else { return false }; o.visible = a[2] as u8 != 0; }
            n::SET_ENTITY_COORDS_NO_OFFSET => { let Some(o) = t.objects.get_mut(&a[0]) else { return false }; o.pos = read_vector(&a[2..]); }
            n::SET_OBJECT_AS_NO_LONGER_NEEDED | n::DELETE_OBJECT => {
                // SAFETY: the caller's id, passed by its address.
                let id = unsafe { (a[0] as *mut Guid).replace(Guid::NONE) }.low;
                let frames = t.costs.delete_frames;
                let Some(o) = t.objects.get_mut(&id) else { return true };
                if hash == n::DELETE_OBJECT { o.going.get_or_insert(frames); } else { o.belongs = false; }
            }
            n::SET_ENTITY_ROTATION | n::FREEZE_ENTITY_POSITION | n::SET_ENTITY_COLLISION => {}
            _ => { t.unknown.insert(hash); return false; }
        }
        true
    })
}

fn sim_prepare(model: u64, solid: bool, _install: bool) -> SolidStatus {
    if title(|t| t.fitted.insert(model)) {
        let costs = title(|t| t.costs);
        clock::pass(costs.fit + if solid { costs.collision } else { Duration::ZERO });
    }
    SolidStatus::Ready
}

fn sim_key_pending(model: u64) -> bool {
    title(|t| !t.keys.contains(&model))
}

macro_rules! unused {
    ($($name:ident($($ty:ty),*) -> $result:ty;)*) => { $(
        extern "C" fn $name($(_: $ty),*) -> $result { unreachable!("not asked of the stand-in title") }
    )* };
}
unused! {
    register(TickFn, *mut c_void) -> ();
    key(u32) -> bool;
    ticks() -> u64;
    command(*const c_char, CommandFn, *mut c_void) -> ();
    reply(*const c_char) -> ();
    panel(u32, u16, *const RawRow, u32) -> bool;
    hide_panel(u32) -> ();
    notify(*const c_char, u32) -> ();
    toggle(bool) -> ();
    pad(*mut RawPad) -> bool;
    data() -> *const c_char;
    seconds() -> f64;
    script(ScriptStartFn, *mut c_void) -> ();
    typed(*mut u32, u32) -> u32;
}
extern "C" fn native(_: u64) -> bool { true }
extern "C" fn log(_: *const c_char, text: *const c_char) {
    if std::env::var_os("SIXM_STREAM_LOG").is_some() && !text.is_null() {
        // SAFETY: a string of the caller's.
        println!("    {}", unsafe { std::ffi::CStr::from_ptr(text) }.to_string_lossy());
    }
}
static API: Api = Api {
    size: std::mem::size_of::<Api>() as u32, version: VERSION, log, on_tick: register, invoke,
    key_pressed: key, key_down: key, native_exists: native, tick_count: ticks, on_command: command, reply,
    show_panel: panel, hide_panel, notify, capture_input: toggle, pad, pad_pressed: key, data_dir: data,
    on_unload: register, seconds, on_script_start: script, bare_content: toggle, want_text: toggle, typed,
};

// --- The map ---

/// One resource of a map: its placements, its own models and what running it costs.
struct Resource {
    name: String,
    /// `None`: it runs wherever the player is.
    area: Option<Area>,
    cost: Cost,
    texts: Vec<String>,
}

fn key_of(name: &str) -> u64 {
    // FNV-1a: a key of its own for each name.
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |h: u64, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)) | 1
}

fn strings_after(text: &str, key: &str) -> Vec<String> {
    let Some(at) = text.lines().position(|l| l.trim_start().strip_prefix(key).is_some_and(|r| r.trim_start().starts_with('='))) else {
        return Vec::new();
    };
    let rest = text.lines().skip(at).collect::<Vec<_>>().join("\n");
    let Some(list) = rest.split_once('[').and_then(|(_, r)| r.split_once(']')) else { return Vec::new() };
    list.0.split('"').skip(1).step_by(2).map(str::to_owned).collect()
}

/// The imported map in `dir` (its resource folders), `tile` x `tile` times side by side.
fn read_map(dir: &std::path::Path, tile: usize) -> Vec<Resource> {
    let mut dirs: Vec<_> = std::fs::read_dir(dir).expect("the map's folder").flatten().map(|d| d.path())
        .filter(|d| d.join("resource.toml").is_file()).collect();
    dirs.sort();
    let mut parsed: Vec<(String, bool, Cost, Vec<serde_json::Value>)> = Vec::new();
    for d in dirs {
        let toml = std::fs::read_to_string(d.join("resource.toml")).unwrap();
        let maps = strings_after(&toml, "maps");
        if maps.is_empty() { continue; }
        let models = strings_after(&toml, "models");
        let bytes = models.iter().map(|m| std::fs::metadata(d.join(m)).map_or(0, |x| x.len())).sum();
        let pictures = walk_pngs(&d.join("models"));
        parsed.push((d.file_name().unwrap().to_string_lossy().into_owned(), toml.lines().any(|l| l.replace(' ', "") == "area=true"),
            Cost { keys: models.len() as u64, bytes, pictures },
            maps.iter().map(|m| serde_json::from_str(&std::fs::read_to_string(d.join(m)).unwrap()).unwrap()).collect()));
    }
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for o in parsed.iter().flat_map(|r| &r.3).flat_map(|m| m["objects"].as_array().into_iter().flatten()) {
        for k in 0..2 {
            let v = o["pos"][k].as_f64().unwrap();
            (lo[k], hi[k]) = (lo[k].min(v), hi[k].max(v));
        }
    }
    // Whole near cells on: the copies meet as two parts of one map do.
    let pitch: [f64; 2] = std::array::from_fn(|k| ((hi[k] - lo[k]) / 128.0).ceil() * 128.0);
    let mut out = Vec::new();
    for (tx, ty) in (0..tile).flat_map(|x| (0..tile).map(move |y| (x, y))) {
        let by = [tx as f64 * pitch[0], ty as f64 * pitch[1], 0.0];
        let tag = if tile == 1 { String::new() } else { format!("@{tx}_{ty}") };
        // Rounded alike for a place and for what names it.
        let shift = |v: &mut serde_json::Value| for k in 0..3 {
            v[k] = serde_json::json!(((v[k].as_f64().unwrap() + by[k]) * 1000.0).round() / 1000.0);
        };
        for (name, area, cost, maps) in &parsed {
            let texts: Vec<String> = maps.iter().map(|m| {
                let mut m = m.clone();
                for kind in ["objects", "lights", "hide"] {
                    for o in m.get_mut(kind).and_then(|v| v.as_array_mut()).into_iter().flatten() {
                        shift(&mut o["pos"]);
                        if let Some(model) = o.get("model").and_then(|v| v.as_str()).filter(|v| !v.starts_with("0x")).map(str::to_owned) {
                            o["model"] = serde_json::json!(format!("0x{:016x}", key_of(&format!("{model}{tag}"))));
                        }
                        for q in o.get_mut("lod_of").and_then(|v| v.as_array_mut()).into_iter().flatten() { shift(q); }
                    }
                }
                m.to_string()
            }).collect();
            let area = if *area { sixm_script::content::area_of(texts.iter().map(String::as_str)) } else { None };
            out.push(Resource { name: format!("{name}{tag}"), area, cost: *cost, texts });
        }
    }
    out
}

fn walk_pngs(dir: &std::path::Path) -> u64 {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| {
        let path = f.path();
        if path.is_dir() { walk_pngs(&path) } else { u64::from(path.extension().is_some_and(|e| e == "png")) }
    }).sum()
}

/// A dense city of `cells` x `cells` near squares of 128 m, `per_cell` models each, a far version of
/// each square (in `fars` pieces) shown to `far` m, and a skyline over each 3 x 3 of them: what a test needs no files for.
fn made_city(cells: usize, per_cell: usize, fars: usize, far: f32) -> Vec<Resource> {
    let mut parts: BTreeMap<(&str, usize, usize), Vec<serde_json::Value>> = BTreeMap::new();
    for (x, y) in (0..cells).flat_map(|x| (0..cells).map(move |y| (x, y))) {
        let c = [20_000.0 + x as f64 * 128.0 + 64.0, y as f64 * 128.0 + 64.0, 10.0];
        let at: Vec<[f64; 3]> = (0..per_cell).map(|k| [c[0], c[1], c[2] + k as f64]).collect();
        for (k, p) in at.iter().enumerate() {
            parts.entry(("n", x / 4, y / 4)).or_default().push(serde_json::json!({ "model": format!("0x{:016x}", key_of(&format!("n{x}_{y}_{k}"))),
                "pos": p, "rotation": [0, 0, 0], "solid": true, "frozen": true, "distance": 195 }));
        }
        for f in 0..fars {
            let of: Vec<_> = at.iter().skip(f).step_by(fars).collect();
            parts.entry(if fars == 1 { ("f", x / 8, y / 8) } else { ("f", x / 4, y / 4) }).or_default().push(serde_json::json!({ "model": format!("0x{:016x}", key_of(&format!("f{x}_{y}_{f}"))),
                "pos": [c[0], c[1], c[2] - 1.0 - f as f64], "rotation": [0, 0, 0], "solid": false, "frozen": true, "lod_distance": far, "lod_of": of }));
        }
    }
    for (x, y) in (0..cells.div_ceil(3)).flat_map(|x| (0..cells.div_ceil(3)).map(move |y| (x, y))) {
        let of: Vec<_> = (0..9).map(|k| (x * 3 + k / 3, y * 3 + k % 3)).filter(|c| c.0 < cells && c.1 < cells)
            .flat_map(|c| (0..fars).map(move |f| serde_json::json!([20_000.0 + c.0 as f64 * 128.0 + 64.0, c.1 as f64 * 128.0 + 64.0, 9.0 - f as f64]))).collect();
        parts.entry(("sky", 0, 0)).or_default().push(serde_json::json!({ "model": format!("0x{:016x}", key_of(&format!("s{x}_{y}"))),
            "pos": [20_000.0 + x as f64 * 384.0 + 192.0, y as f64 * 384.0 + 192.0, 0.0], "rotation": [0, 0, 0], "solid": false,
            "frozen": true, "lod_distance": 6000, "lod_of": of }));
    }
    parts.into_iter().map(|((kind, x, y), rows)| {
        let text = serde_json::json!({ "version": 1, "objects": rows }).to_string();
        Resource { name: format!("sim_{kind}{x}_{y}"), area: sixm_script::content::area_of([text.as_str()]).filter(|_| kind != "sky"),
            cost: Cost { keys: rows.len() as u64, bytes: rows.len() as u64 * 300_000 / fars as u64, pictures: 4 }, texts: vec![text] }
    }).collect()
}

/// Every placement of the map, running or not, and which far ones stand for which.
struct Whole {
    at: Vec<[f32; 3]>,
    /// The resource each is of, its model, and how far it is shown.
    owner: Vec<String>,
    model: Vec<u64>,
    to: Vec<f32>,
    solid: Vec<bool>,
    /// (its place, its model) -> its number.
    number: HashMap<([u32; 3], u64), u32>,
    /// What a far one stands for (`None`: a near one).
    of: Vec<Option<Vec<u32>>>,
    /// Whether a far one stands for it, through any number of others: it is to be seen from anywhere.
    /// One without (a bench, a collision tile) only from its own distance.
    stood: Vec<bool>,
}

impl Whole {
    fn new(map: &[Resource]) -> Self {
        let (mut rows, mut owner): (Placements, Vec<String>) = Default::default();
        for r in map {
            rows.extend(r.texts.iter().filter_map(|t| parse_far(t)).flat_map(|(rows, _)| rows));
            owner.resize(rows.len(), r.name.clone());
        }
        assert!(!rows.is_empty(), "no placement a game takes");
        let mut by_pos: HashMap<[u32; 3], Vec<u32>> = HashMap::new();
        for (i, (s, _)) in rows.iter().enumerate() { by_pos.entry(s.pos.map(f32::to_bits)).or_default().push(i as u32); }
        let of: Vec<Option<Vec<u32>>> = rows.iter().map(|(_, of)| of.as_ref().map(|of| of.iter()
            .filter_map(|p| by_pos.get(&p.map(f32::to_bits))).flatten().copied().collect())).collect();
        let mut stood = vec![false; rows.len()];
        for &j in of.iter().flatten().flatten() { stood[j as usize] = true; }
        Self {
            stood,
            owner,
            model: rows.iter().map(|(s, _)| s.model).collect(),
            to: rows.iter().map(|(s, of)| if of.is_some() { s.distance } else { s.distance.min(RELEASED_REACH) }).collect(),
            at: rows.iter().map(|(s, _)| s.pos).collect(),
            solid: rows.iter().map(|(s, _)| s.solid).collect(),
            number: rows.iter().enumerate().map(|(i, (s, _))| ((s.pos.map(f32::to_bits), s.model), i as u32)).collect(),
            of,
        }
    }

    /// Whether placement `i` is drawn without help from above: itself, or all it stands for. One
    /// past its own distance may go at any moment, so what stands for it is right to be there.
    fn drawn(&self, own: &[bool], me: [f32; 3], i: u32, deep: u8) -> bool {
        own[i as usize] && dist(self.at[i as usize], v3(me)) <= self.to[i as usize] || deep != 0 && self.of[i as usize].as_ref()
            .is_some_and(|of| !of.is_empty() && of.iter().all(|&j| self.drawn(own, me, j, deep - 1)))
    }

    /// Far ones within `within` of `me` that are drawn over all they stand for.
    fn doubled(&self, own: &[bool], me: [f32; 3], within: f32) -> Vec<u32> {
        (0..self.at.len() as u32).filter(|&i| own[i as usize] && dist(self.at[i as usize], v3(me)) < within
            && self.of[i as usize].as_ref().is_some_and(|of| !of.is_empty() && of.iter().all(|&j| self.drawn(own, me, j, 4)))).collect()
    }

    /// Which placements stand in the game themselves, and which do or are stood for.
    fn seen(&self, p: &Placer) -> (Vec<bool>, Vec<bool>) {
        let mut own = vec![false; self.at.len()];
        title(|t| for e in &p.entries {
            if e.state.guid().and_then(|g| t.there(g.low)).is_some_and(|o| o.visible)
                && let Some(&i) = self.number.get(&(e.spec.pos.map(f32::to_bits), e.spec.model)) { own[i as usize] = true; }
        });
        let mut any = own.clone();
        let mut todo: Vec<u32> = (0..self.at.len() as u32).filter(|&i| own[i as usize] && self.of[i as usize].is_some()).collect();
        let mut done = vec![false; self.at.len()];
        while let Some(i) = todo.pop() {
            if std::mem::replace(&mut done[i as usize], true) { continue; }
            for &j in self.of[i as usize].iter().flatten() {
                any[j as usize] = true;
                todo.push(j);
            }
        }
        (own, any)
    }
}

// --- What comes before the placer ---

enum Way { Coming(Instant), Running { planned: Option<Instant>, served: bool } }

/// The map's resources on their way in and out, as `resources.rs` and the model stages do it.
struct Feed<'a> {
    map: BTreeMap<&'a str, &'a Resource>,
    areas: BTreeMap<String, (Area, Cost)>,
    chosen: BTreeSet<String>,
    asks: Asks,
    chosen_at: Option<Instant>,
    way: BTreeMap<String, Way>,
    line_free: Instant,
    plan_free: [Instant; READERS],
    to_read: VecDeque<String>,
    /// A staging asked for: first and last.
    asked: Option<(Instant, Instant)>,
    staging: Option<(Instant, Vec<(u8, f32, u64, String)>)>,
    waiting: VecDeque<(u8, u64, String)>,
    staged: BTreeSet<String>,
    leaving: VecDeque<String>,
    /// Stopped ones whose keys are still to be given back, and since when.
    old: VecDeque<(Instant, String)>,
    giving: VecDeque<u64>,
    gave: Option<Instant>,
    left_out: usize,
    /// Keys on their way back at the last choice, and whether parts wait for them.
    returning: u64,
    needed: bool,
}

impl<'a> Feed<'a> {
    fn new(map: &'a [Resource], now: Instant, costs: &Costs) -> Self {
        let mut s = Self { map: map.iter().map(|r| (r.name.as_str(), r)).collect(),
            areas: map.iter().filter_map(|r| Some((r.name.clone(), (r.area?, r.cost)))).collect(),
            chosen: BTreeSet::new(), asks: Asks::default(), chosen_at: None, way: BTreeMap::new(), line_free: now, plan_free: [now; READERS], to_read: VecDeque::new(), giving: VecDeque::new(), gave: None,
            asked: None, staging: None, waiting: VecDeque::new(), staged: BTreeSet::new(), leaving: VecDeque::new(), old: VecDeque::new(), left_out: 0, returning: 0, needed: false };
        // Those of no area are asked for at the join.
        for r in map.iter().filter(|r| r.area.is_none()) { s.fetch(&r.name, now, costs); }
        s
    }

    /// Whose the registered keys are: of no area, of far areas, of near ones within 200 m of the way's
    /// rank, of the others, in their grace, and waiting to go back.
    fn holders(&self) -> [usize; 6] {
        let mut n = [0; 6];
        for name in self.staged.iter().filter(|n| self.way.contains_key(*n)) {
            let k = match self.map[name.as_str()].area {
                None => 0,
                Some(a) if a.reach >= sixm_script::content::AREA_REACH_MOST => 1,
                Some(_) if area_reach::distance_of(name) <= 200.0 => 2,
                Some(_) => 3,
            };
            n[k] += self.map[name.as_str()].cost.keys as usize;
        }
        n[4] = self.old.iter().filter(|o| !self.way.contains_key(&o.1)).map(|o| self.map[o.1.as_str()].cost.keys as usize).sum();
        n[5] = self.giving.len();
        n
    }

    fn fetch(&mut self, name: &str, now: Instant, costs: &Costs) {
        let took = Duration::from_secs_f32(self.map[name].cost.bytes as f32 / costs.bytes_a_second);
        self.line_free = self.line_free.max(now) + took;
        self.way.insert(name.to_owned(), Way::Coming(self.line_free));
    }

    fn keys_of(&self, name: &str) -> HashSet<(u64, bool)> {
        self.map[name].texts.iter().filter_map(|t| parse_far(t)).flat_map(|(rows, _)| rows).map(|(s, _)| (s.model, s.solid)).collect()
    }

    /// As `Runtime::reach_areas`.
    fn choose(&mut self, m: &Mod, now: Instant, costs: &Costs, ground: [f32; 2]) {
        let (way, every) = area_reach::way(world::player_motion(m).map_or([0.0; 2], |v| [v.x, v.y]));
        if self.chosen_at.is_some_and(|t| now.saturating_duration_since(t) < every) { return; }
        self.chosen_at = Some(now);
        crate::own_models::hurry(way != [0.0; 2]);
        area_reach::note_distances(self.areas.iter().map(|(n, (a, _))| (n, a)), ground, way);
        self.sort_waiting();
        let registered = title(|t| t.keys.len() as u64);
        let held = self.chosen.iter().filter(|n| matches!(self.way.get(*n), Some(Way::Running { .. })))
            .fold(Cost::default(), |h, n| h.plus(self.areas[n].1));
        // As `area_budget_of`: what is free, the running ones' own counted back in, less a margin.
        let keys = (costs.keys.saturating_sub(registered) + held.keys.min(registered)).saturating_sub((costs.keys / 16).max(64));
        let returning = registered.saturating_sub(held.keys);
        let budget = Budget { keys: Some(keys), bytes: Some(costs.bytes), pictures: None, returning };
        let choice = area_reach::choose(&self.areas, &self.chosen, Some(ground), way, budget);
        self.returning = returning;
        self.needed = returning != 0 && (choice.short.is_some_and(|(l, _)| l == area_reach::Limit::Keys)
            || budget.short_of_keys(choice.chosen.iter().map(|n| &self.areas[n].1)));
        self.left_out = choice.short.map_or(0, |(_, n)| n);
        for n in self.chosen.difference(&choice.chosen) {
            if matches!(self.way.get(n), Some(Way::Running { .. })) { self.leaving.push_back(n.clone()); } else { self.way.remove(n); }
        }
        self.chosen = choice.chosen;
        let mut missing: Vec<(f32, String)> = self.chosen.iter().filter(|n| !self.way.contains_key(*n))
            .map(|n| (area_reach::rank(&self.areas[n].0, ground, way), n.clone())).collect();
        missing.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let missing: Vec<String> = missing.into_iter().map(|m| m.1).collect();
        let reading = self.way.values().filter(|w| matches!(w, Way::Coming(at) if *at > now)).count();
        for n in self.asks.due(&missing, reading, now) { self.fetch(&n, now, costs); }
    }

    fn step(&mut self, m: &Mod, p: &mut Placer, now: Instant) {
        let (costs, at) = title(|t| (t.costs, t.at));
        self.choose(m, now, &costs, [at[0], at[1]]);
        // As `Runtime::disk_done`: two stopped a tick, one started.
        for _ in 0..2 {
            let Some(n) = self.leaving.pop_front() else { break };
            if self.chosen.contains(&n) { continue; }
            self.way.remove(&n);
            retire(p, &n);
            self.staged.remove(&n);
            self.old.push_back((now, n));
        }
        let ready: VecDeque<String> = self.way.iter().filter(|(_, w)| matches!(w, Way::Coming(t) if *t <= now)).map(|(n, _)| n.clone()).collect();
        if let Some(n) = area_reach::nearest(&ready, |n| n).map(|at| ready[at].clone()) {
            self.asks.came(&n, now);
            let r = self.map[n.as_str()];
            let (mut specs, mut hides) = (Vec::new(), Vec::new());
            for t in &r.texts {
                let (s, h) = parse_far(t).unwrap_or_else(|| panic!("{n}: a map file this game doesn't take"));
                specs.extend(s);
                hides.extend(h);
            }
            load_into(m, p, &n, specs, hides);
            self.way.insert(n.clone(), Way::Running { planned: None, served: false });
            self.to_read.push_back(n);
        }
        // A free reader takes the part the player comes to first (own_models' `next_job`).
        for r in 0..READERS {
            if self.plan_free[r] > now { continue; }
            let Some(at) = area_reach::nearest(&self.to_read, |n| n) else { break };
            let n = self.to_read.remove(at).unwrap_or_default();
            if let Some(Way::Running { planned, .. }) = self.way.get_mut(&n) {
                self.plan_free[r] = now + Duration::from_secs_f32(self.map[n.as_str()].cost.bytes as f32 / costs.plan_a_second);
                *planned = Some(self.plan_free[r]);
            }
        }
        self.keys(now, &costs);
    }

    /// What placement `i` of the map, not in the game, waits for.
    fn why(&self, p: &Placer, whole: &Whole, i: usize, now: Instant) -> &'static str {
        let (name, model) = (&whole.owner[i], whole.model[i]);
        match self.way.get(name) {
            None => return if self.chosen.contains(name) { "1 its files not asked for" } else { "0 its area not chosen" },
            Some(Way::Coming(at)) => return if *at > now { "2 its files on the way" } else { "3 its area's start" },
            Some(Way::Running { planned: None, .. }) => return "4 a reader",
            Some(Way::Running { planned: Some(at), .. }) if *at > now => return "5 being read",
            _ => {}
        }
        if !self.staged.contains(name) { return "6 the staging before it"; }
        if sim_key_pending(model) { return "7 its key"; }
        let loaded = title(|t| if t.loaded.contains(&model) { 2 } else { usize::from(t.queued.contains(&model)) });
        let state = p.entries.iter().find(|e| e.spec.model == model && e.spec.pos == whole.at[i]).map(|e| e.state);
        match (state, loaded) {
            (None, _) => "8 no such entry",
            (Some(State::Refused | State::Lost), _) => "9 refused or lost",
            (Some(State::Wait(_)), _) => "a its pause",
            (Some(State::Asked(_)), _) => "b its object",
            (Some(State::Shown { .. } | State::Released { .. }), _) => "f taken by the title, not seen yet",
            (_, 0) => "c nobody asked for its model",
            (_, 1) => "d the title's loading",
            _ => "e its turn to be made",
        }
    }

    /// As `key_stage::reorder`: what waited already too, from where the player is now.
    fn sort_waiting(&mut self) {
        self.waiting.make_contiguous().sort_by_cached_key(|k| crate::own_models::key_turn(k.0, area_reach::distance_of(&k.2)));
    }

    /// As `own_models`: models read by the worker, staged once arrivals pause, their keys made a few a frame.
    fn keys(&mut self, now: Instant, costs: &Costs) {
        for w in self.way.values_mut() {
            if let Way::Running { planned, served } = w && !*served && planned.is_some_and(|t| t <= now) {
                *served = true;
                self.asked = Some((self.asked.map_or(now, |a| a.0), now));
            }
        }
        if self.staging.is_none() && self.asked.is_some_and(|(first, last)| crate::own_models::staging_due(first, last, now, true)) {
            self.asked = None;
            let new: Vec<String> = self.way.iter().filter(|(n, w)| matches!(w, Way::Running { served: true, .. }) && !self.staged.contains(*n))
                .map(|(n, _)| n.clone()).collect();
            let mut keys = Vec::new();
            for n in new {
                keys.extend(self.keys_of(&n).into_iter().map(|(key, solid)| (if solid { 0u8 } else { 2 }, area_reach::distance_of(&n), key, n.clone())));
                self.staged.insert(n);
            }
            keys.sort_by_cached_key(|k| (crate::own_models::key_turn(k.0, k.1), k.2));
            self.staging = Some((now + costs.stage_least + costs.stage_a_key * keys.len() as u32, keys));
        }
        if let Some((_, keys)) = self.staging.take_if(|(done, _)| *done <= now) {
            self.waiting.extend(keys.into_iter().map(|k| (k.0, k.2, k.3)));
            self.sort_waiting();
        }
        let grace = if self.needed { KEY_GRACE_NEEDED } else { KEY_GRACE };
        while self.old.front().is_some_and(|o| o.0 + grace <= now) {
            let Some((_, n)) = self.old.pop_front() else { break };
            if self.way.contains_key(&n) { continue; }
            let keys = self.keys_of(&n);
            self.giving.extend(keys.into_iter().map(|k| k.0));
        }
        let behind = self.needed || self.giving.len() >= BEHIND;
        let (every, most) = if behind { (GIVE_EVERY_BEHIND, costs.give_behind) } else { (GIVE_EVERY, GIVE_A_PASS) };
        if self.gave.is_none_or(|t| now.saturating_duration_since(t) >= every) {
            self.gave = Some(now);
            let wanted: HashSet<u64> = if self.giving.is_empty() { HashSet::new() } else {
                self.way.keys().flat_map(|n| self.keys_of(n)).map(|k| k.0).collect()
            };
            for _ in 0..most {
                let Some(key) = self.giving.pop_front() else { break };
                if wanted.contains(&key) { continue; }
                title(|t| if t.of_model.get(&key).is_none_or(Vec::is_empty) { t.keys.remove(&key); t.fitted.remove(&key); t.loaded.remove(&key); });
            }
        }
        let begun = clock::now();
        while clock::since(begun) < Duration::from_millis(2) {
            // As `own_models::waits_for_slots`.
            if self.waiting.front().is_some_and(|(_, key, owner)| title(|t| !t.keys.contains(key)
                && crate::own_models::slots_short(self.returning, Some(costs.keys.saturating_sub(t.keys.len() as u64)), area_reach::distance_of(owner)))) { break; }
            let Some((_, key, owner)) = self.waiting.pop_front() else { break };
            if self.way.contains_key(&owner) && title(|t| t.keys.insert(key)) { clock::pass(costs.key); }
        }
    }
}

// --- The run ---

/// How far a placement was when something happened to it: within 200 m, 600 m, 1500 m, 5000 m
/// (far placements are seen from 6000 m at most, and their own middles lie up to 800 m off).
const BANDS: [f32; 4] = [200.0, 600.0, 1500.0, 5000.0];

/// Nothing is to be drawn first nearer than this (m), coarser version or not: the live check's number.
const FIRST: f32 = 150.0;

#[derive(Default, Clone, Copy, Debug)]
struct Second {
    at: [f32; 3],
    speed: f32,
    /// The most placements within each band at once with nothing there for them, and how many there are.
    holes: [usize; 4],
    of: [usize; 4],
    nearest_hole: Option<f32>,
    /// Placements that came to an empty place, by band, and the nearest.
    pops: [usize; 4],
    nearest_pop: Option<f32>,
    /// Near ones that came nearer than [`FIRST`] of the way and were first drawn after it, and the nearest.
    first: usize,
    nearest_first: Option<f32>,
    /// Near ones still not in at 120 m (their far version, or nothing, stands there).
    coarse: usize,
    /// Solid ones missing under and around the player (within 90 m).
    ground: usize,
    rows: usize,
    records: usize,
    keys: usize,
    queue: usize,
    areas: usize,
    left_out: usize,
    /// Who holds the keys at its end ([`Feed::holders`]).
    holders: [usize; 6],
    /// The longest a far one within 600 m was drawn over all it stands for, each within its distance.
    doubled: Duration,
    longest: Duration,
}

struct Report {
    seconds: Vec<Second>,
    /// What each solid missing within 90 m was waiting for, counted at every look.
    why: BTreeMap<&'static str, usize>,
    /// What each near one not drawn yet was waiting for as it came under [`FIRST`].
    late: BTreeMap<&'static str, usize>,
    /// Models the title loaded, and how many different ones.
    loads: (usize, usize),
}

impl Report {
    fn sum(&self, f: impl Fn(&Second) -> usize) -> usize { self.seconds.iter().map(f).sum() }
    fn most(&self, f: impl Fn(&Second) -> usize) -> usize { self.seconds.iter().map(f).max().unwrap_or(0) }
    /// Seconds in which `f` wasn't 0.
    fn with(&self, f: impl Fn(&Second) -> usize) -> usize { self.seconds.iter().filter(|s| f(s) != 0).count() }

    fn table(&self) -> String {
        let mut s = String::from("second\tx\ty\tz\tm/s\tholes<200\t<600\t<1500\tall\tof<200\t<600\t<1500\tall\tnearest-hole\tpops<200\t<600\t<1500\tall\tnearest-pop\tfirst<150\tnearest\tcoarse<120\tground\trows\trecords\tkeys\tqueue\tareas\tleft-out\tlongest-ms\tkeys:always\tfar\tnear200\tnear-on\tgrace\tgiving\n");
        let m = |d: Option<f32>| d.map_or("-".into(), |d| format!("{d:.0}"));
        let four = |a: &[usize; 4]| a.map(|n| n.to_string()).join("\t");
        for (i, x) in self.seconds.iter().enumerate() {
            s += &format!("{i}\t{:.0}\t{:.0}\t{:.0}\t{:.0}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.1}\t{}\n", x.at[0], x.at[1], x.at[2], x.speed,
                four(&x.holes), four(&x.of), m(x.nearest_hole), four(&x.pops), m(x.nearest_pop), x.first, m(x.nearest_first), x.coarse, x.ground, x.rows, x.records,
                x.keys, x.queue, x.areas, x.left_out, x.longest.as_secs_f64() * 1000.0,
                x.holders.map(|n| n.to_string()).join("\t"));
        }
        s
    }

    fn summary(&self) -> String {
        let near = |f: fn(&Second) -> Option<f32>| self.seconds.iter().filter_map(f).min_by(f32::total_cmp).map_or("-".into(), |d| format!("{d:.0} m"));
        let band = |f: &dyn Fn(usize) -> String| (0..4).map(f).collect::<Vec<_>>().join("/");
        format!("{} s\n  holes (within 200/600/1500/5000 m): in {} seconds, {} % missing, nearest {}\n  \
            pops: {}, nearest {}\n  first drawn under 150 m: {} in {} s, nearest {}\n  near still coarse at 120 m: {} s (most {}); solid missing within 90 m: {} s\n  \
            most: rows {} records {} keys {} model queue {} areas {} left out {}; longest tick {:.1} ms; drawn twice at most {:.1} s; {} loads of {} models",
            self.seconds.len(), band(&|k| self.with(|s| s.holes[k]).to_string()),
            band(&|k| format!("{:.1}", 100.0 * self.sum(|s| s.holes[k]) as f64 / self.sum(|s| s.of[k]).max(1) as f64)), near(|s| s.nearest_hole),
            band(&|k| self.sum(|s| s.pops[k]).to_string()), near(|s| s.nearest_pop),
            self.sum(|s| s.first), self.with(|s| s.first), near(|s| s.nearest_first),
            self.with(|s| s.coarse), self.most(|s| s.coarse), self.with(|s| s.ground),
            self.most(|s| s.rows), self.most(|s| s.records), self.most(|s| s.keys), self.most(|s| s.queue), self.most(|s| s.areas), self.most(|s| s.left_out),
            self.seconds.iter().map(|s| s.longest).max().unwrap_or_default().as_secs_f64() * 1000.0,
            self.seconds.iter().map(|s| s.doubled).max().unwrap_or_default().as_secs_f64(), self.loads.0, self.loads.1)
            + if self.sum(|s| s.first) == 0 { "\n  PASS: nothing first drawn under 150 m" } else { "\n  FAIL: things first drawn under 150 m" }
            + &[("solid missing within 90 m", &self.why), ("not drawn at 150 m", &self.late)].into_iter().filter(|(_, why)| !why.is_empty())
                .map(|(what, why)| {
                    let all: usize = why.values().sum();
                    format!("\n  {what}, waiting for: {} ({all})", why.iter()
                        .map(|(w, n)| format!("{} {:.0} %", &w[2..], 100.0 * *n as f64 / all as f64)).collect::<Vec<_>>().join(", "))
                }).collect::<String>()
    }
}

/// Stands at the path's start for `settle`, then goes along it at `speed` m/s to its end.
fn run(map: &[Resource], path: &[[f32; 3]], speed: f32, settle: Duration, costs: Costs) -> Report {
    let m = Mod::new(&API, "stream-sim").unwrap();
    let start = Instant::now();
    clock::set(Some(start));
    TITLE.set(Some(Title::new(costs)));
    TEST_PREPARE.set(Some(sim_prepare));
    TEST_KEY_PENDING.set(Some(sim_key_pending));
    let whole = Whole::new(map);
    let mut p = Placer { release_mode: Some(true), ..Placer::default() };
    let mut feed = Feed::new(map, start, &costs);
    let (mut now, mut leg, mut along, mut frame) = (start, 0usize, 0.0f32, 0u64);
    let mut out = Report { seconds: Vec::new(), why: BTreeMap::new(), late: BTreeMap::new(), loads: (0, 0) };
    let mut why: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut second = Second::default();
    let mut before: Option<Vec<bool>> = None;
    // Those within FIRST and not drawn since they came there; what was near at the start isn't late.
    let mut awaited: Option<BTreeSet<usize>> = None;
    let mut shown: BTreeSet<usize> = BTreeSet::new();
    let mut double_since: HashMap<u32, Instant> = HashMap::new();
    title(|t| t.at = path[0]);
    let length = |k: usize| dist(path[k], v3(path[k + 1])).max(0.01);
    loop {
        let moving = now.saturating_duration_since(start) >= settle;
        let dt = costs.frame.as_secs_f32();
        if moving {
            along += speed * dt;
            while leg + 1 < path.len() && along >= length(leg) { along -= length(leg); leg += 1; }
            if leg + 1 >= path.len() { break; }
            let (a, b, l) = (path[leg], path[leg + 1], length(leg));
            title(|t| {
                t.at = std::array::from_fn(|k| a[k] + (b[k] - a[k]) * along / l);
                t.velocity = std::array::from_fn(|k| (b[k] - a[k]) / l * speed);
            });
        }
        title(|t| t.frame(now, dt));
        crate::low_fps::set_model_prepare_frame(frame % 2 == 1);
        crate::low_fps::begin();
        // As in the game: every other frame prepares models, the rest place.
        crate::low_fps::set_model_prepare_frame(frame % 2 == 1);
        feed.step(&m, &mut p, now);
        tick_placer(&m, &mut p, now, &[]);
        let took = clock::since(now);
        second.longest = second.longest.max(took);
        frame += 1;
        // Up to 4 ms of ours fits in a frame of the game; the rest makes it longer.
        now += costs.frame + took.saturating_sub(Duration::from_millis(4));
        clock::set(Some(now));
        if !moving || frame % 6 != 0 { continue; }
        let at = title(|t| t.at);
        let (own, any) = whole.seen(&p);
        let (mut holes, mut of, mut coarse, mut ground) = ([0; 4], [0; 4], 0, 0);
        let nearer = |x: Option<f32>, d: f32| Some(x.map_or(d, |x| x.min(d)));
        let had = awaited.take();
        let mut wait = BTreeSet::new();
        for i in (0..whole.at.len()).filter(|&i| whole.of[i].is_none()) {
            let d = dist(whole.at[i], v3(at));
            if d < FIRST && !own[i] && whole.stood[i] {
                wait.insert(i);
                if had.as_ref().is_some_and(|h| !h.contains(&i)) && !shown.contains(&i) {
                    let why = if whole.to[i] < FIRST { "0 it shows within less" } else { feed.why(&p, &whole, i, now) };
                    *out.late.entry(why).or_default() += 1;
                }
            }
            if own[i] { shown.insert(i); } else if d > 250.0 { shown.remove(&i); }
            if own[i] && had.as_ref().is_some_and(|h| h.contains(&i)) {
                second.first += 1;
                second.nearest_first = nearer(second.nearest_first, d);
            }
            if whole.solid[i] && !own[i] && d < 90.0 { *why.entry(feed.why(&p, &whole, i, now)).or_default() += 1; }
            coarse += usize::from(!own[i] && d < 120.0);
            ground += usize::from(whole.solid[i] && !own[i] && d < 90.0);
            // What no far one stands for has none because nothing of it is drawn (collision alone).
            if !whole.stood[i] { continue; }
            let Some(band) = BANDS.iter().position(|b| d <= *b) else { continue };
            let popped = any[i] && before.as_ref().is_some_and(|b| !b[i]);
            for k in band..4 {
                of[k] += 1;
                holes[k] += usize::from(!any[i]);
                second.pops[k] += usize::from(popped);
            }
            if !any[i] { second.nearest_hole = nearer(second.nearest_hole, d); }
            if popped { second.nearest_pop = nearer(second.nearest_pop, d); }
        }
        let twice = whole.doubled(&own, at, 600.0);
        double_since.retain(|i, _| twice.contains(i));
        for i in twice { double_since.entry(i).or_insert(now); }
        second.doubled = double_since.values().map(|&t| now.saturating_duration_since(t)).max().unwrap_or_default().max(second.doubled);
        before = Some(any);
        awaited = Some(wait);
        for k in 0..4 { (second.holes[k], second.of[k]) = (second.holes[k].max(holes[k]), second.of[k].max(of[k])); }
        (second.coarse, second.ground) = (second.coarse.max(coarse), second.ground.max(ground));
        title(|t| {
            second.rows = second.rows.max(t.objects.values().filter(|o| o.belongs).count());
            second.records = second.records.max(t.objects.len());
            (second.keys, second.queue) = (second.keys.max(t.keys.len()), second.queue.max(t.queue.len()));
        });
        (second.areas, second.left_out) = (second.areas.max(feed.way.len()), second.left_out.max(feed.left_out));
        if (now.saturating_duration_since(start) - settle).as_secs() as usize > out.seconds.len() {
            (second.at, second.speed, second.holders) = (at, speed, feed.holders());
            out.seconds.push(std::mem::take(&mut second));
        }
    }
    out.why = why;
    out.loads = title(|t| (t.loads, t.ever.len()));
    let unknown = title(|t| std::mem::take(&mut t.unknown));
    for r in map { area_reach::forget_far(&r.name); }
    crate::low_fps::set_model_prepare_frame(false);
    TITLE.set(None);
    TEST_PREPARE.set(None);
    TEST_KEY_PENDING.set(None);
    TEST_TRACKER.set(None);
    TEST_RECORDS.set(None);
    POOL_CAP.set(0);
    clock::set(None);
    assert!(unknown.is_empty(), "calls the title would not have stood (no model, no record) or the stand-in doesn't know: {unknown:x?}");
    out
}

fn path_of(text: &str) -> Vec<[f32; 3]> {
    if text.ends_with(".json") {
        let check: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(text).unwrap()).unwrap();
        return check["loop"].as_array().unwrap().iter().map(|v| std::array::from_fn(|k| v[k].as_f64().unwrap() as f32)).collect();
    }
    text.split(';').map(|p| {
        let v: Vec<f32> = p.split(',').map(|x| x.trim().parse().unwrap()).collect();
        [v[0], v[1], v[2]]
    }).collect()
}

#[test]
#[ignore = "over an imported map of your own: see the top of this file"]
fn stream_sim_map() {
    let var = |k: &str| std::env::var(k).ok();
    let map = read_map(std::path::Path::new(&var("SIXM_STREAM_MAP").expect("SIXM_STREAM_MAP")),
        var("SIXM_STREAM_TILE").map_or(1, |v| v.parse().unwrap()));
    let speed = var("SIXM_STREAM_SPEED").map_or(40.0, |v| v.parse().unwrap());
    let costs = if var("SIXM_STREAM_NORMAL_MAP").is_some() { Costs::BESIDE_NORMAL_MAP } else { Costs::TOWN };
    // What if: the reader, the way of the files and the title's loading were as fast as this?
    let what = |k: &str, was: f32| var(k).map_or(was, |v| v.parse().unwrap());
    let costs = Costs { plan_a_second: what("SIXM_STREAM_PLAN", costs.plan_a_second), bytes_a_second: what("SIXM_STREAM_BYTES", costs.bytes_a_second),
        models_a_second: what("SIXM_STREAM_MODELS", costs.models_a_second),
        give_behind: what("SIXM_STREAM_GIVE", costs.give_behind as f32) as usize,
        put: var("SIXM_STREAM_PUT").is_some(), ..costs };
    let path = path_of(&var("SIXM_STREAM_PATH").expect("SIXM_STREAM_PATH"));
    let report = run(&map, &path, speed, Duration::from_secs(25), costs);
    println!("{} resources; {speed} m/s; {}", map.len(), report.summary());
    if let Some(out) = var("SIXM_STREAM_OUT") { std::fs::write(out, report.table()).unwrap(); }
}

/// A dense city of 3 x 3 km driven through at 40 m/s and flown through at 100 m/s: at no moment is
/// there a place with nothing standing for it, with the game's own map hidden and loaded.
#[test]
fn nothing_is_missing_on_a_way_through_a_dense_city() {
    let map = made_city(24, 5, 1, 600.0);
    let path = [[20_300.0, 700.0, 12.0], [22_700.0, 900.0, 12.0], [22_600.0, 2_700.0, 60.0]];
    for (speed, costs) in [(40.0, Costs::TOWN), (100.0, Costs::BESIDE_NORMAL_MAP), (100.0, Costs { put: true, ..Costs::BESIDE_NORMAL_MAP })] {
        let report = run(&map, &path, speed, Duration::from_secs(25), costs);
        println!("{speed} m/s: {}", report.summary());
        assert!(report.seconds.len() as f32 > 4_000.0 / speed);
        assert!(report.most(|s| s.records) > 100, "objects were made");
        assert_eq!(report.with(|s| s.holes[3]), 0, "at {speed} m/s");
        assert_eq!(report.with(|s| s.ground), 0, "at {speed} m/s");
        // Driving nothing comes up near the car; flying a few may, none of them close.
        let late = report.seconds.iter().filter_map(|s| s.nearest_first).min_by(f32::total_cmp);
        assert!(late.is_none_or(|d| speed > 50.0 && d >= 130.0), "first drawn at {late:?} m, at {speed} m/s");
        // One look (200 ms) sees that all is there, and the next tick's calls take it out.
        assert!(report.seconds.iter().all(|s| s.doubled <= Duration::from_millis(400)), "drawn twice");
        assert!(report.most(|s| s.rows) <= 300, "rows {}", report.most(|s| s.rows));
    }
}

/// A city with far more far pieces in reach than the game has rows (some 550 for 300): they keep to
/// the rows the ground leaves, and never is there no road under the player.
#[test]
fn far_pieces_never_keep_the_ground_waiting_for_a_row() {
    let map = made_city(16, 8, 8, 600.0);
    let path = [[20_300.0, 700.0, 12.0], [21_700.0, 900.0, 12.0]];
    for costs in [Costs::TOWN, Costs::BESIDE_NORMAL_MAP] {
        let report = run(&map, &path, 40.0, Duration::from_secs(25), costs);
        println!("{}", report.summary());
        assert_eq!(report.with(|s| s.ground), 0);
        assert!(report.most(|s| s.rows) <= 300, "rows {}", report.most(|s| s.rows));
        assert!(report.most(|s| s.rows) > 150, "the far ones use what is left: {}", report.most(|s| s.rows));
    }
}
