//! Our own models in the game: a shape of ours in the place of a stock one,
//! swapped while the title loads it. Off until a player turns it on.

mod commands;
mod fit;
mod bounds;
mod collision;
mod mesh_bound;
mod format;
mod frame_steps;
mod grow;
mod hook;
mod keys;
mod key_budget;
mod layers;
mod key_stage;
#[cfg(test)]
pub(crate) use key_stage::staging_due;
pub(crate) use key_stage::hurry;
#[cfg(test)]
pub(crate) use key_stage::turn as key_turn;
mod materials;
mod pictures;
pub(crate) use pictures::{recently_wanted as picture_on_screen, lenders_run as picture_lenders_run, supply as supply_picture, waits_for as waits_for_picture};
mod release;
mod shape_store;
pub(crate) mod script_tracker;
pub(crate) mod side_records;

pub(crate) fn keyed_model_support() -> bool {
    keys::supported()
}
mod slots;
mod swaps;
mod switch;
mod watch;

use commands::Command;
use format::{Fingerprint, MAX_BYTES, MAX_PARTS, Stock, Target};
use std::{
    io::Read,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::*},
    },
    time::{Duration, Instant},
};
use swaps::Swaps;
use watch::Watch;

#[derive(serde::Deserialize)]
struct Row {
    lod: u8,
    part: u16,
    low: [f32; 3],
    high: [f32; 3],
    points: (u32, String),
    triangles: (u32, String),
}
fn fp((len, h): (u32, String)) -> Result<Fingerprint, String> {
    if len == 0
        || len as usize > MAX_BYTES
        || h.len() != 64
        || !h.bytes().all(|x| x.is_ascii_hexdigit())
    {
        return Err("invalid fingerprint".into());
    }
    let sha256 = std::array::from_fn(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap());
    Ok(Fingerprint { len, sha256 })
}
fn read(path: &Path, max: usize) -> Result<Vec<u8>, String> {
    let meta = path
        .symlink_metadata()
        .map_err(|_| "missing local model file")?;
    if !meta.is_file() || meta.len() > max as u64 {
        return Err("not a regular file or too large".into());
    }
    let mut b = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(max as u64 + 1).read_to_end(&mut b))
        .map_err(|_| "model read failed")?;
    if b.len() > max {
        return Err("model file too large".into());
    }
    Ok(b)
}
// Catalogue is local operator input only. Never install it from a model.
fn catalogue(dir: &Path) -> Result<(Vec<Stock>, Vec<Fingerprint>), String> {
    let path = dir.join("targets.json");
    if !path.try_exists().map_err(|_| "catalogue error")? {
        return Ok((vec![], vec![]));
    }
    let rows: Vec<Row> =
        serde_json::from_slice(&read(&path, 65536)?).map_err(|_| "invalid targets.json")?;
    if !(1..=MAX_PARTS).contains(&rows.len()) {
        return Err("invalid target count".into());
    }
    let mut keys = Vec::new();
    let mut stocks: Vec<Stock> = Vec::new();
    let mut total = 0usize;
    for r in rows {
        let target = Target {
            part: r.part,
            lod: r.lod,
            vertices: fp(r.points)?,
            indices: fp(r.triangles)?,
        };
        if r.lod > 3
            || stocks
                .iter()
                .any(|s| (s.target.lod, s.target.part) == (r.lod, r.part))
        {
            return Err("duplicate or invalid LOD".into());
        }
        for k in [target.vertices, target.indices] {
            total += k.len as usize;
            if total > MAX_BYTES || keys.contains(&k) {
                return Err("ambiguous or oversized stock set".into());
            }
            keys.push(k);
        }
        stocks.push(Stock {
            target,
            low: r.low,
            high: r.high,
        });
    }
    Ok((stocks, keys))
}
fn load(dir: &Path, mut add: impl FnMut(&format::Part, Stock) -> Result<(), String>) -> Result<(), String> {
    let (mut stock, _) = catalogue(dir)?;
    if stock.is_empty() {
        return Err("need local targets.json".into());
    }
    let mut room = MAX_BYTES;
    for (i, item) in std::fs::read_dir(dir)
        .map_err(|_| "models folder inaccessible")?
        .enumerate()
    {
        if i >= 256 {
            return Err("too many folder entries".into());
        }
        let path = item.map_err(|_| "directory read failed")?.path();
        if path.extension().and_then(|x| x.to_str()) != Some("s6mo") {
            continue;
        }
        let b = read(&path, room)?;
        room -= b.len();
        for p in format::decode(&b, &stock)? {
            let i = stock
                .iter()
                .position(|x| x.target == p.target)
                .ok_or("duplicate target")?;
            let s = stock.swap_remove(i);
            add(&p, s)?;
        }
    }
    if !stock.is_empty() {
        return Err("missing model or detail level".into());
    }
    Ok(())
}

/// What `models on` switched on: swaps from a capture, or fitted as the game loads.
trait Live: hook::Find {
    fn disable(&self);
    fn status(&self) -> String;
    /// Stock replacements' grown shapes, whose boxes the game must hold ([`bounds`]).
    fn shapes(&self) -> Vec<bounds::Shape> {
        Vec::new()
    }
    /// The digests of keyed model `key`'s parts ([`grow::digest`]).
    fn keyed_digests(&self, _key: u64) -> Vec<u64> {
        Vec::new()
    }
    /// Keyed parts' grown shapes seen loading (`key`, or every key): (key, digest, shape).
    fn keyed_grown(&self, _key: Option<u64>) -> Vec<(u64, u64, bounds::Shape)> {
        Vec::new()
    }
    /// Every key a part routes to: a model's own shape slot.
    fn each_key(&self, _key: &mut dyn FnMut(u64)) {}
    /// Keyed model `key`'s parts still to come: unrouted, and the digests not seen yet.
    fn keyed_waiting(&self, _key: u64) -> (usize, Vec<u64>) {
        (0, Vec::new())
    }
    /// Keyed model `key`'s parts' collision from their plans: (digest, pieces).
    fn keyed_pieces(&self, _key: u64) -> Vec<(u64, Arc<Vec<collision::Piece>>)> {
        Vec::new()
    }
}
impl Live for Swaps {
    fn disable(&self) {
        Swaps::disable(self)
    }
    fn status(&self) -> String {
        Swaps::status(self)
    }
}
impl Live for swaps::Lazy {
    fn disable(&self) {
        swaps::Lazy::disable(self)
    }
    fn status(&self) -> String {
        swaps::Lazy::status(self)
    }
    fn shapes(&self) -> Vec<bounds::Shape> {
        swaps::Lazy::shapes(self)
    }
    fn keyed_digests(&self, key: u64) -> Vec<u64> {
        swaps::Lazy::keyed_digests(self, key)
    }
    fn each_key(&self, key: &mut dyn FnMut(u64)) {
        self.keys().for_each(key);
    }
    fn keyed_waiting(&self, key: u64) -> (usize, Vec<u64>) {
        swaps::Lazy::keyed_waiting(self, key)
    }
    fn keyed_pieces(&self, key: u64) -> Vec<(u64, Arc<Vec<collision::Piece>>)> {
        swaps::Lazy::keyed_pieces(self, key)
    }
    fn keyed_grown(&self, key: Option<u64>) -> Vec<(u64, u64, bounds::Shape)> {
        swaps::Lazy::keyed_grown(self, key)
    }
}

/// Keyed parts' grown shapes, by key: (the part's digest, its shape). A finder sees a model's
/// blocks only when the game loads them, and a keyed model's slot stays loaded past a stop of its
/// resource: a restart's new finder never sees it load, so without these its map objects would
/// wait for a shape forever. Kept past every finder (a stop, a mode switch); a part is known
/// again by its digest only, so a changed file never takes an old shape, and [`bounds::fit`]
/// still finds each one in the loaded model before it counts. A reload of sixm forgets these, and
/// the slot stays loaded past it too: [`shape_store`] keeps them for the next DLL ([`wanted`]).
type Kept = std::collections::BTreeMap<u64, Vec<(u64, bounds::Shape)>>;
static KEPT: Mutex<Kept> = Mutex::new(std::collections::BTreeMap::new());

/// Keeps `grown` (key, digest, shape): a newer shape of a part replaces its older one.
fn keep(kept: &mut Kept, grown: Vec<(u64, u64, bounds::Shape)>) {
    for (key, digest, shape) in grown {
        let row = kept.entry(key).or_default();
        match row.iter_mut().find(|(d, _)| *d == digest) {
            Some(at) => at.1 = shape,
            None => row.push((digest, shape)),
        }
    }
}

/// Keeps `grown` (key, digest, shape) for a sixm loaded after this one too ([`shape_store`]).
fn remember(kept: &mut Kept, grown: Vec<(u64, u64, bounds::Shape)>) {
    for (key, digest, shape) in &grown {
        shape_store::put(*key, *digest, shape);
    }
    keep(kept, grown);
}

/// Keeps for `key`'s parts (`digests`) that have no shape kept the one `stored` has for them (by
/// digest): what a sixm loaded before this one saw load.
fn stored_into(kept: &mut Kept, key: u64, digests: &[u64], mut stored: impl FnMut(u64) -> Option<bounds::Shape>) {
    for &d in digests {
        if !kept.get(&key).is_some_and(|row| row.iter().any(|(k, _)| *k == d)) {
            if let Some(s) = stored(d) {
                keep(kept, vec![(key, d, s)]);
            }
        }
    }
}

/// `key`'s shapes for its parts now (`digests`): those just seen (`fresh`, kept from now on),
/// else those kept for the same part. Shapes of parts it no longer has go.
fn kept_shapes(kept: &mut Kept, key: u64, digests: &[u64], fresh: Vec<(u64, bounds::Shape)>) -> Vec<bounds::Shape> {
    kept_shapes_if(kept, key, digests, fresh, true)
}

/// [`kept_shapes`]; `forget`: whether the shapes of parts not in `digests` go. Only a finder that
/// knows all of `key`'s parts may say which ones it no longer has: a finder without the key (another
/// pack's, while this one is stopped) or one whose parts aren't routed yet lists none or only some.
fn kept_shapes_if(kept: &mut Kept, key: u64, digests: &[u64], fresh: Vec<(u64, bounds::Shape)>, forget: bool)
    -> Vec<bounds::Shape> {
    keep(kept, fresh.into_iter().map(|(d, s)| (key, d, s)).collect());
    let Some(row) = kept.get_mut(&key) else { return Vec::new() };
    if forget {
        row.retain(|(d, _)| digests.contains(d));
    }
    let shapes = row.iter().filter(|(d, _)| digests.contains(d)).map(|(_, s)| s.clone()).collect();
    if row.is_empty() {
        kept.remove(&key);
    }
    shapes
}

/// What model `key`'s boxes must hold ([`bounds::Wanted`]): a stock model, the stock swaps'
/// shapes; a keyed one, its parts' shapes seen loading or kept from an earlier finder
/// ([`kept_shapes`]), and how many of its parts are still to come (not routed yet, or not seen
/// loading with no shape kept for them).
fn wanted(a: &dyn Live, key: u64) -> bounds::Wanted {
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if is_keyed(key) {
        // What this DLL sees load, kept for the next one; what one before it saw, for the parts
        // this one never sees load (their slot stayed loaded), with collision from their plans.
        let grown = a.keyed_grown(Some(key));
        for (_, d, s) in &grown {
            let known = kept.get(&key).is_some_and(|row| row.iter().any(|(k, o)| k == d && o == s));
            if !known {
                shape_store::put(key, *d, s);
            }
        }
        // Only parts with no shape kept or just seen look in the store: once every part has one
        // (most sweeps), a sweep doesn't touch the store. The plans' collision is read only once
        // the store has a part's shape.
        let has = |d: &u64| {
            grown.iter().any(|(_, g, _)| g == d) || kept.get(&key).is_some_and(|row| row.iter().any(|(k, _)| k == d))
        };
        let missing: Vec<u64> = a.keyed_digests(key).into_iter().filter(|d| !has(d)).collect();
        if !missing.is_empty() {
            let mut pieces = None;
            stored_into(&mut kept, key, &missing, |d| {
                let s = shape_store::get(key, d)?;
                let p = pieces.get_or_insert_with(|| a.keyed_pieces(key)).iter().find(|(pd, _)| *pd == d)?.1.clone();
                Some(bounds::Shape { pieces: p, ..s })
            });
        }
    }
    wanted_in(&mut kept, a, key)
}

/// [`wanted`] with these kept shapes. Asked for every placed model every sweep, whatever finder is
/// on: kept shapes go only when a finder holding every part of the key, all routed, no longer has
/// them. A restart's stop leaves another finder on (or one not routed yet) for a while, and the
/// sweep asking then must not drop what the next start needs (it never sees the model load).
fn wanted_in(kept: &mut Kept, a: &dyn Live, key: u64) -> bounds::Wanted {
    if !is_keyed(key) {
        return bounds::Wanted { shapes: a.shapes(), pending: 0 };
    }
    let fresh = a.keyed_grown(Some(key)).into_iter().map(|(_, d, s)| (d, s)).collect();
    let digests = a.keyed_digests(key);
    let (unrouted, waiting) = a.keyed_waiting(key);
    let shapes = kept_shapes_if(kept, key, &digests, fresh, unrouted == 0 && !digests.is_empty());
    let known = |d: &u64| kept.get(&key).is_some_and(|row| row.iter().any(|(k, _)| k == d));
    let pending = unrouted + waiting.iter().filter(|d| !known(d)).count();
    bounds::Wanted { shapes, pending }
}

struct State {
    capture: Option<Arc<Watch>>,
    observing: bool,
    active: Option<Arc<dyn Live>>,
    /// Whether `active` holds the server's models rather than the player's own.
    from_server: bool,
    /// The models each running resource of the server sent, checked, with their plans.
    served: key_stage::Sources,
    registration: key_stage::Progress,
    reading: std::collections::BTreeMap<String, u64>,
    declared_keys: std::collections::BTreeMap<String, key_stage::KeySet>,
    /// The player's switch for the server's models (`models server off`).
    server_off: bool,
    picture_routes: Option<Arc<Vec<pictures::Route>>>,
    /// The loader wouldn't take the server's models (the hook isn't in): not tried again every
    /// tick, only once something changes (a resource starts or stops, `models server on`).
    stuck: bool,
    /// Resources whose server models arrived and should refresh any early-spawned server props
    /// once their staged registration ([`key_stage::advance`]) activates the hook.
    refreshed_owners: Vec<String>,
    /// Keys being given back ([`give_back`]).
    release: Option<release::Ledger>,
}
static STATE: Mutex<State> = Mutex::new(State {
    capture: None,
    observing: false,
    active: None,
    from_server: false,
    served: Vec::new(),
    server_off: false,
    picture_routes: None,
    registration: key_stage::Progress::new(),
    reading: std::collections::BTreeMap::new(),
    declared_keys: std::collections::BTreeMap::new(),
    stuck: false,
    refreshed_owners: Vec::new(),
    release: None,
});
/// A part the server sent, its stock part, and its plan (made off the game's thread).
/// The part and its plan are shared with the finders that serve them: held once however many do.
type Served = (Arc<format::Part>, Stock, Result<Arc<grow::Plan>, &'static str>, Option<Own>, Option<Arc<pictures::Source>>);
/// A model under a key of its own ([`keys`]): (key, template key).
type Own = (u64, u64);

/// What a model of its own key says of distances: its level switches and how far it is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Distances {
    switch: Option<[f32; 3]>,
    draw: Option<f32>,
}

/// Resources' models read and planned by a worker, for the tick to take up: owner, the ask's
/// number, the parts, what to log.
type Ready = (String, u64, Vec<Served>, Vec<String>, key_stage::KeySet, switch::Wants);
static READY: Mutex<Vec<Ready>> = Mutex::new(Vec::new());
/// The latest start per running resource, whether its models were taken, and whether it is an
/// area resource: a worker's result for an older one is dropped. A stop or leaving the server
/// takes the entry out.
type Ask = (String, u64, bool, bool);
static ASKS: Mutex<Vec<Ask>> = Mutex::new(Vec::new());
static NEXT_ASK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// Resources' model files waiting for the worker: owner, the ask's number, (path, text). One per
/// resource: a newer start replaces the one waiting. No count: one per running resource at most,
/// and what each holds is its files, which nobody else keeps: they go with the job, on the worker.
type Job = (String, u64, Files);
/// A resource's files (its bundle's).
pub(crate) type Files = Arc<std::collections::BTreeMap<String, String>>;
static JOBS: Mutex<std::collections::VecDeque<Job>> = Mutex::new(std::collections::VecDeque::new());

/// Takes `job` in the queue: in place of the same resource's wait, else at the end.
fn enqueue(jobs: &mut std::collections::VecDeque<Job>, job: Job) {
    if let Some(at) = jobs.iter().position(|(o, _, _)| *o == job.0) {
        jobs[at] = job;
        return;
    }
    jobs.push_back(job);
}

/// The job to do next: of the resource nearest to the player (`far`), the one waiting longest of
/// equals. The ground under a player who arrives comes before what stands at the end of the street.
fn next_job(jobs: &mut std::collections::VecDeque<Job>, far: impl Fn(&str) -> f32) -> Option<Job> {
    let at = jobs.iter().enumerate().map(|(i, (o, _, _))| (i, far(o))).min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))?.0;
    jobs.remove(at)
}

/// What a stop takes out of the queue at once: that resource's wait (`None`: every one).
fn unqueue(jobs: &mut std::collections::VecDeque<Job>, owner: Option<&str>) {
    jobs.retain(|(o, _, _)| owner.is_some_and(|w| w != o));
}
/// The workers reading resources' models: joined before the mod goes.
static WORKERS: Mutex<Vec<std::thread::JoinHandle<()>>> = Mutex::new(Vec::new());
/// How many read at once. A player arriving in a big map has dozens of parts to read, half a
/// second each: one after the other the ground under them came last (live: 40 parts, 21 s).
/// A quarter of the computer's threads, so the game keeps its own; `SIXM_MODEL_READERS=<n>`.
fn readers() -> usize {
    static N: std::sync::LazyLock<usize> = std::sync::LazyLock::new(|| {
        std::env::var("SIXM_MODEL_READERS").ok().and_then(|v| v.parse::<usize>().ok()).map_or_else(
            || std::thread::available_parallelism().map_or(1, |n| n.get() / 4).clamp(1, 4), |n| n.clamp(1, 16))
    });
    *N
}

/// The player's own models (`models on` without a full watch), read and planned off the game's
/// thread: the latest `models on`'s number (0: none wanted), its result once done, its thread.
static LOCAL_WANTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
type LocalParts = Result<Vec<Served>, String>;
static LOCAL_READY: Mutex<Option<(u64, LocalParts)>> = Mutex::new(None);
static LOCAL_WORKER: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);

/// The latest `models on` waiting for the local worker (folder, its number): a newer one
/// replaces it. `LOCAL_RUNNING` is set and cleared under this lock.
static LOCAL_JOB: Mutex<Option<(std::path::PathBuf, u64)>> = Mutex::new(None);
static LOCAL_RUNNING: AtomicBool = AtomicBool::new(false);

/// Reads and plans the player's own models in `dir` off the game's thread; the tick takes them
/// up ([`take_local`]) unless a newer `models on` or a `models off` came first. Never waits for
/// work: the request is left for the one local worker, which is started if none runs.
fn plan_local(dir: std::path::PathBuf) -> Result<(), String> {
    let n = NEXT_ASK.fetch_add(1, AcqRel);
    // Work for an older one stops at its next part.
    LOCAL_WANTED.store(n, Release);
    let start = {
        let mut job = LOCAL_JOB.lock().unwrap_or_else(|e| e.into_inner());
        *job = Some((dir, n));
        !LOCAL_RUNNING.swap(true, AcqRel)
    };
    if !start {
        return Ok(());
    }
    let mut worker = LOCAL_WORKER.lock().unwrap_or_else(|e| e.into_inner());
    // The last worker said it's done (under the job lock): it ends now, no work left in it.
    if let Some(h) = worker.take() {
        let _ = h.join();
    }
    match std::thread::Builder::new().name("sixm-models-own".into()).spawn(local_work) {
        Ok(h) => {
            *worker = Some(h);
            Ok(())
        }
        Err(_) => {
            LOCAL_RUNNING.store(false, Release);
            Err("no thread to read your models on".into())
        }
    }
}

/// The local worker: the latest request, then the one after it, until none waits.
fn local_work() {
    loop {
        let job = {
            let mut job = LOCAL_JOB.lock().unwrap_or_else(|e| e.into_inner());
            let next = job.take();
            if next.is_none() {
                LOCAL_RUNNING.store(false, Release);
            }
            next
        };
        let Some((dir, n)) = job else { return };
        let live = || !UNLOADING.load(Acquire) && LOCAL_WANTED.load(Acquire) == n;
        let mut parts = Vec::new();
        let r = load(&dir, |p, st| {
            if !live() {
                return Err("no longer wanted".into());
            }
            parts.push((Arc::new(p.clone()), st, grow::plan(p).map(Arc::new), None, None));
            Ok(())
        });
        if live() {
            *LOCAL_READY.lock().unwrap_or_else(|e| e.into_inner()) = Some((n, r.map(|()| parts)));
            result_ready();
        }
    }
}

/// The player's own models, planned: in use from now on, if still wanted and nothing else is.
fn take_local(m: &larp_mod_api::Mod, s: &mut State) {
    let Some((n, r)) = LOCAL_READY.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    if LOCAL_WANTED.load(Acquire) != n {
        return;
    }
    LOCAL_WANTED.store(0, Release);
    let parts = match r {
        Ok(p) => p,
        Err(e) => return m.log(&format!("models: yours can't be used: {e}")),
    };
    if s.active.is_some() || s.observing || !allowed(m) {
        return m.log("models: yours were read, but the server's models, a watch or leaving free roam came first; models on again");
    }
    let mut lazy = swaps::Lazy::default();
    for (p, st, plan, _, _) in &parts {
        if let Err(e) = lazy.add_planned(p, *st, plan.clone(), None) {
            return m.log(&format!("models: yours can't be used: {e}"));
        }
    }
    let a: Arc<dyn Live> = Arc::new(lazy);
    match hook::set(Some(a.clone() as Arc<dyn hook::Find>)) {
        Ok(()) => {
            s.active = Some(a);
            m.log(&format!("models: yours are on for loads from now on ({} part(s))", parts.len()));
        }
        Err(e) => m.log(&format!("models: yours can't be used: {e}")),
    }
}
/// Workers that take jobs: changed only with [`JOBS`] held, so no job waits without one.
static RUNNING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A start of `owner` (`models`: it has some; `area`: an area resource): its number, and
/// whether its models are taken.
fn ask(owner: &str, models: bool, area: bool) -> (u64, bool) {
    let n = NEXT_ASK.fetch_add(1, AcqRel);
    let taken = ask_in(&mut ASKS.lock().unwrap_or_else(|e| e.into_inner()), owner, models, area, n);
    (n, taken)
}

/// Every resource's models are taken: there is no count of resources. What really runs out is the
/// game's model store (a slot per model key), and a key that finds no slot is refused aloud when
/// it is registered ([`keys::make`]). Area resources are chosen by what they cost against that
/// room, nearest first ([`crate::area_reach`]); the others are registered in the order they
/// started, so when two of them change the same stock part, name order settles it in every game
/// alike ([`place`]).
fn ask_in(asks: &mut Vec<Ask>, owner: &str, models: bool, area: bool, n: u64) -> bool {
    asks.retain(|(o, _, _, _)| o != owner);
    asks.push((owner.to_owned(), n, models, area));
    models
}

/// Model keys resource `owner`'s last read model files declared: what it takes of the model store.
pub(crate) fn keys_of(owner: &str) -> u64 {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).declared_keys.get(owner).map_or(0, |k| k.len() as u64)
}

/// The room this game has for its area resources, read now: free model-store slots, memory to
/// spare and free picture records, each with what the running area resources hold already
/// (`held`) counted back in, less a margin of the model store for the rest of the game.
pub(crate) fn area_budget(held: crate::area_reach::Cost) -> crate::area_reach::Budget {
    let returning = returning();
    RETURNING.store(returning, Release);
    crate::area_reach::Budget { returning, ..area_budget_of(keys::free_room(), crate::memory_room::spare(), pictures::records_free(), pictures::RECORDS, held) }
}

/// Model keys on their way back at the last [`area_budget`]: what area resources are chosen on
/// besides the free slots.
static RETURNING: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Model keys registered that no running resource declares and that are to be given back.
fn returning() -> u64 {
    if !RELEASE_ON.load(Acquire) || !keys::release_supported() { return 0; }
    let elsewhere = MADE_ELSEWHERE.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
    let registered = keys::registered();
    let s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    // Until the models in use are ones that can go one part at a time, nothing is given back while
    // others are staged ([`give_back`]).
    if !(key_stage::layers_on() && s.from_server && s.active.is_some()) { return 0; }
    let declared: std::collections::HashSet<u64> = s.declared_keys.values().flatten().copied().collect();
    let ledger = s.release.as_ref();
    if ledger.is_some_and(release::Ledger::stopped) { return 0; }
    registered.iter().filter(|k| !declared.contains(k) && !elsewhere.contains(k)
        && !ledger.is_some_and(|l| l.resting(**k))).count() as u64
}

/// Model slots kept free while parts are chosen on keys still on their way back: a key more waits
/// for one of those, instead of taking the last slots the game itself may need.
const SLOTS_KEPT: u64 = 64;
/// Parts this near to the player on their way (m, [`crate::area_reach::distance_of`]) are shown now or in
/// a few seconds.
pub(crate) const NEAR_PART: f32 = 200.0;
/// The same for a part farther off: the keys of those ahead took every slot while a thousand were on their
/// way back, and the next street's then waited for them (simulator, 100 m/s).
const SLOTS_KEPT_FAR: u64 = 640;

/// Whether a new key of a part `distance` m off must wait for one that is on its way back.
fn waits_for_slots(distance: f32) -> bool {
    slots_short(RETURNING.load(Acquire), keys::free_room(), distance)
}

pub(crate) fn slots_short(returning: u64, free: Option<u64>, distance: f32) -> bool {
    let kept = if distance > NEAR_PART { SLOTS_KEPT_FAR } else { SLOTS_KEPT };
    returning != 0 && free.is_some_and(|f| f <= kept)
}

/// Whether parts wait for keys on their way back: those then go back without their grace.
static KEYS_NEEDED: AtomicBool = AtomicBool::new(false);

/// Said at each choice of area resources: `true` while they need more keys than are free.
pub(crate) fn need_keys(needed: bool) {
    KEYS_NEEDED.store(needed, Release);
}

/// Model-store slots kept out of the area budget: for resources that aren't area resources and
/// anything the game registers later. A sixteenth of what is free, at least 64.
fn key_margin(free: u64) -> u64 {
    (free / 16).max(64)
}

/// `records`: the picture records the store has in all. What areas hold of pictures is the server's
/// word, so no more than the records really made (`records - free`) is counted back in.
fn area_budget_of(keys: Option<u64>, bytes: Option<u64>, pictures: Option<u64>, records: u64, held: crate::area_reach::Cost)
    -> crate::area_reach::Budget {
    crate::area_reach::Budget {
        keys: keys.map(|free| free.saturating_sub(key_margin(free)).saturating_add(held.keys)),
        bytes: bytes.map(|spare| spare.saturating_add(held.bytes)),
        pictures: pictures.map(|free| free.saturating_add(held.pictures.min(records.saturating_sub(free)))),
        returning: 0,
    }
}

/// A stop (`None`: the player left): its entries go, and whatever is still read for them with.
fn retire(owner: Option<&str>) {
    ASKS.lock().unwrap_or_else(|e| e.into_inner()).retain(|(o, _, _, _)| owner.is_some_and(|w| w != o));
}

fn current(owner: &str, n: u64) -> bool {
    ASKS.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|(o, a, _, _)| o == owner && *a == n)
}

/// What a resource's model files come to: parts with their plans, and what to log. None once
/// `live` says the work is no longer wanted (asked before each file and each part).
fn read_served(owner: &str, files: &[(String, String)], live: &dyn Fn() -> bool) -> Option<(Vec<Served>, Vec<String>, switch::Wants)> {
    use sixm_script::model_picture as pic;
    let (mut parts, mut said, mut wants) = (Vec::new(), Vec::new(), switch::Wants::new());
    // What its compact files may still unpack to.
    let mut left = sixm_script::compact::MAX_RESOURCE;
    let mut pictures = std::collections::BTreeMap::new();
    let sidecars: std::collections::BTreeMap<_, _> = files.iter()
        .filter(|(p, _)| p.starts_with(pic::SIDECAR_PREFIX))
        .map(|(p, text)| (p.as_str(), text.as_str())).collect();
    for (path, text) in files {
        if path.starts_with(pic::SIDECAR_PREFIX) || path.starts_with(sixm_script::model_collision::SIDECAR_PREFIX)
            || path.starts_with(sixm_script::model_material::SIDECAR_PREFIX)
            || path.starts_with(sixm_script::model_solid::SIDECAR_PREFIX) { continue; }
        if !live() {
            return None;
        }
        match sent_within(text, &mut left) {
            Ok((p, own, distances)) => {
                if let Some((key, _)) = own {
                    // Taken up with the rest of the read, for as long as the resource runs.
                    if distances.switch.is_some() || distances.draw.is_some() {
                        wants.insert(key, (distances.switch, distances.draw.map(crate::area_reach::far_distance)));
                    }
                }
                if let Some(said_mesh) = collision_mesh(path, own, files, &mut left) {
                    said.push(format!("models: [{owner}] {path}: {said_mesh}"));
                }
                if let Some(said_material) = material(path, own, files) {
                    said.push(format!("models: [{owner}] {path}: {said_material}"));
                }
                if let Some(said_solid) = walk_through(path, own, files) {
                    said.push(format!("models: [{owner}] {path}: {said_solid}"));
                }
                let sidecar = pic::sidecar_for(path);
                let pictured = sidecars.get(sidecar.as_str()).and_then(|&meta| {
                    picture_parts(&p, own, meta, &sidecars, &mut pictures, &mut left).map_err(|e|
                        said.push(format!("models: [{owner}] {path}: picture refused ({e}); keeping untextured geometry"))).ok()
                });
                if let Some((p, source)) = pictured {
                    parts.extend(p.into_iter().map(|(part, stock, plan)| (Arc::new(part), stock, plan, own, Some(source.clone()))));
                    continue;
                }
                for (part, stock) in p {
                    if !live() {
                        return None;
                    }
                    let plan = grow::plan(&part).map(Arc::new);
                    parts.push((Arc::new(part), stock, plan, own, None));
                }
            }
            Err(e) => said.push(format!("models: [{owner}] {path}: {e}")),
        }
    }
    Some((parts, said, wants))
}

type ShapedParts = Vec<(format::Part, Stock, Result<Arc<grow::Plan>, &'static str>)>;

/// A model file's collision mesh, if the server sent one ([`sixm_script::model_collision`]):
/// checked and kept for its key, so its collision is built from the mesh. What to log when it
/// can't be used (the model then gets boxes, as one without a mesh).
fn collision_mesh(path: &str, own: Option<Own>, files: &[(String, String)], left: &mut usize) -> Option<String> {
    use sixm_script::{compact, model_collision as col};
    let sidecar = col::sidecar_for(path);
    let (_, wire) = files.iter().find(|(p, _)| *p == sidecar)?;
    let Some((key, _)) = own else { return Some("collision mesh without a model key of its own: boxes".into()) };
    match if compact::is(wire) { compact::read_mesh(wire, left) } else { col::from_wire(wire) } {
        Ok(mesh) => mesh_bound::register(key, mesh).err().map(|e| format!("collision mesh not used ({e}): boxes")),
        Err(e) => Some(format!("collision mesh refused ({e}): boxes")),
    }
}

/// A model file's material, if the server sent one ([`sixm_script::model_material`]): kept for
/// its key (materials.rs). What to log when it can't be used (the model then draws opaque).
fn material(path: &str, own: Option<Own>, files: &[(String, String)]) -> Option<String> {
    use sixm_script::model_material as mat;
    let sidecar = mat::sidecar_for(path);
    let (_, text) = files.iter().find(|(p, _)| *p == sidecar)?;
    let Some((key, _)) = own else { return Some("material without a model key of its own: opaque".into()) };
    match mat::read(text, key) {
        Ok(m) => { materials::register(key, m); None }
        Err(e) => Some(format!("material refused ({e}): opaque")),
    }
}

/// A model file's walk-through flag, if the server sent one ([`sixm_script::model_solid`]):
/// kept for its key ([`solid`]), so the key gets no collision and its objects none. What to log
/// when it can't be used (the model then collides as any other).
fn walk_through(path: &str, own: Option<Own>, files: &[(String, String)]) -> Option<String> {
    use sixm_script::model_solid as sol;
    let sidecar = sol::sidecar_for(path);
    let (_, text) = files.iter().find(|(p, _)| *p == sidecar)?;
    let Some((key, _)) = own else { return Some("walk-through flag without a model key of its own: solid".into()) };
    match sol::read(text, key) {
        Ok(solid) => { mark_solid(key, solid); None }
        Err(e) => Some(format!("walk-through flag refused ({e}): solid")),
    }
}

/// Keys of their own whose server said `"solid": false`. A key is made from the model with its
/// flag in it (the server's own key), so a key's answer never changes: one is never taken out.
static WALK_THROUGH: Mutex<std::collections::BTreeSet<u64>> = Mutex::new(std::collections::BTreeSet::new());

fn mark_solid(key: u64, solid: bool) {
    let mut w = WALK_THROUGH.lock().unwrap_or_else(|e| e.into_inner());
    if solid { w.remove(&key); } else { w.insert(key); }
}

/// Whether objects of `key` may collide: false for a model its server sent `"solid": false`
/// ([`walk_through`]). Such a key gets no collision mesh and no boxes, and its map objects are
/// walk-through whatever their map rows say.
pub(crate) fn solid(key: u64) -> bool {
    !(is_keyed(key) && WALK_THROUGH.lock().unwrap_or_else(|e| e.into_inner()).contains(&key))
}

/// Whether `name` can be a resource's.
fn lender_name(name: &str) -> bool {
    (1..=48).contains(&name.len()) && name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn picture_parts(
    original: &[(format::Part, Stock)], own: Option<Own>, meta: &str,
    shared: &std::collections::BTreeMap<&str, &str>,
    cache: &mut std::collections::BTreeMap<String, Arc<pictures::Source>>,
    left: &mut usize,
) -> Result<(ShapedParts, Arc<pictures::Source>), String> {
    use sixm_script::{compact, model_picture as pic};
    use base64::Engine as _;
    let (key, _) = own.ok_or("a picture needs a model key of its own")?;
    if meta.len() > pic::MAX_SIDECAR_BYTES { return Err("picture sidecar exceeds its limit".into()); }
    // Only a compact part may leave its pictures to be asked for.
    let named_apart = compact::is(meta);
    let data: pic::Sidecar = if named_apart {
        let (head, lists) = compact::read_sidecar(meta, left)?;
        let mut data: pic::Sidecar = serde_json::from_str(&head).map_err(|e| e.to_string())?;
        if data.uv.len() != lists.len() || data.uv.iter().any(|p| !p.uv.is_empty()) {
            return Err("compact picture sidecar with lists of another count".into());
        }
        for (p, uv) in data.uv.iter_mut().zip(lists) { p.uv = uv; }
        data
    } else {
        serde_json::from_str(meta).map_err(|e| e.to_string())?
    };
    if key != data.key || data.uv.is_empty() || data.uv.len() > original.len() {
        return Err("picture sidecar isn't for this model".into());
    }
    // Another resource's picture is only ever named, never held.
    let lender = data.from.as_deref();
    if lender.is_some_and(|w| !named_apart || data.picture.is_none() || !lender_name(w)) {
        return Err("its picture is of a resource it can't name".into());
    }
    let mut parts: ShapedParts = original.iter().map(|(p, s)| (p.clone(), *s, Err(""))).collect();
    let mut seen = std::collections::BTreeSet::new();
    for uv in data.uv {
        if !seen.insert((uv.part,uv.lod)) { return Err("UV part listed twice".into()); }
        let (part, _, plan) = parts.iter_mut().find(|(p, ..)| p.target.part == uv.part && p.target.lod == uv.lod)
            .ok_or("UV names an unknown part")?;
        if part.corners.len() != uv.uv.len() { return Err("UV count does not match the model".into()); }
        let vertices: Vec<_> = part.corners.iter().zip(uv.uv).map(|(c, uv)| {
            let [x,y,z] = c.position;
            let [nx,ny,nz] = c.normal;
            [x,y,z,nx,ny,nz,uv[0],uv[1]]
        }).collect();
        let (corners, faces) = pic::split(&vertices, &part.triangles)?;
        part.corners = corners.into_iter().map(|[x,y,z,nx,ny,nz,u,v]| {
            format::Corner { position: [x,y,z], normal: [nx,ny,nz], rgba: [255;4], uv: Some([u,v]) }
        }).collect();
        part.triangles = faces;
        // Cluster and padded-corner limits also apply after the seam split.
        *plan = Ok(Arc::new(grow::plan(part)?));
    }
    // Only the donor's blank padding parts may omit UV.
    if parts.iter().any(|(p, ..)| !seen.contains(&(p.target.part,p.target.lod))
        && p.corners.iter().any(|c| c.position != [0.; 3])) {
        return Err("UVs are missing on a nonblank part".into());
    }
    for (part, _, plan) in parts.iter_mut().filter(|(p, ..)| !seen.contains(&(p.target.part, p.target.lod))) {
        *plan = grow::plan(part).map(Arc::new);
    }
    // The picture in the sidecar, or named: one shared file of the resource, read once for every
    // model that wears it.
    let (encoded, named) = match (data.png, data.picture) {
        (Some(png), None) => (png, None),
        (None, Some(digest)) if pic::valid_digest(&digest) => {
            if lender.is_none() && let Some(a) = cache.get(&digest) { return Ok((parts, a.clone())); }
            let Some(png) = shared.get(pic::shared_for(&digest).as_str()).filter(|_| lender.is_none()) else {
                if !named_apart { return Err("its shared picture isn't in the resource".into()); }
                let source = pictures::named(&digest, lender)?;
                cache.insert(digest, source.clone());
                return Ok((parts, source));
            };
            ((*png).to_owned(), Some(digest))
        }
        _ => return Err("picture sidecar names no picture".into()),
    };
    if encoded.len() > pic::MAX_PNG_BYTES.div_ceil(3)*4 { return Err("encoded PNG over the limit".into()); }
    let png = base64::engine::general_purpose::STANDARD.decode(encoded).map_err(|e| e.to_string())?;
    let digest = larp_net::update::sha256_hex(&png);
    if named.is_some_and(|n| n != digest) { return Err("shared picture doesn't match its name".into()); }
    // Checked now, decoded only when a model wearing it is loaded ([`pictures::source`]).
    let source = match cache.get(&digest) {
        Some(a) => a.clone(),
        None => {
            let a = pictures::source(digest.clone(), png)?;
            cache.insert(digest,a.clone());
            a
        }
    };
    Ok((parts,source))
}

/// A worker: takes the waiting jobs one by one, the nearest first, skipping any a newer ask replaced, and ends when
/// none is left (or the mod goes).
fn work() {
    loop {
        let job = {
            let mut jobs = JOBS.lock().unwrap_or_else(|e| e.into_inner());
            let job = next_job(&mut jobs, crate::area_reach::distance_of);
            if job.is_none() {
                RUNNING.fetch_sub(1, AcqRel);
            }
            job
        };
        let Some((owner, n, files)) = job else { return };
        let live = || !UNLOADING.load(Acquire) && current(&owner, n);
        let (input, mut said) = match sixm_script::content::declared(&files) {
            Ok((_, models)) => sixm_script::content::model_inputs(&models, &files, larp_net::proto::MAX_BUNDLE),
            // Said where its maps are read.
            Err(_) => Default::default(),
        };
        drop(files);
        for l in &mut said { *l = format!("models: [{owner}] {l}"); }
        let Some((parts, more, wants)) = read_served(&owner, &input, &live) else { continue };
        said.extend(more);
        if UNLOADING.load(Acquire) {
            continue;
        }
        let keys = parts.iter().filter_map(|row| row.3.map(|(key, _)| key)).collect();
        READY.lock().unwrap_or_else(|e| e.into_inner()).push((owner, n, parts, said, keys, wants));
        result_ready();
    }
}

/// Takes the models of the resources `of` says out of `served`. What nobody else holds is freed on
/// a worker: a part's models are megabytes in thousands of pieces.
fn let_go_of(served: &mut key_stage::Sources, of: impl Fn(&str) -> bool) {
    let gone: Vec<_> = served.extract_if(.., |(o, _)| of(o)).map(|(_, p)| p).collect();
    key_stage::let_go(Vec::new(), gone);
}

/// Puts a resource's models in `served`, in name order: when two resources change the same stock
/// part, the one first by name has it, in every game alike, whatever order they started or were
/// read in.
fn place(served: &mut key_stage::Sources, owner: String, parts: Vec<Served>) {
    let_go_of(served, |o| o == owner);
    if !parts.is_empty() {
        let at = served.partition_point(|(o, _)| *o < owner);
        served.insert(at, (owner, Arc::new(parts)));
    }
}

/// The tick takes up what the workers read.
fn take_ready(m: &larp_mod_api::Mod, s: &mut State) {
    let ready = std::mem::take(&mut *READY.lock().unwrap_or_else(|e| e.into_inner()));
    for (owner, n, parts, said, keys, wants) in ready {
        if !current(&owner, n) {
            continue;
        }
        s.reading.remove(&owner);
        s.declared_keys.remove(&owner);
        if !keys.is_empty() { s.declared_keys.insert(owner.clone(), keys); }
        switch::take(&owner, wants);
        let omitted = said.len().saturating_sub(16);
        for l in said.into_iter().take(16) {
            m.log(&l);
        }
        if omitted != 0 { m.log(&format!("models: [{owner}] {omitted} more validation messages suppressed")); }
        let had = s.served.iter().any(|(o, _)| *o == owner);
        if parts.is_empty() && !had {
            continue;
        }
        if !parts.is_empty() {
            m.log(&format!("models: [{owner}] {} part(s) from the server", parts.len()));
            if !s.refreshed_owners.iter().any(|o| o == &owner) {
                s.refreshed_owners.push(owner.clone());
            }
        }
        place(&mut s.served, owner, parts);
        publish_visibility(&s.served);
        // Even when it can't be used now (mid mode switch, say): taken up on a later tick.
        s.stuck = false;
        DIRTY.store(true, Release);
    }
}

static UNLOADING: AtomicBool = AtomicBool::new(false);
/// Something for the tick to do with what is installed (a watch, the server's models, a switch).
/// `off` may clear it; [`RESULTS`] is apart so it never loses a worker's result.
static BUSY: AtomicBool = AtomicBool::new(false);
/// A worker's result waits ([`READY`], [`LOCAL_READY`]): set by workers, cleared only by the tick,
/// right before it takes them.
static RESULTS: AtomicBool = AtomicBool::new(false);
fn result_ready() {
    RESULTS.store(true, Release);
}
/// Whether the tick has anything to do.
fn wants_tick() -> bool {
    tick_wanted(BUSY.load(Acquire) || RESULTS.load(Acquire), keys::made() > 0, pictures::any_made())
}
/// The tick runs while there is work, and also while keys or textures of ours are left: giving
/// them back is its work too, and it is due exactly when nothing serves models any more (a
/// live drive away from a city stopped every part, models went off, and 2,837 keys and 128
/// textures stayed for good).
fn tick_wanted(work: bool, keys: bool, textures: bool) -> bool {
    work || keys || textures
}
/// Whether this tick gives keys back: in free roam, with what is installed settled. Not tied to
/// models being on or to any resource serving them.
fn gives_back(in_mode: bool, ready: bool, unloading: bool, dirty: bool) -> bool {
    in_mode && ready && !unloading && !dirty
}
/// The tick's start: whether results wait, taken off the flag before they are taken (one that
/// lands from then on sets it again). Taken results mean work on what is installed: busy.
fn begin_tick() -> bool {
    let results = RESULTS.swap(false, AcqRel);
    if results {
        BUSY.store(true, Release);
    }
    results
}
fn allowed(m: &larp_mod_api::Mod) -> bool {
    !crate::modeswitch::busy() && crate::story::free(m)
}
fn off(s: &mut State) -> Result<(), String> {
    if let Some(a) = &s.active {
        a.disable();
        frame_steps::time(frame_steps::Step::FinderOff, || hook::set(None))?;
        // What it grew stays known: its models stay loaded past it.
        remember(&mut KEPT.lock().unwrap_or_else(|e| e.into_inner()), a.keyed_grown(None));
        s.active = None
    }
    if s.observing {
        hook::watch(None)?;
        s.observing = false
    }
    s.capture = None;
    s.from_server = false;
    s.picture_routes = None;
    s.registration.cancel();
    BUSY.store(!s.served.is_empty(), Release);
    Ok(())
}
/// `models levels`: one line per model, `levels 0x<key> | lod<l> ... | ...`, each level `none` (no
/// list) or its models' parts, each `<corners>x<stride> place <before>:<after>` (a measured place:
/// it grows), `place ?<before>:<after>` (found, not pinned: it doesn't), or `place -`, then
/// `link <after>` (the table its buffer links to) or `link -`. `tools/model-donors.py --levels`
/// reads it.
fn levels_report(key: u64, levels: &[bounds::Level; 4]) -> String {
    // A loaded buffer counts 4-byte words: the part's corners are in the table it links to.
    levels_text(key, levels, |p| {
        let corners = hook::linked_corners(p.buffer).unwrap_or(p.corners);
        (hook::place_of(p.buffer, corners), hook::linked_after(p.buffer))
    })
}
/// Raw dwords by where they were read, for the levels line: each as hex and as a float.
fn fields_text(fields: &[(&str, Vec<Option<u32>>)]) -> String {
    fields.iter().map(|(at, words)| {
        let words: Vec<String> = words.iter().map(|w| w.map_or("?".into(), |w| format!("{w:08x}={}", f32::from_bits(w)))).collect();
        format!(" | {at}: {}", words.join(" "))
    }).collect()
}

fn levels_text(key: u64, levels: &[bounds::Level; 4], at: impl Fn(&bounds::LevelPart) -> (Option<(usize, usize, bool)>, Option<usize>)) -> String {
    let mut out = format!("levels {key:#018x}");
    for (l, level) in levels.iter().enumerate() {
        out += &format!(" | lod{l}");
        let Some(models) = level else { out += " none"; continue };
        out += &format!(" {} model(s)", models.len());
        for (i, parts) in models.iter().enumerate() {
            out += &format!(" m{i}:");
            if parts.is_empty() {
                out += " -";
            }
            for p in parts {
                let Some(p) = p else { out += " unread"; continue };
                let (place, link) = at(p);
                out += &format!(" {}x{}", p.corners, p.stride);
                if let Some((lo, hi)) = p.held {
                    out += &format!(" box {:.2},{:.2},{:.2}..{:.2},{:.2},{:.2}", lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]);
                }
                out += &match place {
                    Some((b, a, true)) => format!(" place {b:#x}:{a:#x}"),
                    Some((b, a, false)) => format!(" place ?{b:#x}:{a:#x}"),
                    None => " place -".into(),
                };
                out += &link.map_or(" link -".into(), |a| format!(" link {a:#x}"));
            }
        }
    }
    out
}

pub(super) fn command(m: &larp_mod_api::Mod, line: &str) -> Result<String, String> {
    let cmd = commands::parse(line)?;
    // Placement takes its lock before consulting the model state, never the reverse.
    let map_status = matches!(&cmd, Command::Status).then(crate::map_objects::headroom_status);
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if UNLOADING.load(Acquire) {
        return Err("unloading".into());
    }
    match cmd {
        Command::Status => {
            return Ok(format!(
                "models {} watch={} collision={} ({} model(s)) {:?} places={:?} {}{}{}{}{}{}{}",
                match (&s.active, s.from_server) {
                    (Some(_), true) => "on (the server's)",
                    (Some(_), false) => "on (yours)",
                    _ => "off",
                },
                s.observing,
                if collision::ON.load(Relaxed) { "on" } else { "off" },
                collision::count(),
                hook::counts(),
                slots::placed(),
                s.active.as_ref().map(|x| x.status()).unwrap_or_default(),
                served(&s),
                s.registration.status(),
                release_status(&s),
                pictures::status(),
                left_status(),
                map_status.as_deref().unwrap_or_default()
            ));
        }
        Command::Enable(false) => {
            // Your models still being read: no longer wanted.
            LOCAL_WANTED.store(0, Release);
            // The server's models in use: off means the server's too, or the tick would bring them
            // straight back.
            let server = s.from_server || s.registration.pending();
            off(&mut s)?;
            if server {
                s.server_off = true;
                return Ok("off for future loads, the server's too (models server on brings those back)".into());
            }
            return Ok("off for future loads".into());
        }
        Command::Find(_) => return Err("no proven name mapping; use models watch".into()),
        Command::Registered => {
            let base = crate::pool::title_at_hand().ok_or("the game isn't found")?;
            let all = slots::registered(base);
            let dir = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("no LOCALAPPDATA")?)
                .join("larp/mods-data/sixm/models");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let path = dir.join("registered.txt");
            let text: String = all.iter().map(|(k, kind, slot)| format!("{k:016x} {kind} {slot}\n")).collect();
            std::fs::write(&path, text).map_err(|e| e.to_string())?;
            return Ok(format!("{} models with a shape slot written to models/registered.txt", all.len()));
        }
        Command::Keys => return Ok(keys::report()),
        Command::Alpha(mode) => {
            if let Some(mode) = mode {
                materials::set_mode(mode);
            }
            return Ok(pictures::alpha_status());
        }
        Command::Levels(key) => {
            let base = crate::pool::title_at_hand().ok_or("the game isn't found")?;
            let drawable = match bounds::stock_drawable_state(base, key) {
                bounds::StockDrawable::Ready { drawable, .. } => drawable,
                bounds::StockDrawable::Loading => return Err(format!("model {key:#018x}: a drawable, not loaded (make one first, and wait for it)")),
                bounds::StockDrawable::OtherType => return Err(format!("model {key:#018x}: not a standalone drawable \
                    (a fragment or a dictionary's; info flags {:#04x})", bounds::info_flags(base, key).unwrap_or(0))),
                _ => return Err(format!("model {key:#018x}: not in the game's model table (yet)")),
            };
            let mut line = levels_report(key, &bounds::levels(drawable));
            line += &switch::text(switch::row(key));
            line += &switch::draw_text(switch::draw_row(key));
            if let Some((info, d)) = bounds::info_and_drawable(base, key) {
                line += &fields_text(&[("d+0x70", bounds::dwords(d + 0x70, 8)), ("info+0x40", bounds::dwords(info + 0x40, 20))]);
            }
            return Ok(line);
        }
        Command::Slot(key) => {
            let base = crate::pool::title_at_hand().ok_or("the game isn't found")?;
            return slots::slot_of(base, key)
                .map(|(kind, slot)| format!("model {key:#018x}: store kind {kind}, slot {slot}"))
                .ok_or_else(|| format!("model {key:#018x}: not in the model store"));
        }
        Command::Release(on) => {
            RELEASE_ON.store(on, Release);
            return Ok(format!("giving keys back {}{}", if on { "on" } else { "off" },
                if on { "" } else { ": keys stay registered until the game exits" }));
        }
        Command::Layers(on) => {
            key_stage::set_layers(on);
            return Ok(if on { "layers on: a resource that stops takes only its own models out" }
                else { "layers off: a resource that stops has all models staged again" }.into());
        }
        Command::Pinned(free) => {
            pictures::FREE_PINNED.store(free, Release);
            return Ok(format!("pictures a shape went away wearing: {}", if free { "given back after a while" } else { "kept until the game exits" }));
        }
        Command::Reclaim(on) => {
            collision::RECLAIM.store(on, Release);
            return Ok(format!("freeing the collision of keys given back {}; {}", if on { "on" } else { "off" }, collision::reclaim_status()));
        }
        Command::Collision(on) => {
            collision::ON.store(on, Release);
            return Ok(format!("collision from shapes {} for models not done yet", if on { "on" } else { "off" }));
        }
        Command::Grow(on) => {
            hook::GROW_ON.store(on, Release);
            return Ok(format!(
                "growing {} for future loads{}",
                if on { "on" } else { "off" },
                if on { "" } else { ": larger parts stay stock, others are fitted in place" }
            ));
        }
        Command::Server(on) => {
            s.server_off = !on;
            s.stuck = false;
            if !on && (s.from_server || s.registration.pending()) {
                off(&mut s)?;
            }
            if on {
                // Their server props are made again once the keys are registered ([`tick`]).
                let st = &mut *s;
                for (owner, _) in &st.served {
                    if !st.refreshed_owners.iter().any(|o| o == owner) {
                        st.refreshed_owners.push(owner.clone());
                    }
                }
            }
            DIRTY.store(true, Release);
            BUSY.store(true, Release);
            return Ok(format!("server models {}", if on { "on" } else { "off for future loads" }));
        }
        _ => {}
    }
    if !allowed(m) {
        return Err("free roam only".into());
    }
    if s.from_server || s.registration.pending() {
        return Err("the server's models are in use: models server off first".into());
    }
    if s.active.is_some() || s.observing {
        return Err("finish watch or use models off first".into());
    }
    let dir = m.data_dir().join("models");
    std::fs::create_dir_all(&dir).map_err(|_| "cannot create models folder")?;
    let msg = match cmd {
        Command::Watch(t) => {
            let w = Arc::new(Watch::new(t.0.into(), catalogue(&dir)?.1));
            hook::watch(Some(w.clone()))?;
            s.capture = Some(w);
            s.observing = true;
            "watching; stock only"
        }
        Command::Enable(true) => {
            // A watch that caught every listed block gives checked swaps; anything less (a first
            // watch before targets.json, a part not loaded while watching) fits on first sight.
            let captured = s.capture.as_ref().and_then(|w| {
                let mut x = Swaps::default();
                load(&dir, |p, st| {
                    x.add(p, st, w.get(st.target.vertices)?, w.get(st.target.indices)?).map_err(String::from)
                })
                .ok()
                .map(|()| Arc::new(x) as Arc<dyn Live>)
            });
            let a: Arc<dyn Live> = match captured {
                Some(x) => x,
                None => {
                    // Planning a large part takes a while: never on the game's thread.
                    plan_local(dir)?;
                    BUSY.store(true, Release);
                    return Ok("reading your models off the game's thread; they're used for loads once ready (see the log)".into());
                }
            };
            if !allowed(m) {
                return Err("left free roam".into());
            }
            hook::set(Some(a.clone() as Arc<dyn hook::Find>))?;
            s.active = Some(a);
            "enabled for loads from now on; keeps materials and extra streams"
        }
        _ => return Err("unknown command".into()),
    };
    BUSY.store(true, Release);
    Ok(msg.into())
}
/// The game was found, by a thread of its own ([`hook`]): the next tick tries again. Flags only:
/// the state is the game thread's.
pub(super) fn wake() {
    WOKEN.store(true, Release);
    DIRTY.store(true, Release);
    BUSY.store(true, Release);
}
static WOKEN: AtomicBool = AtomicBool::new(false);

pub(super) fn unloading() -> bool {
    UNLOADING.load(Acquire)
}
pub(super) fn tick(m: &larp_mod_api::Mod) {
    if !UNLOADING.load(Acquire) {
        if crate::low_fps::model_prepare_frame() {
            crate::low_fps::span("map_objects/stock_fit", stock_fit_tick);
        }
    }
    if !wants_tick() {
        return;
    }
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    begin_tick();
    crate::low_fps::span("map_objects/model_resource_ready", || take_ready(m, &mut s));
    crate::low_fps::span("map_objects/model_local_ready", || take_local(m, &mut s));
    if WOKEN.swap(false, AcqRel) {
        s.stuck = false;
    }
    let dirty = DIRTY.swap(false, AcqRel);
    let in_mode = allowed(m);
    let needs = in_mode && s.active.is_none() && !s.registration.pending() && !s.observing
        && !s.served.is_empty() && !s.server_off && !s.stuck;
    let ready = !(dirty || needs) || crate::low_fps::span("map_objects/model_refresh", || refresh(m, &mut s));
    if !ready {
        // Do not run stale queued registrations while old callbacks drain.
        // The old models are still in: take them out on a later tick.
        DIRTY.store(true, Release);
    }
    if !in_mode {
        if (s.active.is_some() || s.registration.pending()) && off(&mut s).is_err() {
            m.log("models: stop pending")
        }
    } else if s.observing && s.capture.as_ref().is_some_and(|w| w.expired()) {
        if hook::watch(None).is_err() {
            return;
        }
        s.observing = false;
        let path = m.data_dir().join("models").join(format!(
            "watch-{}.txt",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        ));
        if let Some(w) = &s.capture {
            use std::io::Write;
            match std::fs::File::create_new(path).and_then(|f| {
                let mut out = std::io::BufWriter::new(f);
                w.save(&mut out)?;
                out.flush()
            }) {
                Ok(()) => m.log("models: watch saved in models folder"),
                Err(_) => m.log("models: cannot save watch"),
            }
        }
    }
    if in_mode && ready && s.from_server && s.active.is_some() && s.registration.sweep(Instant::now()) {
        show(&mut s);
    }
    let mut refreshed_owners = Vec::new();
    if in_mode && ready && !s.server_off && !UNLOADING.load(Acquire) {
        let staging = s.registration.pending();
        crate::low_fps::span("own_models/key_stage", || key_stage::advance(m, &mut s));
        // The server's models just became active (every key made or failed): server props
        // placed before then are made again with them and their grown boxes.
        if s.from_server && s.active.is_some() {
            if staging && !s.registration.pending() {
                refreshed_owners = std::mem::take(&mut s.refreshed_owners);
            } else if staging && key_stage::layers_on() {
                // While others keep coming: each once its own keys are made.
                let st = &mut *s;
                refreshed_owners = st.registration.arrived(&mut st.refreshed_owners, Instant::now());
            }
        }
    }
    if gives_back(in_mode, ready, UNLOADING.load(Acquire), DIRTY.load(Acquire)) {
        crate::low_fps::span("own_models/give_back", || give_back(m, &mut s));
    }
    let active = (in_mode && ready && !UNLOADING.load(Acquire)).then(|| s.active.clone()).flatten();
    let routes = active.as_ref().and_then(|_| s.picture_routes.clone());
    let free_pictures = in_mode && ready && active.is_none() && !UNLOADING.load(Acquire);
    drop(s);
    if free_pictures {
        // No shapes of ours in use: only textures to give back.
        crate::low_fps::span("own_models/pictures", || pictures::tick(&[]));
    }
    if !refreshed_owners.is_empty() {
        crate::map_objects::recreate_server_props_for(&refreshed_owners);
    }
    if let Some(a) = active {
        if crate::low_fps::model_prepare_frame() {
            crate::low_fps::span("own_models/fit_bounds", || fit_bounds(m, &a));
        }
        if let Some(routes) = routes { crate::low_fps::span("own_models/pictures", || pictures::tick(&routes)); }
    }
    if let Some(line) = pictures::summary_due() {
        m.log(&format!("models: {line}"));
    }
}

/// Giving keys back ([`release`]): on unless `models release off` or `SIXM_KEEP_KEYS=1`.
static RELEASE_ON: std::sync::LazyLock<AtomicBool> =
    std::sync::LazyLock::new(|| AtomicBool::new(std::env::var_os("SIXM_KEEP_KEYS").is_none_or(|v| v != "1")));
/// The last give-back pass: at most one every [`release::EVERY`].
static LAST_GIVE_BACK: Mutex<Option<Instant>> = Mutex::new(None);

/// For `models status`: keys registered now, given back, the most at once.
fn release_status(s: &State) -> String {
    let (now, freed, peak) = keys::counts();
    let l = s.release.as_ref();
    format!("; keys registered now={now} freed={freed} peak={peak} (giving back {} {}, {} timed out, {} failed{})",
        l.map_or(0, release::Ledger::in_progress),
        if RELEASE_ON.load(Acquire) { "on" } else { "off" },
        l.map_or(0, |l| l.timeouts), l.map_or(0, |l| l.failures),
        if l.is_some_and(release::Ledger::stopped) { ", stopped for this session" }
        else if !keys::release_supported() { ", not on this build" } else { "" })
        + &Some(CENSUS.lock().unwrap_or_else(|e| e.into_inner()).2.clone()).filter(|c| !c.is_empty())
            .map_or(String::new(), |c| format!("; held: {c}"))
}

/// Sets and maps of model keys, which are hashes already: made anew at every give-back pass over
/// thousands of keys, so without the standard hasher's cost.
#[derive(Default)]
pub(super) struct KeyHasher(u64);
impl std::hash::Hasher for KeyHasher {
    fn finish(&self) -> u64 { self.0 }
    fn write(&mut self, bytes: &[u8]) { for b in bytes { self.write_u64(u64::from(*b)); } }
    fn write_u64(&mut self, n: u64) { self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x9E37_79B9_7F4A_7C15); }
}
type KeySet = std::collections::HashSet<u64, std::hash::BuildHasherDefault<KeyHasher>>;
pub(super) type KeyMap<T> = std::collections::HashMap<u64, T, std::hash::BuildHasherDefault<KeyHasher>>;

/// Gives back keys no running resource serves and nothing has an object of: see [`release`].
fn give_back(m: &larp_mod_api::Mod, s: &mut State) {
    let now = Instant::now();
    {
        let every = s.release.as_ref().map_or(release::EVERY, release::Ledger::every);
        let mut last = LAST_GIVE_BACK.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| now.duration_since(t) < every) { return; }
        *last = Some(now);
    }
    use frame_steps::{time, Step};
    let _all = frame_steps::Timed::new(Step::GiveBack);
    // Collision of keys given back a while ago, once nothing of the game holds it.
    time(Step::Reclaim, collision::reclaim);
    // While models are staged at once, which keys stay isn't known. Layers only add: what is served
    // is wanted ([`State::served`] below), so keys go back while a city streams by too.
    let settling = s.registration.pending() && !(key_stage::layers_on() && s.from_server && s.active.is_some());
    if !RELEASE_ON.load(Acquire) || settling || !keys::release_supported() { return; }
    let registered = keys::registered();
    if registered.is_empty() { return; }
    // Asked of the placer without waiting: busy, look again next time.
    let Some(in_play) = crate::map_objects::models_in_play() else { return };
    let elsewhere = MADE_ELSEWHERE.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
    // All of them once in one set: asked per key, every key left behind went through every layer of a
    // city, twice a pass, and with 1,900 waiting three a pass were given back.
    let mut wanted: KeySet = s.served.iter()
        .flat_map(|(_, parts)| parts.iter().filter_map(|row| row.3.map(|(key, _)| key)))
        .chain(s.declared_keys.values().flatten().copied())
        .chain(in_play).chain(elsewhere)
        .collect();
    if let Some(a) = &s.active { a.each_key(&mut |key| { wanted.insert(key); }); }
    let wanted = |key: u64| wanted.contains(&key);
    let ledger = s.release.get_or_insert_with(release::Ledger::default);
    ledger.needed = KEYS_NEEDED.load(Acquire);
    let due = ledger.due(&registered, &wanted, now);
    let due = ledger.ordered(due);
    let pass = ledger.pass();
    // The time a pass has is for giving back, not for finding out what.
    let begun = Instant::now();
    ledger.tally.passes += 1;
    ledger.tally.finding += begun - now;
    let mut freed = KeySet::default();
    for (key, action) in due {
        let step = Instant::now();
        if begun.elapsed() >= pass {
            if action == release::Action::Unload { ledger.postpone(key); }
            continue;
        }
        match action {
            release::Action::Unload => {
                ledger.tally.unloads += 1;
                // The last word on objects: the game's own, anywhere in the world.
                if crate::map_objects::object_anywhere(m, key) != Some(false) {
                    ledger.not_now(key, false, now);
                    continue;
                }
                let asked = time(Step::KeyUnload, || { pictures::unbind(key); keys::unload(key) });
                ledger.tally.unloading += step.elapsed();
                match asked {
                    Ok(keys::Unload::Gone) => ledger.looked(key, true, now),
                    Ok(keys::Unload::Asked) => ledger.looked(key, false, now),
                    Err(e) => {
                        m.log(&format!("models: {key:016x} can't be given back: {e}"));
                        ledger.not_now(key, true, now);
                    }
                }
            }
            release::Action::Look => {
                ledger.last_look = key;
                ledger.tally.looks += 1;
                let out = keys::shape_out(key);
                ledger.tally.unloading += step.elapsed();
                match out {
                    Ok(out) => ledger.looked(key, out, now),
                    Err(e) => {
                        m.log(&format!("models: {key:016x} can't be given back: {e}"));
                        ledger.not_now(key, true, now);
                    }
                }
            }
            release::Action::Free => match time(Step::KeyFree, || keys::free(key)) {
                Ok(keys::Freed::Yes(info)) => {
                    if !info {
                        // A cell kept is one fewer for every key made after: say so as it grows.
                        static KEPT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                        let n = KEPT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                        if n.is_power_of_two() {
                            m.log(&format!("models: {n} key(s) given back kept their model info cell"));
                        }
                    }
                    ledger.freed(key);
                    ledger.tally.frees += 1;
                    ledger.tally.freeing += step.elapsed();
                    freed.insert(key);
                }
                Ok(keys::Freed::Loaded) => ledger.looked(key, false, now),
                Err(e) => {
                    m.log(&format!("models: {key:016x} couldn't be given back: {e}"));
                    ledger.not_now(key, true, now);
                }
            },
        }
        if ledger.stopped() {
            m.log("models: giving keys back stopped for this session after repeated failures");
            break;
        }
    }
    let forgetting = Instant::now();
    forget_keys(&mut s.picture_routes, &freed);
    ledger.tally.forgetting += forgetting.elapsed();
    ledger.tally.work += begun.elapsed();
    // Why the keys still registered are: one line when it changes, at most every CENSUS_EVERY.
    let mut last = CENSUS.lock().unwrap_or_else(|e| e.into_inner());
    if last.0.is_some_and(|t| now.duration_since(t) < CENSUS_EVERY) { return; }
    let census = ledger.census(&registered, &wanted, now);
    if last.1 != Some(census) {
        let timed_out: Vec<u64> = ledger.timed_out().collect();
        let [cell, streamer, shared, unreadable, model] = keys::held_in(&timed_out);
        let (gone, kept) = keys::let_gone();
        let line = format!("{} registered: {census}; timed out held by: their model still loaded {model}, their \
            slot {cell} (shared with another slot {shared}), the streamer only {streamer}, unreadable {unreadable}; {}, {gone} model(s) let go, {kept} time(s) one was still used; {}; {}",
            registered.len(), std::mem::take(&mut ledger.tally), keys::free_steps(), collision::reclaim_status());
        m.log(&format!("models: keys held: {line}"));
        *last = (Some(now), Some(census), line);
    }
}

/// The last census of held keys ([`give_back`]): when, what, its line.
static CENSUS: Mutex<(Option<Instant>, Option<release::Census>, String)> = Mutex::new((None, None, String::new()));
const CENSUS_EVERY: Duration = Duration::from_secs(10);

/// How often keys go back, for the streaming simulator.
#[cfg(test)]
pub(crate) const GIVE_EVERY: Duration = release::EVERY;
#[cfg(test)]
pub(crate) const GIVE_EVERY_BEHIND: Duration = release::EVERY_BEHIND;

/// What we kept about a key that was given back: its picture route, its grown shapes.
/// All keys of a pass at once: the routes are one list of a whole city's, copied when shared, and
/// going through it was part of every single give-back.
fn forget_keys(routes: &mut Option<Arc<Vec<pictures::Route>>>, keys: &KeySet) {
    if keys.is_empty() { return; }
    if let Some(r) = routes.as_mut().filter(|r| r.iter().any(|x| keys.contains(&x.0))) {
        Arc::make_mut(r).retain(|x| !keys.contains(&x.0));
    }
    KEPT.lock().unwrap_or_else(|e| e.into_inner()).retain(|k, _| !keys.contains(k));
    for &key in keys {
        mesh_bound::forget(key);
        collision::forget(key);
    }
}

/// Budget the background sweep. The placement path has its own existing per-look admission cap
/// and uses the same per-drawable cache, but only its complete fits ([`FitUse::Place`]). Both
/// stop a fit's walk at their deadline ([`FIT_SLICE`]); the next call goes on where it stopped.
const FIT_PROBES: usize = 24;
const FIT_WRITES: usize = 16;
const FIT_SLICE: std::time::Duration = std::time::Duration::from_micros(850);
const FIT_LONG_SLICE: std::time::Duration = std::time::Duration::from_micros(1500);
const FIT_LONG_WRITES: usize = FIT_PROBES;
const FIT_RECHECK: std::time::Duration = std::time::Duration::from_millis(500);
/// How long a region found writable stands for writes of a fit without being asked again.
const REGIONS_FOR: std::time::Duration = std::time::Duration::from_secs(2);

struct Memo<T> {
    binding: T,
    shapes: Vec<usize>,
    result: Arc<bounds::Fitted>,
    retry_at: Option<Instant>,
    /// A walk stopped at its deadline: gone on with by the next fit of the same drawable and shapes.
    paused: Option<Box<bounds::Progress>>,
}
impl<T: PartialEq> Memo<T> {
    /// Made for this drawable and this set of shapes.
    fn same(&self, binding: &T, shapes: &[usize]) -> bool {
        self.binding == *binding && self.shapes == shapes
    }
    /// Whether it may stand for a fresh fit for this use.
    fn reusable(&self, use_: FitUse, now: Instant) -> bool {
        self.paused.is_none()
            && (settled(&self.result) || (use_ == FitUse::Sweep && self.retry_at.is_some_and(|at| now < at)))
    }
}

/// A fit that stands for later ones: complete, and every box it needed grown is grown (none left
/// as it was because the model was in the world).
fn settled(f: &bounds::Fitted) -> bool {
    f.complete && f.unwritten == 0
}

/// Who asks for a fit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FitUse {
    /// The background sweep: a partial fit is not tried again before its retry time.
    Sweep,
    /// Right before a map object is made: a partial fit never stands for a fresh one (a part
    /// still streaming in when it was made may be in now), and a complete one only while the
    /// model's boxes still hold it.
    Place,
}

/// What [`memo_fit`] gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Got {
    /// The memo, as it stands.
    Kept,
    /// A walk to its end, now.
    Fitted,
    /// A walk stopped at its deadline: partial, gone on with next time.
    Paused,
}

/// The memo of `key` for this `use_`, or a fit, which is remembered: a complete one for both
/// uses, a partial one only to keep the sweep off it until its retry time, a paused one to go on
/// from. `holds` checks a complete memo against the game's boxes before it is reused.
#[allow(clippy::too_many_arguments)]
fn memo_fit<T: Copy + PartialEq>(
    entries: &mut std::collections::HashMap<u64, Memo<T>>, key: u64, binding: Option<T>, shapes: Vec<usize>,
    now: Instant, use_: FitUse, holds: impl FnOnce(&bounds::Fitted) -> bool,
    fit: impl FnOnce(T, Option<Box<bounds::Progress>>) -> bounds::Fit,
) -> Option<(Arc<bounds::Fitted>, Got)> {
    let Some(binding) = binding.filter(|_| !shapes.is_empty()) else {
        // An observed unload must invalidate even if the next load reuses the address.
        entries.remove(&key);
        return None;
    };
    let mut from = None;
    if let Some(e) = entries.get_mut(&key).filter(|e| e.same(&binding, &shapes)) {
        if e.reusable(use_, now) && (!settled(&e.result) || holds(&e.result)) {
            return Some((e.result.clone(), Got::Kept));
        }
        from = e.paused.take();
    }
    let (result, paused, got) = match fit(binding, from) {
        bounds::Fit::Done(f) => (f, None, Got::Fitted),
        bounds::Fit::Paused(p) => (p.found(), Some(p), Got::Paused),
    };
    let result = Arc::new(result);
    let retry_at = (!settled(&result) && paused.is_none()).then_some(now + FIT_RECHECK);
    entries.insert(key, Memo { binding, shapes, result: result.clone(), retry_at, paused });
    Some((result, got))
}

#[derive(Default)]
struct FitCache {
    source: Option<std::sync::Weak<dyn Live>>,
    keys: Option<Arc<[u64]>>,
    cursor: usize,
    next_pass: Option<Instant>,
    /// A model whose walk stopped at the last deadline: the next slice goes on with it first.
    again: Option<u64>,
    entries: std::collections::HashMap<u64, Memo<bounds::Binding>>,
    no_shapes: std::collections::HashSet<u64>,
    requested: std::collections::VecDeque<u64>,
    priority: std::collections::VecDeque<u64>,
    queued: std::collections::HashSet<u64>,
    /// Regions found writable for fits, asked again after [`REGIONS_FOR`] or any failed check:
    /// a model's boxes sit in a few heap regions, so a walk asks about each once, not each box.
    regions: key_budget::Regions,
    regions_since: Option<Instant>,
}

impl FitCache {
    fn plan(&mut self, source: &Arc<dyn Live>) {
        if !self.source.as_ref().and_then(std::sync::Weak::upgrade).is_some_and(|old| Arc::ptr_eq(&old, source)) {
            *self = Self { source: Some(Arc::downgrade(source)), ..Self::default() };
        }
    }

    fn follow(&mut self, keys: Arc<[u64]>) {
        if !self.keys.as_ref().is_some_and(|old| Arc::ptr_eq(old, &keys)) {
            self.entries.retain(|key, _| keys.binary_search(key).is_ok());
            self.no_shapes.retain(|key| keys.binary_search(key).is_ok());
            self.keys = Some(keys);
            self.cursor = 0;
            self.next_pass = None;
            self.again = None;
            if let Some(keys) = &self.keys {
                self.priority.retain(|key| keys.binary_search(key).is_ok());
                self.requested.retain(|key| keys.binary_search(key).is_ok());
                self.queued.retain(|key| keys.binary_search(key).is_ok());
            }
        }
    }

    fn request(&mut self, key: u64) {
        if self.queued.insert(key) { self.requested.push_back(key); }
    }

    fn next(&mut self, now: Instant) -> Option<u64> {
        if let Some(key) = self.again.take() { return Some(key); }
        // A loaded placement/preparation miss has already passed the
        // stream check. Consume it before speculative cell snapshots, which
        // are republished every look and may still be waiting on drawables.
        if let Some(key) = self.requested.pop_front() {
            self.queued.remove(&key);
            self.priority.retain(|&k| k != key);
            return Some(key);
        }
        if let Some(key) = self.priority.pop_front() { return Some(key); }
        if self.next_pass.is_some_and(|at| now < at) { return None; }
        let keys = self.keys.as_ref()?;
        let key = *keys.get(self.cursor)?;
        self.cursor += 1;
        if self.cursor == keys.len() {
            self.cursor = 0;
            self.next_pass = Some(now + FIT_RECHECK);
        }
        Some(key)
    }

    /// Up to [`FIT_PROBES`] models and [`FIT_WRITES`] fits, until `spent`. `check` says whether
    /// it fitted (`Got::Fitted` or `Got::Paused`); a paused model is the next slice's first.
    #[cfg(test)]
    fn slice(&mut self, now: Instant, spent: impl FnMut() -> bool, check: impl FnMut(&mut Self, u64) -> Option<Got>) {
        self.slice_with(now, FIT_WRITES, spent, check);
    }

    fn slice_with(&mut self, now: Instant, writes: usize, mut spent: impl FnMut() -> bool, mut check: impl FnMut(&mut Self, u64) -> Option<Got>) {
        let mut fits = 0;
        for _ in 0..FIT_PROBES {
            if fits >= writes || spent() { break; }
            let Some(key) = self.next(now) else { break; };
            match check(self, key) {
                Some(Got::Paused) => { self.again = Some(key); break; }
                Some(Got::Fitted) => fits += 1,
                _ => {}
            }
        }
    }

}

/// Whether `len` bytes at `at` may be written, from the kept `regions` where they cover it (kept
/// since `since`, for at most [`REGIONS_FOR`]); a region not kept is asked about with `query`.
fn region_writable(regions: &mut key_budget::Regions, since: &mut Option<Instant>, at: usize, len: usize, now: Instant,
    query: impl FnMut(usize) -> Option<key_budget::Region>) -> bool {
    if since.is_none_or(|t| now.saturating_duration_since(t) >= REGIONS_FOR) {
        regions.clear();
        *since = Some(now);
    }
    regions.check_where(at, len, false, query)
}

static FITS: std::sync::LazyLock<Mutex<FitCache>> = std::sync::LazyLock::new(|| Mutex::new(FitCache::default()));

/// The map look replaces this bounded, distance-ranked snapshot. It never takes the fit lock
/// while the sweep has it: an old snapshot can be consumed or replaced on the next look.
pub(crate) fn priority_fits(keys: &[u64]) {
    if let Ok(mut cache) = FITS.try_lock() {
        cache.priority.clear();
        cache.priority.extend(keys.iter().take(120).copied());
    }
}

/// `in_world`: whether the model has an object in the world, asked only when a fit is made (the
/// boxes of one that has are looked at, never written: [`bounds::Touch`]).
#[allow(clippy::too_many_arguments)]
fn fit_cached(
    cache: &mut FitCache, a: &dyn Live, base: usize, key: u64, now: Instant, use_: FitUse, spent: &dyn Fn() -> bool,
    in_world: &mut dyn FnMut() -> bool,
) -> Option<(Arc<bounds::Fitted>, Got)> {
    let wanted = wanted(a, key);
    // No shapes: no model reads either.
    let binding = if wanted.shapes.is_empty() {
        if wanted.pending == 0 && !is_keyed(key) { cache.no_shapes.insert(key); }
        None
    } else {
        cache.no_shapes.remove(&key);
        bounds::binding(base, key)
    };
    // What it was fitted for, by the shapes' contents (a kept copy is the same shape) and its
    // parts still to come: one coming in is a new set.
    let ids = wanted.shapes.iter().map(bounds::Shape::id).chain([wanted.pending]).collect();
    let FitCache { entries, regions, regions_since, .. } = cache;
    let mut writing = false;
    let got = memo_fit(entries, key, binding, ids, now, use_, bounds::still_holds, |binding, from| {
        let mut writable = |at: usize, len: usize| region_writable(regions, regions_since, at, len, Instant::now(), hook::query_region);
        writing = !in_world();
        let touch = if writing { bounds::Touch::Write(&mut writable) } else { bounds::Touch::Look };
        bounds::fit(base, key, binding, &wanted, from, touch, spent)
    });
    // A model of levels of its own key, fitted whole with no object yet: its distances too, on
    // its own drawable (still the key's), as its boxes were.
    // How far its objects are drawn, on its own info (objects take it when they are made).
    if let Some((f, Got::Fitted)) = &got
        && writing && f.complete && is_keyed(key)
        && binding.is_some_and(|b| b.drawable == f.drawable && b.info == f.info)
    {
        let mut writable = |at: usize, len: usize| region_writable(regions, regions_since, at, len, Instant::now(), hook::query_region);
        if let Some(want) = switch::wanted(key) { let _ = switch::write(key, f.drawable, want, &mut writable); }
        if let Some(want) = switch::wanted_draw(key) { let _ = switch::write_draw(key, f.info, want, &mut writable); }
    }
    got
}

/// Models something other than the map placer made an object of ([`object_made`]): in the world
/// from then on, as far as fits go.
static MADE_ELSEWHERE: Mutex<Option<std::collections::HashSet<u64>>> = Mutex::new(None);

/// An object of `model` is being made by code other than the map placer: its boxes are never
/// written again (the title's jobs may be reading them whenever).
pub(crate) fn object_made(model: u64) {
    MADE_ELSEWHERE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(model);
}

/// Whether model `key` may have an object in the world, as far as anyone can tell: a stock
/// model always may (the game places its own, from its streaming threads); a model of its own key
/// when one was made elsewhere, the map placer has one in play (`placed`), or the game finds one
/// anywhere (or can't say).
fn in_world(m: &larp_mod_api::Mod, key: u64, placed: impl FnOnce() -> bool) -> bool {
    world_says(key, || MADE_ELSEWHERE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|s| s.contains(&key)),
        placed, || crate::map_objects::object_anywhere(m, key))
}

/// [`in_world`], from what each one says, asked in that order and only as far as needed.
fn world_says(key: u64, elsewhere: impl FnOnce() -> bool, placed: impl FnOnce() -> bool,
    anywhere: impl FnOnce() -> Option<bool>) -> bool {
    !is_keyed(key) || elsewhere() || placed() || anywhere() != Some(false)
}

/// Fits that left boxes as they were because the model was in the world: how many, which models.
static LEFT_FITS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static LEFT_MODELS: Mutex<Option<std::collections::HashSet<u64>>> = Mutex::new(None);

/// Counts (and says, once a model) a fit whose model was in the world and needed a box grown.
fn note_left(m: &larp_mod_api::Mod, key: u64, f: &bounds::Fitted) {
    if f.unwritten == 0 { return; }
    LEFT_FITS.fetch_add(1, Relaxed);
    if LEFT_MODELS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(key) {
        m.log(&format!("models: {key:016x} is in the world: {} box(es) left as they are until it has no object \
            (a grown part came in after its first object)", f.unwritten));
    }
}

/// What kept a model's fits from being complete, said once a model and reason: an incomplete
/// fit never lets its object be made ([`settle_fit`]), and nothing else says so.
static SHORT_SAID: Mutex<Option<std::collections::HashSet<(u64, String)>>> = Mutex::new(None);

fn note_short(m: &larp_mod_api::Mod, key: u64, f: &bounds::Fitted) {
    if let Some(line) = short_line(&SHORT_SAID, key, f) { m.log(&line); }
}

/// The line for a fit that found grown parts and is not complete, the first time this model gives
/// this reason (at most 4096 kept).
fn short_line(said: &Mutex<Option<std::collections::HashSet<(u64, String)>>>, key: u64, f: &bounds::Fitted)
    -> Option<String> {
    if f.complete || f.parts == 0 { return None; }
    let why = f.why.clone().unwrap_or_else(|| "unknown".to_owned());
    let mut said = said.lock().unwrap_or_else(|e| e.into_inner());
    let said = said.get_or_insert_default();
    if said.len() >= 4096 || !said.insert((key, why.clone())) { return None; }
    Some(format!("models: {key:016x} fit not complete ({} grown part(s)): {why}; no object is made of it until it is",
        f.parts))
}

/// For `models status`.
fn left_status() -> String {
    let models = LEFT_MODELS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map_or(0, |s| s.len());
    format!(" boxes-left-in-world={models} model(s), {} fit(s)", LEFT_FITS.load(Relaxed))
}

fn fit_bounds(m: &larp_mod_api::Mod, a: &Arc<dyn Live>) {
    let Some(keys) = crate::map_objects::models() else { return; };
    let Some(base) = (!keys.is_empty()).then(crate::pool::title_at_hand).flatten() else { return };
    let begin = Instant::now();
    let left = crate::low_fps::map_work_left(begin);
    if left.is_zero() { return; }
    // The map placer's models in play, read once a tick and only when a fit is made.
    let mut placed: Option<Option<std::collections::HashSet<u64>>> = None;
    let Ok(mut cache) = FITS.try_lock() else { return; };
    cache.plan(a);
    cache.follow(keys);
    let backlog = cache.priority.len().saturating_add(cache.requested.len());
    let (slice, writes) = if backlog >= FIT_PROBES && left >= FIT_LONG_SLICE + FIT_SLICE {
        (FIT_LONG_SLICE, FIT_LONG_WRITES)
    } else { (FIT_SLICE, FIT_WRITES) };
    let slice = if crate::low_fps::held() { slice * 3 } else { slice };
    let spent = || begin.elapsed() >= slice.min(left);
    cache.slice_with(begin, writes, spent, |cache, key| {
        crate::low_fps::note_model_fit_started();
        // A busy placer (it can't be asked now) counts as having one.
        let mut live = || in_world(m, key, || placed.get_or_insert_with(crate::map_objects::models_in_play)
            .as_ref().is_none_or(|s| s.contains(&key)));
        let (f, got) = crate::low_fps::span("map_objects/fit", ||
            fit_cached(cache, a.as_ref(), base, key, begin, FitUse::Sweep, &spent, &mut live))?;
        if got == Got::Fitted && (f.info_grew || f.drawable_grew || f.buffer_grew) {
            m.log(&format!("models: {key:016x} loaded: {} grown part(s), its boxes grown to hold them", f.parts));
        }
        if got == Got::Fitted { note_left(m, key, &f); }
        if got == Got::Fitted { note_short(m, key, &f); }
        Some(got)
    });
    crate::low_fps::fit_queue_len(cache.priority.len().saturating_add(cache.requested.len()) + usize::from(cache.again.is_some()));
    crate::low_fps::note_map_over_budget(m);
}

#[cfg(test)]
mod fit_cache_tests {
    use super::*;

    /// An incomplete fit is said once a model and reason; complete ones and ones that found no
    /// grown part are not.
    #[test]
    fn an_incomplete_fit_is_said_once_a_reason() {
        let said = Mutex::new(None);
        let short = |why: &str| bounds::Fitted { parts: 4, why: Some(why.to_owned()), ..fitted(4, false) };
        let line = short_line(&said, 0x5a5a_dd03_1de0_c62b, &short("1 of 4 shape(s) found, 0 part(s) still to come"));
        assert_eq!(line.as_deref(), Some("models: 5a5add031de0c62b fit not complete (4 grown part(s)): \
            1 of 4 shape(s) found, 0 part(s) still to come; no object is made of it until it is"));
        assert_eq!(short_line(&said, 0x5a5a_dd03_1de0_c62b, &short("1 of 4 shape(s) found, 0 part(s) still to come")), None);
        assert!(short_line(&said, 0x5a5a_dd03_1de0_c62b, &short("a part unread")).is_some());
        assert!(short_line(&said, 1, &short("a part unread")).is_some());
        assert_eq!(short_line(&said, 2, &fitted(4, true)), None);
        assert_eq!(short_line(&said, 2, &fitted(0, false)), None);
    }

    fn fitted(parts: usize, complete: bool) -> bounds::Fitted {
        bounds::Fitted { parts, complete, info: 1, drawable: 2, ..Default::default() }
    }
    fn done(f: bounds::Fitted) -> impl FnOnce(u64, Option<Box<bounds::Progress>>) -> bounds::Fit {
        move |_, _| bounds::Fit::Done(f)
    }
    fn never(_: u64, _: Option<Box<bounds::Progress>>) -> bounds::Fit {
        unreachable!("the memo stands: no fit")
    }

    #[test]
    fn placement_requests_are_unique_and_precede_the_background_cursor() {
        let now = Instant::now();
        let mut cache = FitCache::default();
        cache.follow((0..3000).collect::<Vec<_>>().into());
        cache.request(2999);
        cache.request(2999);
        assert_eq!(cache.next(now), Some(2999));
        assert_eq!(cache.next(now), Some(0));
    }

    #[test]
    fn loaded_fit_misses_precede_republished_cold_candidates() {
        let mut cache = FitCache::default();
        let now = Instant::now();
        cache.follow((0..10).collect::<Vec<_>>().into());
        cache.priority.extend([2, 3, 4]);
        cache.request(4);
        cache.request(8);
        assert_eq!(cache.next(now), Some(4));
        assert_eq!(cache.next(now), Some(8));
        assert_eq!(cache.next(now), Some(2));
        assert_eq!(cache.next(now), Some(3));
        assert_eq!(cache.next(now), Some(0), "a loaded request leaves no duplicate snapshot entry");
    }

    #[test]
    fn unchanged_3000_drawables_do_not_fit_again() {
        let now = Instant::now();
        let entries: Vec<_> = (0..3000).map(|i| Memo {
            binding: (i, i + 3000), shapes: vec![i + 6000],
            result: Arc::new(fitted(1, true)), retry_at: None, paused: None,
        }).collect();
        let hit = |e: &Memo<(usize, usize)>, b, s: usize, u| e.same(&b, &[s]) && e.reusable(u, now);
        assert!(entries.iter().enumerate().all(|(i, e)| hit(e, (i, i + 3000), i + 6000, FitUse::Sweep)));
        assert!(entries.iter().enumerate().all(|(i, e)| hit(e, (i, i + 3000), i + 6000, FitUse::Place)));
        assert!(!hit(&entries[0], (0, 4000), 6000, FitUse::Sweep));
        assert!(!hit(&entries[0], (0, 3000), 7000, FitUse::Sweep));
        let reloaded = Memo { binding: (0, 4000), shapes: vec![6000], result: entries[0].result.clone(), retry_at: None, paused: None };
        assert!(hit(&reloaded, (0, 4000), 6000, FitUse::Sweep));
    }

    #[test]
    fn placement_never_reuses_a_partial_fit() {
        let now = Instant::now();
        let mut entries = std::collections::HashMap::new();
        let fits = std::cell::Cell::new(0);
        let fit = |f: bounds::Fitted| { let fits = &fits; move |_, _| { fits.set(fits.get() + 1); bounds::Fit::Done(f) } };
        // The sweep sees one grown part while the other still streams in: partial.
        let (f, got) = memo_fit(&mut entries, 7, Some(1u64), vec![9, 10], now, FitUse::Sweep, |_| true, fit(fitted(1, false))).unwrap();
        assert!(got == Got::Fitted && !f.complete && fits.get() == 1);
        // The sweep leaves it until its retry time...
        assert_eq!(memo_fit(&mut entries, 7, Some(1), vec![9, 10], now, FitUse::Sweep, |_| true, never).unwrap().1, Got::Kept);
        // ...but placement, right away and with the same drawable and shapes, fits afresh,
        // however often it asks while the fit stays partial.
        for _ in 0..3 {
            let (f, got) = memo_fit(&mut entries, 7, Some(1), vec![9, 10], now, FitUse::Place, |_| true, fit(fitted(1, false))).unwrap();
            assert!(got == Got::Fitted && !f.complete);
        }
        assert_eq!(fits.get(), 4);
        // Placement's own partial fit is no more reusable than the sweep's.
        assert!(!entries[&7].reusable(FitUse::Place, now));
    }

    #[test]
    fn a_part_ready_later_is_picked_up_by_placement() {
        let now = Instant::now();
        let mut entries = std::collections::HashMap::new();
        memo_fit(&mut entries, 7, Some(1u64), vec![9, 10], now, FitUse::Sweep, |_| true, done(fitted(1, false)));
        // The second part is in now: placement finds both, and the fit is complete.
        let (f, got) = memo_fit(&mut entries, 7, Some(1), vec![9, 10], now, FitUse::Place, |_| true, done(fitted(2, true))).unwrap();
        assert!(got == Got::Fitted && f.complete && f.parts == 2);
        // Complete: it stands for the next placement and the sweep, with no fit...
        for use_ in [FitUse::Place, FitUse::Sweep] {
            let (f, got) = memo_fit(&mut entries, 7, Some(1), vec![9, 10], now, use_, |_| true, never).unwrap();
            assert!(got == Got::Kept && f.parts == 2);
        }
        // ...while the model's boxes still hold it: not after a reload put the stock box back.
        assert_eq!(memo_fit(&mut entries, 7, Some(1), vec![9, 10], now, FitUse::Place, |_| false, done(fitted(2, true))).unwrap().1, Got::Fitted);
        // Another drawable, or another set of shapes: fitted again; unloaded: forgotten.
        assert_eq!(memo_fit(&mut entries, 7, Some(2), vec![9, 10], now, FitUse::Place, |_| true, done(fitted(2, true))).unwrap().1, Got::Fitted);
        assert_eq!(memo_fit(&mut entries, 7, Some(2), vec![9, 11], now, FitUse::Place, |_| true, done(fitted(2, true))).unwrap().1, Got::Fitted);
        assert!(memo_fit(&mut entries, 7, None, vec![9, 11], now, FitUse::Place, |_| true, never).is_none());
        assert!(entries.is_empty());
    }

    /// Placement as `fit_model` decides it: a fresh fit that found grown parts but not all of them
    /// makes no object and installs no collision; once every part is in, both happen.
    #[test]
    fn placement_waits_for_every_part_before_the_object_and_its_collision() {
        let now = Instant::now();
        let mut entries = std::collections::HashMap::new();
        let installs = std::cell::Cell::new(0);
        let mut place = |f: bounds::Fitted, still: bool| {
            let (f, _) = memo_fit(&mut entries, 7, Some(1u64), vec![9, 10, 1], now, FitUse::Place, |_| true, done(f)).unwrap();
            settle_fit(Some(&f), |_| still, |_| installs.set(installs.get() + 1))
        };
        // One part of two in (or every published one found while a declared one is still to
        // come): positive and fresh, still not made.
        assert_eq!(place(fitted(1, false), true), ModelFit::NotYet);
        assert_eq!(place(fitted(1, false), true), ModelFit::NotYet);
        assert_eq!(installs.get(), 0, "no collision from a partial fit");
        // Complete but the model went away meanwhile: not made either.
        assert_eq!(place(fitted(2, true), false), ModelFit::NotYet);
        assert_eq!(installs.get(), 0);
        // Every part in: made, its collision installed.
        assert_eq!(place(fitted(2, true), true), ModelFit::Grown);
        assert_eq!(installs.get(), 1);
        // A stock model walked whole, no grown part: made as it is; nothing found: stock.
        assert_eq!(settle_fit(Some(&fitted(0, true)), |_| true, |_| panic!("no collision for stock")), ModelFit::Stock);
        assert_eq!(settle_fit(None, |_| true, |_| panic!("no collision for stock")), ModelFit::Stock);
        assert_eq!(settle_fit(Some(&fitted(0, false)), |_| true, |_| panic!()), ModelFit::NotYet);
    }

    /// A walk stopped at its deadline is gone on with, from where it stopped, first thing in the
    /// next slice; placement never takes it for a fit.
    #[test]
    fn a_paused_walk_goes_on_first_next_tick() {
        let now = Instant::now();
        let mut cache = FitCache::default();
        cache.follow((0..(FIT_PROBES as u64 + 2)).collect::<Vec<u64>>().into());
        let mut entries = std::collections::HashMap::new();
        let paused = || bounds::Fit::Paused(Box::default());
        let mut order = Vec::new();
        cache.slice(now, || false, |_, key| {
            order.push(key);
            Some(memo_fit(&mut entries, key, Some(key), vec![1], now, FitUse::Sweep, |_| true,
                |_, from| { assert!(from.is_none()); if key == 1 { paused() } else { bounds::Fit::Done(fitted(0, true)) } })?.1)
        });
        assert_eq!(order, [0, 1], "a paused walk ends the slice");
        assert!(!entries[&1].result.complete);
        // Placement asks meanwhile: it goes on from the pause too, never takes it as done.
        let (_, got) = memo_fit(&mut entries, 1, Some(1), vec![1], now, FitUse::Place, |_| true, |_, from| {
            assert!(from.is_some(), "placement goes on with the paused walk");
            paused()
        }).unwrap();
        assert_eq!(got, Got::Paused);
        order.clear();
        cache.slice(now, || false, |_, key| {
            order.push(key);
            Some(memo_fit(&mut entries, key, Some(key), vec![1], now, FitUse::Sweep, |_| true, |_, from| {
                assert_eq!(from.is_some(), key == 1);
                bounds::Fit::Done(fitted(0, true))
            })?.1)
        });
        assert!(order.iter().copied().eq(1..=FIT_WRITES as u64), "the paused one first, then on from the cursor");
        assert!(entries[&1].result.complete && entries[&1].paused.is_none());
    }

    #[test]
    fn cursor_keeps_its_place_across_budgeted_ticks() {
        let now = Instant::now();
        let mut cache = FitCache::default();
        cache.follow((0..3000).collect::<Vec<_>>().into());
        let mut seen = Vec::new();
        // A burst of misses gets just the configured fit slice; if the
        // clock budget is already spent, no next key is consumed.
        cache.slice(now, || false, |_, key| { seen.push(key); Some(Got::Fitted) });
        assert!(seen.iter().copied().eq(0..FIT_WRITES as u64));
        cache.slice(now, || true, |_, _| panic!("budget had expired"));
        cache.slice(now, || false, |_, key| { seen.push(key); Some(Got::Kept) });
        assert_eq!(seen.len(), FIT_WRITES + FIT_PROBES);
        assert_eq!(seen[FIT_WRITES], FIT_WRITES as u64);
        while seen.len() < 3000 {
            cache.slice(now, || false, |_, key| { seen.push(key); None });
        }
        assert!(seen.iter().copied().eq(0..3000));
        assert_eq!(cache.next(now), None);
        assert_eq!(cache.next(now + FIT_RECHECK), Some(0));
    }

    /// 3000 placed models through the real sweep and memo: no slice does more than its budget,
    /// a pass fits each model once, and once all are complete a whole pass fits none.
    #[test]
    fn the_sweep_stays_in_budget_over_3000_models() {
        for complete in [true, false] {
            let start = Instant::now();
            let mut cache = FitCache::default();
            let mut entries = std::collections::HashMap::new();
            cache.follow((0..3000).collect::<Vec<u64>>().into());
            let mut fitted_keys = Vec::new();
            let mut slices = 0;
            let mut pass = |cache: &mut FitCache, now: Instant, fitted_keys: &mut Vec<u64>| {
                let mut probes = 0;
                loop {
                    let (mut fits, before) = (0, probes);
                    cache.slice(now, || false, |_, key| {
                        probes += 1;
                        let (_, got) = memo_fit(&mut entries, key, Some(key), vec![key as usize], now, FitUse::Sweep,
                            |_| true, done(fitted(1, complete)))?;
                        if got == Got::Fitted { fits += 1; fitted_keys.push(key); }
                        Some(got)
                    });
                    assert!(fits <= FIT_WRITES && probes - before <= FIT_PROBES);
                    slices += 1;
                    assert!(slices < 100_000, "the sweep never ends a pass");
                    if probes == before { return probes; }
                }
            };
            assert_eq!(pass(&mut cache, start, &mut fitted_keys), 3000);
            assert!(fitted_keys.iter().copied().eq(0..3000), "each model fitted once in the first pass");
            // Before the recheck time nothing at all is looked at.
            let mut nothing = Vec::new();
            assert_eq!(pass(&mut cache, start, &mut nothing), 0);
            // The next pass: complete fits stand (no work); partial ones are tried again,
            // still at most FIT_WRITES a slice.
            let later = start + FIT_RECHECK + FIT_RECHECK;
            let mut again = Vec::new();
            assert_eq!(pass(&mut cache, later, &mut again), 3000);
            assert_eq!(again.len(), if complete { 0 } else { 3000 });
        }
    }

    /// Who says a model is in the world: any stock model; a model of its own key once made
    /// elsewhere, while the placer has one, or when the game finds one or can't say.
    #[test]
    fn a_model_is_in_the_world_unless_every_sign_says_not() {
        let keyed = 0x5a5a_0000_0000_0001;
        let ask = |e, p, a: Option<bool>| world_says(keyed, || e, || p, || a);
        assert!(!ask(false, false, Some(false)));
        assert!(ask(true, false, Some(false)) && ask(false, true, Some(false)) && ask(false, false, Some(true)));
        assert!(ask(false, false, None), "the game couldn't say: in the world");
        assert!(world_says(0x1234, || panic!(), || panic!(), || panic!()), "a stock model always is, nothing asked");
    }

    /// A model's boxes are grown before its first object; a grown part that comes in while it
    /// is in the world is reported and left, and grown once it has no object again.
    #[test]
    fn boxes_grow_only_while_a_model_has_no_object() {
        let now = Instant::now();
        let mut entries = std::collections::HashMap::new();
        // What a fit does with the model in the world or not: written, or left (and counted).
        let fit = |live: bool, parts: usize| move |_, _| bounds::Fit::Done(bounds::Fitted {
            unwritten: if live { 1 } else { 0 }, ..fitted(parts, true) });
        let mut place = |shapes: Vec<usize>, live: bool, parts: usize| {
            let (f, got) = memo_fit(&mut entries, 7, Some(1u64), shapes, now, FitUse::Place, |_| true, fit(live, parts)).unwrap();
            (settle_fit(Some(&f), |_| true, |_| {}), f.unwritten, got)
        };
        // Before its first object: grown, and that fit stands for the next objects.
        assert_eq!(place(vec![9, 0], false, 1), (ModelFit::Grown, 0, Got::Fitted));
        assert_eq!(place(vec![9, 0], true, 1), (ModelFit::Grown, 0, Got::Kept));
        // A second grown part comes in while it has objects: looked at, left, said; the object is
        // still made (it's a matter of culling), and the fit is not kept.
        assert_eq!(place(vec![9, 10, 0], true, 2), (ModelFit::Grown, 1, Got::Fitted));
        assert!(!entries[&7].reusable(FitUse::Place, now) && !entries[&7].reusable(FitUse::Sweep, now + FIT_RECHECK));
        // The sweep tries again after its retry time; with no object by then, it grows them.
        let (f, got) = memo_fit(&mut entries, 7, Some(1), vec![9, 10, 0], now + FIT_RECHECK, FitUse::Sweep, |_| true, fit(false, 2)).unwrap();
        assert!(got == Got::Fitted && settled(&f));
    }

    /// Regions found writable are kept for a while and asked about again after it.
    #[test]
    fn writable_regions_are_asked_once_then_kept_a_while() {
        let now = Instant::now();
        let (mut regions, mut since) = (key_budget::Regions::new(), None);
        let asked = std::cell::Cell::new(0);
        let query = |here: usize| {
            asked.set(asked.get() + 1);
            Some(key_budget::Region { base: here & !0xFFFF, region_size: 0x10000, state: 0x1000, protect: 4, kind: 0x20000, ..Default::default() })
        };
        for at in (0x10_0000..0x10_8000).step_by(0x70) {
            assert!(region_writable(&mut regions, &mut since, at, 0x1C, now, query));
        }
        assert_eq!(asked.get(), 1, "one region, one question");
        assert!(region_writable(&mut regions, &mut since, 0x10_0000, 0x1C, now + REGIONS_FOR, query));
        assert_eq!(asked.get(), 2, "asked again once kept long enough");
        // Not writable (read only): no.
        let ro = |here: usize| Some(key_budget::Region { base: here, region_size: 0x1000, state: 0x1000, protect: 2, kind: 0x20000, ..Default::default() });
        assert!(!region_writable(&mut regions, &mut since, 0x20_0000, 8, now + REGIONS_FOR, ro));
    }
}

/// The range reserved by the server for keyed models. Do not use the stock
/// placement fallback for keys in this range, even after a client reload.
pub(crate) fn is_keyed(key: u64) -> bool {
    key >> 48 == 0x5a5a
}

/// A reserved key may be unknown to the title until its registration slice runs.
/// While this owner's files are read, defer only the server's dedicated key
/// namespace. Afterwards the worker's validated key set narrows that answer.
pub(crate) fn placement_key_pending(owner: &str, key: u64) -> bool {
    if !is_keyed(key) { return false; }
    let s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    !s.server_off && (s.reading.contains_key(owner)
        || (!s.stuck && s.registration.placement_pending(
            key,
            s.declared_keys.get(owner).is_some_and(|keys| keys.contains(&key)),
            !s.from_server || DIRTY.load(Acquire),
        )))
}

/// Confirmed outcome of preparing solid collision on a model before `CREATE_OBJECT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SolidStatus {
    /// Collision boxes are confirmed active (installed or model already has native collision).
    Ready,
    /// Transiently unavailable (drawable/parts not paged in yet, or retryable archetype/flag miss).
    Pending,
    /// Permanently unavailable for this model or run (collision disabled, unsupported build,
    /// no geometry, memory cap, or retry limit exhausted).
    Refused,
    /// Keyed model without a verified keyed shape: refuse placement rather than falling back.
    RefusedPlacement,
    /// The budgeted fit has not proved the drawing geometry yet, even for non-solid props.
    FitPending,
}

pub(crate) fn collision_builds() -> u64 { collision::BUILT.load(Relaxed) }

/// What a model is to be made as, from its fit ([`fit_model`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModelFit {
    /// No grown parts: made as the stock model it is.
    Stock,
    /// Every grown part in and fitted, its boxes holding them: made, its collision from their shape.
    Grown,
    /// Not every part in yet (still streaming, or the walk stopped at its deadline): not made yet,
    /// asked again.
    NotYet,
}

/// The verdict on a fit for placement: only a complete fit, still the model's, lets an object be
/// made with grown parts, and only then is its collision installed (`install`). A partial fit,
/// however many parts it found, is [`ModelFit::NotYet`]: no collision, no object. A complete fit
/// of a model already in the world whose boxes were left as they are still makes its object
/// (they are a matter of culling, and grow once it has none: [`note_left`]).
fn settle_fit(f: Option<&bounds::Fitted>, still_bound: impl FnOnce(&bounds::Fitted) -> bool,
    install: impl FnOnce(&bounds::Fitted)) -> ModelFit {
    let Some(f) = f else { return ModelFit::Stock };
    if !f.complete || f.drawable == 0 || !still_bound(f) { return ModelFit::NotYet; }
    if f.parts == 0 { return ModelFit::Stock; }
    install(f);
    ModelFit::Grown
}

/// Placement consumes a whole fit, but never starts or resumes a geometry walk.
/// A missing/stale fit gets priority in the next bounded sweep.
pub(crate) fn fit_model(m: &larp_mod_api::Mod, key: u64, solid: bool, install: bool) -> (bool, SolidStatus) {
    // A walk-through model (`"solid": false`) never gets a mesh or boxes.
    let solid = solid && self::solid(key);
    let keyed = is_keyed(key);
    let stock = (false, SolidStatus::Refused);
    let pending = (true, SolidStatus::FitPending);
    let Some(a) = STATE.lock().unwrap_or_else(|e| e.into_inner()).active.clone() else { return stock };
    if keyed && keys::known_slot(key).is_none() { return stock; }
    let Some(base) = crate::pool::title_at_hand() else { return stock };
    if !keyed {
        match bounds::stock_drawable_state(base, key) {
            bounds::StockDrawable::OtherType | bounds::StockDrawable::Unavailable => return stock,
            bounds::StockDrawable::Loading => return pending,
            bounds::StockDrawable::Ready { .. } => {}
        }
    }
    // Keyed declarations can change within a finder while another part streams in. A
    // placement checks that small indexed key's proof, not the drawable's part list.
    let proof = crate::low_fps::span("map_objects/model_key_proof", || keyed.then(|| {
        let want = wanted(a.as_ref(), key);
        want.shapes.iter().map(bounds::Shape::id).chain([want.pending]).collect::<Vec<_>>()
    }));
    let fit = {
        let Ok(mut cache) = FITS.try_lock() else { return pending };
        cache.plan(&a);
        if cache.no_shapes.contains(&key) { return stock; }
        let binding = crate::low_fps::span("map_objects/model_binding", || bounds::binding(base, key));
        let found = cache.entries.get(&key)
            .filter(|e| Some(e.binding) == binding && e.paused.is_none() && e.result.complete
                && proof.as_ref().is_none_or(|ids| ids == &e.shapes))
            .map(|e| e.result.clone());
        if found.is_none() { cache.request(key); }
        found
    };
    let Some(f) = fit else { return pending };
    let mut status = SolidStatus::Ready;
    let rule = settle_fit(Some(&f), |f| f.unwritten != 0 || bounds::still_holds(f), |f| {
        if !solid { return; }
        let drawn = bounds::drawn(f.info, Some([f.low, f.high]));
        status = match collision::prepared_status(base, key, f.info, f.drawable, &f.pieces, drawn, install) {
            collision::InstallStatus::Ready(_) => SolidStatus::Ready,
            collision::InstallStatus::Pending(_) => SolidStatus::Pending,
            collision::InstallStatus::Refused(_) => SolidStatus::Refused,
        };
        // What the shape was made of, once per model and shape.
        if let Some(said) = collision::said(key) {
            m.log(&format!("models: {key:016x} collision: {said}"));
        }
    });
    match rule {
        ModelFit::Stock => stock,
        ModelFit::Grown => (true, status),
        ModelFit::NotYet => {
            // A complete fit that stands no more: its boxes don't hold its parts now.
            note_short(m, key, &bounds::Fitted { complete: false,
                why: Some("a complete fit whose boxes no longer hold its parts (reset since)".to_owned()), ..(*f).clone() });
            if let Ok(mut cache) = FITS.try_lock() { cache.request(key); }
            pending
        }
    }
}

/// A stock model a map file places solid gets collision from its own parts' boxes before each of
/// its objects is made ([`bounds::stock_pieces`]): placed objects have none otherwise. A grown model
/// got its own from its shape in [`fit_model`] (never call this for one: other boxes would replace
/// its shape's), and one with collision of its own keeps it.
///
/// [`collision::install_status`] decides each time from what is on the model now (its bound, its
/// archetype and our flags, under the native lock): done, put on again after a reload, retried
/// after a failed maker, or refused. Only the boxes are kept here, per model, once a walk saw the
/// whole model or found it past a fixed limit: a stock model's own boxes and part counts don't
/// change (a bounded walk; nothing is sampled or built on the game's thread). A walk that found
/// parts not read yet is kept a while too ([`Retry`]), so more of the model's objects reuse its
/// whole box instead of walking it again. Each outcome is logged when it differs from the model's
/// last one.
pub(crate) fn solid_stock(m: &larp_mod_api::Mod, key: u64, install: bool) -> SolidStatus {
    static SAID: Mutex<Vec<(u64, String)>> = Mutex::new(Vec::new());
    let Some(base) = crate::pool::title_at_hand() else { return SolidStatus::Refused };
    let (info, drawable) = match bounds::stock_drawable_state(base, key) {
        bounds::StockDrawable::Ready { info, drawable } => (info, drawable),
        bounds::StockDrawable::Loading => return SolidStatus::Pending,
        bounds::StockDrawable::OtherType | bounds::StockDrawable::Unavailable => return SolidStatus::Refused,
    };
    if !collision::ON.load(Relaxed) {
        return match collision::prepared_status(base, key, info, drawable, &[], None, install) {
            collision::InstallStatus::Ready(_) => SolidStatus::Ready,
            collision::InstallStatus::Pending(_) => SolidStatus::Pending,
            _ => SolidStatus::Refused,
        };
    }
    let (pieces, walk_not_yet) = {
        let mut stock = STOCK_FITS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, _, pieces)) = stock.done.get(&key).filter(|v| (v.0, v.1) == (info, drawable)) {
            (pieces.clone(), false)
        } else {
            let waiting = stock.retry.waiting(key, drawable, Instant::now());
            if waiting.is_none() {
                stock.request(key, info, drawable);
            }
            let Some(pieces) = waiting else { return SolidStatus::Pending };
            (pieces, true)
        }
    };
    if pieces.is_empty() {
        if matches!(collision::existing_status(base, key, info, drawable), collision::InstallStatus::Ready(_)) {
            return SolidStatus::Ready;
        }
        return if walk_not_yet { SolidStatus::Pending } else { SolidStatus::Refused };
    }
    let (status, said) = match collision::prepared_status(base, key, info, drawable, &pieces, bounds::drawn(info, None), install) {
        collision::InstallStatus::Ready(collision::ReadyNote::Installed(what)) => {
            (SolidStatus::Ready, Some(format!("collision from its stock boxes: {what}")))
        }
        collision::InstallStatus::Ready(collision::ReadyNote::NativeKept(why)) => {
            (SolidStatus::Ready, Some(why.to_owned()))
        }
        collision::InstallStatus::Ready(collision::ReadyNote::AlreadyDone) => (SolidStatus::Ready, None),
        collision::InstallStatus::Pending(why) => (SolidStatus::Pending, Some(why.to_owned())),
        collision::InstallStatus::Refused("off") => (SolidStatus::Refused, None),
        collision::InstallStatus::Refused(why) => (SolidStatus::Refused, Some(why.to_owned())),
    };
    if let Some(said) = said {
        let mut last = SAID.lock().unwrap_or_else(|e| e.into_inner());
        match last.iter_mut().find(|l| l.0 == key) {
            Some(l) if l.1 == said => {}
            Some(l) => {
                l.1 = said.clone();
                m.log(&format!("models: {key:016x} {said}"));
            }
            None => {
                last.push((key, said.clone()));
                m.log(&format!("models: {key:016x} {said}"));
            }
        }
    }
    status
}

type StockBoxes = std::collections::HashMap<u64, (usize, usize, Arc<Vec<collision::Piece>>)>;
#[derive(Default)]
struct StockFits {
    done: StockBoxes,
    work: std::collections::VecDeque<StockTask>,
    queued: std::collections::HashSet<u64>,
    retry: Retry,
}
struct StockTask {
    key: u64,
    info: usize,
    drawable: usize,
    from: bounds::StockProgress,
}
impl StockFits {
    fn request(&mut self, key: u64, info: usize, drawable: usize) {
        if self.work.len() < 4096 && self.queued.insert(key) {
            self.work.push_back(StockTask { key, info, drawable, from: bounds::StockProgress::default() });
        }
    }
}
static STOCK_FITS: std::sync::LazyLock<Mutex<StockFits>> = std::sync::LazyLock::new(|| Mutex::new(StockFits::default()));

fn stock_fit_tick() {
    let started = Instant::now();
    let left = crate::low_fps::map_work_left(started).min(Duration::from_micros(450));
    if left.is_zero() { return; }
    let Ok(mut cache) = STOCK_FITS.try_lock() else { return };
    let Some(base) = crate::pool::title_at_hand() else { return; };
    for _ in 0..12 {
        if started.elapsed() >= left { break; }
        let Some(mut task) = cache.work.pop_front() else { break; };
        crate::low_fps::note_model_fit_started();
        let binding = (task.info, task.drawable);
        if bounds::stock_drawable(base, task.key) != binding {
            cache.queued.remove(&task.key);
            continue;
        }
        let Some((pieces, walk)) = bounds::stock_pieces_step(task.drawable, &mut task.from,
            || started.elapsed() >= left) else {
            cache.work.push_front(task);
            break;
        };
        cache.queued.remove(&task.key);
        if bounds::stock_drawable(base, task.key) != binding { continue; }
        let pieces = Arc::new(pieces);
        if walk == bounds::Walk::NotYet {
            cache.retry.not_yet(task.key, task.drawable, pieces, started);
        } else {
            cache.retry.done(task.key);
            if cache.done.len() >= 8192 { cache.done.clear(); }
            cache.done.insert(task.key, (task.info, task.drawable, pieces));
        }
    }
}

/// Stock models whose last walk found parts not read yet: their whole box (or nothing, when they
/// have none) stands in until their next walk is due, so a pass placing many of their objects
/// walks them once. The wait doubles with each walk that still finds them not ready, from
/// [`Retry::FIRST`] to [`Retry::LONGEST`]; at most [`Retry::MOST_PER_SECOND`] such walks run a
/// second over all models. A new drawable (the model loaded again) is walked at once.
#[derive(Default)]
struct Retry {
    models: Vec<Waiting>,
    /// When the current second of walks began, and how many ran in it.
    second: Option<(Instant, u32)>,
}

struct Waiting {
    key: u64,
    drawable: usize,
    pieces: Arc<Vec<collision::Piece>>,
    due: Instant,
    walks: u32,
}

impl Retry {
    const FIRST: Duration = Duration::from_millis(500);
    const LONGEST: Duration = Duration::from_secs(30);
    const MOST_PER_SECOND: u32 = 4;
    /// At most this many models wait at once; the one due soonest makes way.
    const MOST_MODELS: usize = 512;

    const fn new() -> Self {
        Retry { models: Vec::new(), second: None }
    }

    /// The pieces to use for `key` now without walking it, or None when it should be walked.
    fn waiting(&mut self, key: u64, drawable: usize, now: Instant) -> Option<Arc<Vec<collision::Piece>>> {
        let w = self.models.iter().find(|w| w.key == key && w.drawable == drawable)?;
        if now < w.due {
            return Some(w.pieces.clone());
        }
        // Due: walked again, unless this second's walks are spent.
        match &mut self.second {
            Some((began, n)) if now.duration_since(*began) < Duration::from_secs(1) => {
                if *n >= Self::MOST_PER_SECOND {
                    return Some(w.pieces.clone());
                }
                *n += 1;
            }
            second => *second = Some((now, 1)),
        }
        None
    }

    /// `key`'s walk found parts not read yet: `pieces` stand in until its next walk.
    fn not_yet(&mut self, key: u64, drawable: usize, pieces: Arc<Vec<collision::Piece>>, now: Instant) {
        let walks = match self.models.iter().position(|w| w.key == key) {
            Some(i) => {
                let w = self.models.swap_remove(i);
                if w.drawable == drawable { w.walks + 1 } else { 1 }
            }
            None => 1,
        };
        if self.models.len() >= Self::MOST_MODELS
            && let Some(i) = (0..self.models.len()).min_by_key(|&i| self.models[i].due)
        {
            self.models.swap_remove(i);
        }
        let wait = Self::FIRST.saturating_mul(1 << (walks - 1).min(16)).min(Self::LONGEST);
        self.models.push(Waiting { key, drawable, pieces, due: now + wait, walks });
    }

    /// `key` was walked whole (or found past a limit): it waits no more.
    fn done(&mut self, key: u64) {
        self.models.retain(|w| w.key != key);
    }
}

/// How long an unload waits for the game's loads to leave the model hook before it cuts the hook
/// off ([`hook::abandon`]) instead of standing the game still.
const UNLOAD_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Tries `off` until it works, or past `within` until `give_up` says it may stop trying. Err:
/// it gave up, and the last reason.
fn off_within(mut off: impl FnMut() -> Result<(), String>, within: std::time::Duration, mut give_up: impl FnMut() -> bool) -> Result<(), String> {
    let from = std::time::Instant::now();
    loop {
        match off() {
            Ok(()) => return Ok(()),
            Err(why) if from.elapsed() >= within && give_up() => return Err(why),
            Err(_) => std::thread::yield_now(),
        }
    }
}

pub(super) fn stop(m: &larp_mod_api::Mod) {
    m.log("unload: models");
    UNLOADING.store(true, Release);
    // No search thread may run in this DLL after it is gone: joined, or the DLL is pinned.
    hook::join_search();
    // Nor the worker reading resources' models: nothing more is taken, and what it reads now
    // stops at the next file or part.
    JOBS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    LOCAL_JOB.lock().unwrap_or_else(|e| e.into_inner()).take();
    let mut workers = std::mem::take(&mut *WORKERS.lock().unwrap_or_else(|e| e.into_inner()));
    workers.extend(LOCAL_WORKER.lock().unwrap_or_else(|e| e.into_inner()).take());
    for h in workers {
        if let Err(h) = hook::join_within(h, std::time::Duration::from_secs(2))
            && !hook::pin_this_dll()
        {
            let _ = h.join();
        }
    }
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    // Calling stop directly consumes the page even on timeout. First detach
    // using the retryable API: the only failure for an active page is a drain
    // timeout. Never return to the unloader while this DLL is still in use: past
    // UNLOAD_WAIT the hook is cut off and this DLL kept loaded instead, as a load
    // that stays may be waiting on this very thread (two hot reloads stood the game
    // still here for good, 2026-12-20).
    let mut said = false;
    let gave_up = off_within(|| off(&mut s), UNLOAD_WAIT, || {
        let kept = hook::abandon();
        if !said {
            said = true;
            m.log(&format!(
                "models: unloading: a game load stayed in the model hook for {} s; {}",
                UNLOAD_WAIT.as_secs(),
                if kept { "it is cut off, and this copy of NextM stays loaded with what the load uses" } else { "this copy of NextM can't be kept loaded, so it waits on" }
            ));
        }
        kept
    });
    if let Err(why) = gave_up {
        m.log(&format!("models: unloading: {why}"));
    }
    // A staging still on its worker stopped at its next step (off cancelled it): it ends here.
    key_stage::join_workers();
    s.served.clear();
    publish_visibility(&s.served);
    // With the callback disabled, WORK empty and all previous users drained,
    // a timeout here can only concern the permanent pass-through stub.
    m.log("unload: models: the hook is off");
    if !hook::stop(UNLOAD_WAIT) {
        // Loaders still in the hook's page past the wait: this DLL's code must stay.
        hook::pin_this_dll();
    }
    slots::unhook();
    hook::forget_key_regions();
    pictures::stop();
}

/// The maker for now (no maker tool yet): `OWN_MODELS_DIR=<folder with targets.json> cargo test -p sixm
/// --lib own_models::maker -- --ignored` writes `diamond.s6mo` there, a diamond filling each listed
/// part's box, in place of every listed stock part.
#[cfg(test)]
mod maker {
    use super::format::{Corner, Part, encode};

    fn diamond(low: [f32; 3], high: [f32; 3]) -> (Vec<Corner>, Vec<[u32; 3]>) {
        let c = [(low[0] + high[0]) / 2., (low[1] + high[1]) / 2.];
        let r = 0.95 * ((high[0] - low[0]).min(high[1] - low[1])) / 2.;
        let mid = (low[2] + high[2]) / 2.;
        let ring: Vec<[f32; 3]> = (0..4)
            .map(|i| {
                let a = i as f32 * std::f32::consts::FRAC_PI_2;
                [c[0] + r * a.cos(), c[1] + r * a.sin(), mid]
            })
            .collect();
        let (top, bottom) = ([c[0], c[1], high[2]], [c[0], c[1], low[2]]);
        let mut corners = Vec::new();
        let mut triangles = Vec::new();
        for i in 0..4 {
            let (a, b) = (ring[i], ring[(i + 1) % 4]);
            for (tip, up) in [(top, true), (bottom, false)] {
                let tri = if up { [a, b, tip] } else { [b, a, tip] };
                let u = [0, 1, 2].map(|k| tri[1][k] - tri[0][k]);
                let v = [0, 1, 2].map(|k| tri[2][k] - tri[0][k]);
                let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                let len = n.iter().map(|x| x * x).sum::<f32>().sqrt();
                let normal = n.map(|x| x / len);
                let first = corners.len() as u32;
                for position in tri {
                    corners.push(Corner { position, normal, rgba: [230, 40, 160, 255], uv: None });
                }
                triangles.push([first, first + 1, first + 2]);
            }
        }
        (corners, triangles)
    }

    #[test]
    #[ignore]
    fn make_diamond() {
        let dir = std::path::PathBuf::from(std::env::var("OWN_MODELS_DIR").expect("OWN_MODELS_DIR"));
        let (stock, _) = super::catalogue(&dir).unwrap();
        assert!(!stock.is_empty(), "no targets.json");
        let parts: Vec<Part> = stock
            .iter()
            .map(|s| {
                let (corners, triangles) = diamond(s.low, s.high);
                Part { target: s.target, corners, triangles }
            })
            .collect();
        let bytes = encode(&parts, &stock).unwrap();
        assert_eq!(super::format::decode(&bytes, &stock).unwrap(), parts);
        std::fs::write(dir.join("diamond.s6mo"), bytes).unwrap();
    }

    #[test]
    fn diamond_stays_in_its_box() {
        let (c, t) = diamond([-0.418, -0.418, 0.], [0.418, 0.418, 2.234]);
        assert_eq!((c.len(), t.len()), (24, 8));
        assert!(c.iter().all(|c| c.position.iter().zip([-0.418, -0.418, 0.]).zip([0.418, 0.418, 2.234])
            .all(|((v, lo), hi)| (lo..=hi).contains(v))));
    }
}

// The server's models: `models/*.model.json` of a running resource, checked in the server and
// again here, used while the player is in free roam unless they said `models server off`.

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Sent {
    version: u8,
    /// A model of a key of its own ([`keys`]), shaped like the template `like` until ours goes in.
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    like: Option<String>,
    /// A model of levels of its own key: the distances (m) up to which levels 0..2 are drawn.
    #[serde(default)]
    switch: Option<[f32; 3]>,
    /// A model of its own key: how far (m) its objects are drawn.
    #[serde(default)]
    draw: Option<f32>,
    parts: Vec<SentPart>,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SentPart {
    part: u16,
    lod: u8,
    low: [f32; 3],
    high: [f32; 3],
    points: (u32, String),
    triangles: (u32, String),
    corners: Vec<[f32; 6]>,
    faces: Vec<[u32; 3]>,
}

/// Keys of their own whose every part has no area: collision-only models (`"visible": false`
/// on the server, which sends them one triangle of no area). Their objects are hidden
/// ([`draws_nothing`]). Never written while reading: derived from the accepted definitions
/// (`State::served`) each time they change ([`publish_visibility`]), so a key goes with the
/// resource that sent it (a stop, leaving the server, a newer start, the mod's unload) and the set
/// is never larger than what is served.
static DRAW_NOTHING: Mutex<std::collections::BTreeSet<u64>> = Mutex::new(std::collections::BTreeSet::new());

/// Whether every triangle of the part has no area: nothing of it can be seen.
fn no_area(p: &format::Part) -> bool {
    p.triangles.iter().all(|t| {
        let [a, b, c] = t.map(|i| p.corners.get(i as usize).map_or([0.; 3], |c| c.position));
        let (u, v) = (std::array::from_fn::<f32, 3, _>(|k| b[k] - a[k]), std::array::from_fn::<f32, 3, _>(|k| c[k] - a[k]));
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        n == [0.; 3]
    })
}

/// The keys of their own in `served` that draw nothing: a key belongs to the first resource in
/// `served` (name order, as [`place`] keeps it) that has it, and draws nothing when every part
/// that resource sent under it has no area. Another resource's parts under the same key never
/// change the answer.
fn invisible_keys(served: &key_stage::Sources) -> std::collections::BTreeSet<u64> {
    let (mut owned, mut out) = (std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
    for (_, parts) in served {
        let mut here = std::collections::BTreeMap::new();
        for (part, _, _, own, _) in parts.iter() {
            let Some((key, _)) = *own else { continue };
            if owned.contains(&key) || !is_keyed(key) {
                continue;
            }
            let none = here.entry(key).or_insert(true);
            *none = *none && no_area(part);
        }
        for (key, none) in here {
            owned.insert(key);
            if none {
                out.insert(key);
            }
        }
    }
    out
}

/// Publishes what `served` (the accepted definitions, just changed) says draws nothing, in place
/// of what was there.
fn publish_visibility(served: &key_stage::Sources) {
    *DRAW_NOTHING.lock().unwrap_or_else(|e| e.into_inner()) = invisible_keys(served);
}

/// Whether objects of `key` draw nothing (a collision-only model): map objects of it are made
/// invisible, so they cost no drawing, and stay solid.
pub(crate) fn draws_nothing(key: u64) -> bool {
    #[cfg(test)]
    if TEST_DRAW_NOTHING.lock().unwrap_or_else(|e| e.into_inner()).contains(&key) {
        return true;
    }
    is_keyed(key) && DRAW_NOTHING.lock().unwrap_or_else(|e| e.into_inner()).contains(&key)
}

/// Marks for other modules' tests, apart from the published set (tests run in parallel).
#[cfg(test)]
static TEST_DRAW_NOTHING: Mutex<std::collections::BTreeSet<u64>> = Mutex::new(std::collections::BTreeSet::new());

#[cfg(test)]
pub(crate) fn mark_draws_nothing(key: u64) {
    TEST_DRAW_NOTHING.lock().unwrap_or_else(|e| e.into_inner()).insert(key);
}

/// One model file the server sent, as parts ready for the loader, every rule of `.s6mo` applied.
#[cfg(test)]
fn sent(text: &str) -> Result<(Vec<(format::Part, Stock)>, Option<Own>, Distances), String> {
    sent_within(text, &mut sixm_script::compact::MAX_RESOURCE.clone())
}

/// [`sent`], as JSON or in the compact form; `left`: what compact files may still unpack to.
fn sent_within(text: &str, left: &mut usize) -> Result<(Vec<(format::Part, Stock)>, Option<Own>, Distances), String> {
    use sixm_script::compact;
    let not = |_| "not a model file";
    let m: Sent = if compact::is(text) {
        let (head, shapes) = compact::read_model(text, left)?;
        let mut m: Sent = serde_json::from_str(&head).map_err(not)?;
        if m.parts.len() != shapes.len() || m.parts.iter().any(|p| !p.corners.is_empty() || !p.faces.is_empty()) {
            return Err("a compact model with parts of another count".into());
        }
        for (p, s) in m.parts.iter_mut().zip(shapes) { (p.corners, p.faces) = (s.corners, s.faces); }
        m
    } else {
        serde_json::from_str(text).map_err(not)?
    };
    if m.version != 1 || !(1..=MAX_PARTS).contains(&m.parts.len()) {
        return Err("expected version 1 and 1..64 parts".into());
    }
    let hex = |k: &str| u64::from_str_radix(k.strip_prefix("0x").unwrap_or(k), 16).ok().filter(|&k| k != 0);
    let own = match (m.key.as_deref(), m.like.as_deref()) {
        (None, None) => None,
        (Some(k), Some(l)) => Some((hex(k).filter(|&key| is_keyed(key)).ok_or("a bad key")?, hex(l).ok_or("a bad template key")?)),
        _ => return Err("a key without its template, or a template without its key".into()),
    };
    if m.switch.is_some_and(|s| own.is_none() || !switch::ok(&s)) {
        return Err("switch distances belong to a model of its own key and must rise within 0.5..5999 m".into());
    }
    if m.draw.is_some_and(|d| own.is_none() || !switch::draw_ok(d, m.switch.as_ref())) {
        return Err("a draw distance belongs to a model of its own key, within 1..6000 m and in whole metres past its last switch".into());
    }
    let mut out = Vec::new();
    for p in m.parts {
        let target = Target { part: p.part, lod: p.lod, vertices: fp(p.points)?, indices: fp(p.triangles)? };
        let stock = Stock { target, low: p.low, high: p.high };
        let part = format::Part {
            target,
            corners: p
                .corners
                .iter()
                .map(|c| format::Corner { position: [c[0], c[1], c[2]], normal: [c[3], c[4], c[5]], rgba: [255; 4], uv: None })
                .collect(),
            triangles: p.faces,
        };
        out.push((part, stock));
    }
    let (parts, stocks): (Vec<_>, Vec<_>) = out.iter().cloned().unzip();
    format::encode(&parts, &stocks).map_err(String::from)?;
    Ok((out, own, Distances { switch: m.switch, draw: m.draw }))
}

fn served(s: &State) -> String {
    if s.served.is_empty() {
        return String::new();
    }
    let parts: usize = s.served.iter().map(|(_, p)| p.len()).sum();
    let owners: Vec<_> = s.served.iter().map(|(o, _)| o.as_str()).collect();
    format!(
        "; server sent {parts} part(s) from [{}], {} model(s) of their own keys{}",
        owners.join(", "),
        keys::made(),
        if s.server_off { ", off by you" } else { "" }
    )
}

/// Uses what the server sent, unless the player's own models are on, they switched the server's
/// off, or they're not in free roam. The first resource to list a stock part wins it.
/// `false` while the server's old models couldn't be taken out yet (retry later).
fn refresh(m: &larp_mod_api::Mod, s: &mut State) -> bool {
    if key_stage::layers_on() && (s.active.is_none() || s.from_server) && !s.observing && !s.server_off
        && !s.served.is_empty() && allowed(m) {
        let left = s.registration.leave(&s.served, Instant::now());
        // The loader takes a finder without the resources that went; one it won't take (never
        // seen: it has one) is taken out below, with everything.
        if left == key_stage::Left::Nothing || left == key_stage::Left::Layers && show(s) {
            s.registration.layer(s.served.clone());
            BUSY.store(true, Release);
            return true;
        }
    }
    // Only new resources (none went or changed): the finder in use, and a staging running, stay;
    // what came is staged after it. Without this, a city arriving resource by resource had its
    // finder taken off and its staging cancelled at every arrival: no models while it streamed.
    if (s.active.is_none() || s.from_server) && !s.observing && !s.server_off && !s.served.is_empty()
        && allowed(m) && s.registration.keeps(&s.served) {
        s.registration.restage(s.served.clone());
        BUSY.store(true, Release);
        return true;
    }
    s.registration.cancel();
    if (s.active.is_some() && !s.from_server) || s.observing {
        return true;
    }
    if s.from_server && off(s).is_err() {
        m.log("models: stop pending");
        return false;
    }
    if s.served.is_empty() || s.server_off || !allowed(m) {
        return true;
    }
    s.registration.begin(s.served.clone());
    BUSY.store(true, Release);
    true
}

/// Hands the loader the finder of the layers in use now: whether it took it.
fn show(s: &mut State) -> bool {
    let finder = s.registration.finder();
    let taken = frame_steps::time(frame_steps::Step::HookSwap, || hook::set(Some(finder.clone()))).is_ok();
    if taken { s.active = Some(finder); }
    taken
}

fn after_shape_hook<E>(
    install: impl FnOnce() -> Result<(), E>,
    register: impl FnOnce(),
) -> Result<(), E> {
    install()?;
    register();
    Ok(())
}

#[cfg(test)]
#[test]
fn refused_shape_hook_never_starts_key_registration() {
    let called = std::cell::Cell::new(false);
    assert_eq!(
        after_shape_hook(|| Err("shape hook refused"), || called.set(true)),
        Err("shape hook refused"),
    );
    assert!(!called.get());
    assert_eq!(
        after_shape_hook(|| Ok::<(), &str>(()), || called.set(true)),
        Ok(()),
    );
    assert!(called.get());
}

#[cfg(test)]
#[test]
fn keys_and_textures_go_back_with_nothing_running() {
    // Every resource stopped, models off, no work queued: keys or textures left keep the tick
    // and its give-back going, and the ledger gives every key back.
    assert!(tick_wanted(false, true, false) && tick_wanted(false, false, true));
    assert!(!tick_wanted(false, false, false));
    assert!(gives_back(true, true, false, false));
    let served: std::collections::HashSet<u64> = Default::default();
    let mut l = release::Ledger::default();
    let t = Instant::now();
    assert!(l.due(&[7], |k| served.contains(&k), t).is_empty());
    assert_eq!(l.due(&[7], |k| served.contains(&k), t + release::GRACE), [(7, release::Action::Unload)]);
}

/// A resource started: take its declared model files, if any.
/// No count of parts per resource: the bundle's size bounds what is read, and the game's model
/// store what is registered.
/// Read and planned by a worker thread, never on the game's: a large model takes a while. The
/// tick takes the result up ([`take_ready`]) unless the resource changed or stopped meanwhile.
/// `any`: whether its files name models.
pub(crate) fn serve(owner: &str, files: &Files, any: bool, area: bool) {
    if UNLOADING.load(Acquire) {
        return;
    }
    let (n, taken) = ask(owner, any, area);
    {
        let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
        s.reading.remove(owner);
        if taken { s.reading.insert(owner.to_owned(), n); }
    }
    let owner = owner.to_owned();
    let mut jobs = JOBS.lock().unwrap_or_else(|e| e.into_inner());
    // Nothing to read (most resources): done here, no copy, no thread.
    let done = |said: Vec<String>| {
        READY.lock().unwrap_or_else(|e| e.into_inner()).push((owner.clone(), n, Vec::new(), said, Default::default(), Default::default()));
        result_ready();
    };
    if !any || !taken {
        unqueue(&mut jobs, Some(&owner));
        drop(jobs);
        done(Vec::new());
        return;
    }
    enqueue(&mut jobs, (owner.clone(), n, files.clone()));
    // One more reader, as long as there aren't enough of them.
    let start = RUNNING.load(Acquire) < readers();
    if start {
        RUNNING.fetch_add(1, AcqRel);
    }
    drop(jobs);
    if !start {
        return;
    }
    let mut workers = WORKERS.lock().unwrap_or_else(|e| e.into_inner());
    // Those that are done: they end now, no work left in them.
    for h in workers.extract_if(.., |h| h.is_finished()) {
        let _ = h.join();
    }
    match std::thread::Builder::new().name("sixm-models".into()).spawn(work) {
        Ok(h) => workers.push(h),
        Err(_) => {
            let mut jobs = JOBS.lock().unwrap_or_else(|e| e.into_inner());
            if RUNNING.fetch_sub(1, AcqRel) > 1 {
                // Another reader takes them.
                return;
            }
            // Settle every job admitted while this worker was starting.
            let mut ready = READY.lock().unwrap_or_else(|e| e.into_inner());
            for (owner, n, _) in jobs.drain(..) {
                let why = format!("models: [{owner}] can't read models (no worker thread)");
                ready.push((owner, n, Vec::new(), vec![why], Default::default(), Default::default()));
            }
            result_ready();
        }
    }
}

/// A resource stopped (`None`: the player left the server): its models are no longer used.
pub(crate) fn release(owner: Option<&str>) {
    // Anything still being read for it is dropped when it's ready, and its wait now.
    retire(owner);
    switch::retire(owner);
    unqueue(&mut JOBS.lock().unwrap_or_else(|e| e.into_inner()), owner);
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    s.reading.retain(|o, _| owner.is_some_and(|w| w != o));
    s.declared_keys.retain(|o, _| owner.is_some_and(|w| w != o));
    let before = s.served.len();
    let_go_of(&mut s.served, |o| owner.is_none_or(|w| w == o));
    s.refreshed_owners.retain(|o| owner.is_some_and(|w| w != o));
    if s.served.len() != before {
        publish_visibility(&s.served);
        // The next tick takes them out of the loader.
        s.stuck = false;
        DIRTY.store(true, Release);
        BUSY.store(true, Release);
    }
}
static DIRTY: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
mod sent_tests {
    const SHA: &str = "4505b9a7a2643c1d017b13a71b1fdec6a2c374cb7f70a3795dc7a8e48cd8c9f2";
    pub(super) fn data() -> String {
        format!(r#"{{"version":1,"parts":[{{"part":0,"lod":0,"low":[-1,-1,0],"high":[1,1,2],
            "points":[2400,"{SHA}"],"triangles":[672,"{SHA}"],
            "corners":[[0,0,0,0,0,1],[1,0,0,0,0,1],[0,1,2,0,0,1]],"faces":[[0,1,2]]}}]}}"#)
    }
    #[test]
    fn a_keyed_model_of_no_area_draws_nothing() {
        let keyed = |key: &str, corners: &str| data()
            .replace(r#"{"version":1,"#, &format!(r#"{{"version":1,"key":"{key}","like":"0x441b6c555b268ee6","#))
            .replace("[[0,0,0,0,0,1],[1,0,0,0,0,1],[0,1,2,0,0,1]]", corners);
        // What the server sends a collision-only model: low, high, low.
        let flat = "[[-3,-2,0,0,0,1],[5,6,0,0,0,1],[-3,-2,0,0,0,1]]";
        let files = vec![
            ("models/a.model.json".to_owned(), keyed("0x5a5a00000000a001", flat)),
            ("models/b.model.json".to_owned(), keyed("0x5a5a00000000a002", "[[0,0,0,0,0,1],[1,0,0,0,0,1],[0,1,2,0,0,1]]")),
            ("models/c.model.json".to_owned(), data().replace("[[0,0,0,0,0,1],[1,0,0,0,0,1],[0,1,2,0,0,1]]", flat)),
        ];
        let (parts, said, _) = super::read_served("city", &files, &|| true).unwrap();
        assert_eq!((parts.len(), said.len()), (3, 0), "{said:?}");
        let mut served = Vec::new();
        super::place(&mut served, "city".to_owned(), parts);
        let hidden = super::invisible_keys(&served);
        assert!(hidden.contains(&0x5a5a_0000_0000_a001));
        assert!(!hidden.contains(&0x5a5a_0000_0000_a002), "a model with area is drawn");
        // Only keys of their own: a stock part changed to nothing is no reason to hide a stock model.
        assert_eq!(hidden.len(), 1);
    }

    #[test]
    fn a_walk_through_flag_takes_a_keys_collision_away_and_only_its_own() {
        use sixm_script::model_solid as sol;
        let keyed = |key: &str| data()
            .replace(r#"{"version":1,"#, &format!(r#"{{"version":1,"key":"{key}","like":"0x441b6c555b268ee6","#));
        let (a, b, c) = (0x5a5a_0000_0000_c001u64, 0x5a5a_0000_0000_c002u64, 0x5a5a_0000_0000_c003u64);
        let files = vec![
            ("models/a.model.json".to_owned(), keyed("0x5a5a00000000c001")),
            ("models/b.model.json".to_owned(), keyed("0x5a5a00000000c002")),
            ("models/c.model.json".to_owned(), keyed("0x5a5a00000000c003")),
            (sol::sidecar_for("models/a.model.json"), sol::write(a, false).unwrap()),
            // Another model's flag under b's path: refused aloud, b stays solid.
            (sol::sidecar_for("models/b.model.json"), sol::write(c, false).unwrap()),
        ];
        assert!(super::solid(a) && super::solid(b) && super::solid(c), "solid until read");
        let (parts, said, _) = super::read_served("city", &files, &|| true).unwrap();
        assert_eq!(parts.len(), 3, "the flag files are no models");
        assert!(!super::solid(a));
        assert!(super::solid(b) && super::solid(c));
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("b.model.json: walk-through flag refused"), "{said:?}");
        // Stock keys are never walk-through by a flag.
        super::mark_solid(0x1234, false);
        assert!(super::solid(0x1234));
    }

    #[test]
    fn reading_publishes_nothing_and_a_stop_retires_the_bit() {
        let key = |k: &str, corners: &str| data()
            .replace(r#"{"version":1,"#, &format!(r#"{{"version":1,"key":"{k}","like":"0x441b6c555b268ee6","#))
            .replace("[[0,0,0,0,0,1],[1,0,0,0,0,1],[0,1,2,0,0,1]]", corners);
        let flat = "[[-3,-2,0,0,0,1],[5,6,0,0,0,1],[-3,-2,0,0,0,1]]";
        let drawn = "[[0,0,0,0,0,1],[1,0,0,0,0,1],[0,1,2,0,0,1]]";
        let read = |files: Vec<(String, String)>| super::read_served("t", &files, &|| true).unwrap().0;
        // A read (a superseded one, say) that is never accepted leaves no state behind.
        let only = read(vec![("models/a.model.json".into(), key("0x5a5a00000000b001", flat))]);
        assert!(super::invisible_keys(&Vec::new()).is_empty());
        let mut served = Vec::new();
        super::place(&mut served, "alpha".to_owned(), only);
        // The same key in a later resource, drawn there: the first by name owns it.
        super::place(&mut served, "beta".to_owned(), read(vec![("models/b.model.json".into(), key("0x5a5a00000000b001", drawn))]));
        assert!(super::invisible_keys(&served).contains(&0x5a5a_0000_0000_b001));
        // A key with one part of area and one without is drawn.
        super::place(&mut served, "gamma".to_owned(), read(vec![
            ("models/c.model.json".into(), key("0x5a5a00000000b002", flat)),
            ("models/d.model.json".into(), key("0x5a5a00000000b002", drawn)),
        ]));
        assert!(!super::invisible_keys(&served).contains(&0x5a5a_0000_0000_b002));
        // alpha stops: beta's drawn definition owns the key now.
        served.retain(|(o, _)| o != "alpha");
        assert!(super::invisible_keys(&served).is_empty());
        // Restarted with a drawn file: the bit goes with the old definition.
        super::place(&mut served, "alpha".to_owned(), read(vec![("models/a.model.json".into(), key("0x5a5a00000000b001", drawn))]));
        assert!(super::invisible_keys(&served).is_empty());
    }

    #[test]
    fn a_bundle_with_shared_pictures_reaches_the_worker_with_them() {
        // The bundle as the server sends it (sixm-server models::load): the models, their
        // sidecars naming one picture, the picture once, and the content index. What `serve`
        // gives the worker must carry the picture, or every model is refused untextured.
        use sixm_script::model_picture as pic;
        use base64::Engine as _;
        let b64 = "iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAIAAACQkWg2AAAAFklEQVR42mM4kWJEEmIY1TCqYfhqAACoeF4QNBLLLwAAAABJRU5ErkJggg==";
        let digest = larp_net::update::sha256_hex(&base64::engine::general_purpose::STANDARD.decode(b64).unwrap());
        let mut bundle = std::collections::BTreeMap::new();
        bundle.insert(pic::shared_for(&digest), b64.to_owned());
        let mut models = Vec::new();
        for (i, key) in [0x5a5a_0000_0000_c001u64, 0x5a5a_0000_0000_c002].into_iter().enumerate() {
            let path = format!("models/{i}.model.json");
            let sidecar = pic::Sidecar { key, png: None, picture: Some(digest.clone()), from: None,
                uv: vec![pic::PartUv { part: 0, lod: 0, uv: vec![[0., 0.], [1., 0.], [0., 1.]] }] };
            bundle.insert(pic::sidecar_for(&path), serde_json::to_string(&sidecar).unwrap());
            bundle.insert(path.clone(), data()
                .replace(r#"{"version":1,"#, &format!(r#"{{"version":1,"key":"{key:#018x}","like":"0x441b6c555b268ee6","#)));
            models.push(path);
        }
        let index = sixm_script::content::Declared { maps: Vec::new(), models }.index().unwrap();
        bundle.insert(sixm_script::content::INDEX.into(), index);
        let (_, declared) = sixm_script::content::declared(&bundle).unwrap();
        let (input, said) = sixm_script::content::model_inputs(&declared, &bundle, larp_net::proto::MAX_BUNDLE);
        assert!(said.is_empty(), "{said:?}");
        let (parts, said, _) = super::read_served("city", &input, &|| true).unwrap();
        assert!(said.is_empty(), "{said:?}");
        assert_eq!(parts.len(), 2);
        assert!(parts.iter().all(|p| p.4.is_some()), "both pictured");
    }

    #[test]
    fn models_that_name_one_shared_picture_share_its_one_copy() {
        use sixm_script::model_picture as pic;
        use base64::Engine as _;
        let b64 = "iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAIAAACQkWg2AAAAFklEQVR42mM4kWJEEmIY1TCqYfhqAACoeF4QNBLLLwAAAABJRU5ErkJggg==";
        let digest = larp_net::update::sha256_hex(&base64::engine::general_purpose::STANDARD.decode(b64).unwrap());
        let keyed = |key: &str| data()
            .replace(r#"{"version":1,"#, &format!(r#"{{"version":1,"key":"{key}","like":"0x441b6c555b268ee6","#));
        let sidecar = |key: u64, picture: &str| format!(
            r#"{{"key":{key},"picture":"{picture}","uv":[{{"part":0,"lod":0,"uv":[[0,0],[1,0],[0,1]]}}]}}"#);
        let mut files = vec![(pic::shared_for(&digest), b64.to_owned())];
        for (i, key) in [0x5a5a_0000_0000_b001u64, 0x5a5a_0000_0000_b002].into_iter().enumerate() {
            let path = format!("models/{i}.model.json");
            files.push((pic::sidecar_for(&path), sidecar(key, &digest)));
            files.push((path, keyed(&format!("{key:#018x}"))));
        }
        let (parts, said, _) = super::read_served("city", &files, &|| true).unwrap();
        assert_eq!((parts.len(), said.len()), (2, 0), "{said:?}");
        let (a, b) = (parts[0].4.clone().expect("pictured"), parts[1].4.clone().expect("pictured"));
        assert!(std::sync::Arc::ptr_eq(&a, &b), "one copy of the picture");
        // A name without its file, or a file that isn't what it's named: untextured, said why.
        files[0].1 = b64.replace("iVBOR", "iVBOr");
        let (parts, said, _) = super::read_served("city", &files, &|| true).unwrap();
        assert!(parts.iter().all(|p| p.4.is_none()) && said.len() == 2, "{said:?}");
        files.remove(0);
        let (parts, said, _) = super::read_served("city", &files, &|| true).unwrap();
        assert!(parts.iter().all(|p| p.4.is_none()) && said.iter().all(|s| s.contains("shared picture")), "{said:?}");
    }

    #[test]
    fn worker_keeps_every_part_of_a_city_pack_past_the_released_4096() {
        let files: Vec<_> = (0..=9000).map(|i| (format!("models/{i}.model.json"), data())).collect();
        let (parts, said, _) = super::read_served("city", &files, &|| true).unwrap();
        assert_eq!(parts.len(), 9001);
        assert!(said.is_empty(), "{said:?}");
    }

    #[test]
    fn a_shared_part_goes_by_name_whatever_order_the_work_ends_in() {
        let parts = || super::sent(&data()).unwrap().0.into_iter().map(|(p, st)| { let plan = super::grow::plan(&p).map(std::sync::Arc::new); (std::sync::Arc::new(p), st, plan, None, None) }).collect::<Vec<_>>();
        let order = |first: &str, second: &str| {
            let mut served = Vec::new();
            super::place(&mut served, first.to_owned(), parts());
            super::place(&mut served, second.to_owned(), parts());
            served.iter().map(|(o, _)| o.clone()).collect::<Vec<_>>()
        };
        // Both change the same stock part: the first in `served` has it (refresh), "alpha" here
        // in every game, whichever worker finished first.
        assert_eq!(order("beta", "alpha"), ["alpha", "beta"]);
        assert_eq!(order("alpha", "beta"), ["alpha", "beta"]);
        // Read again (restarted): still by name; nothing read takes it out.
        let mut served = Vec::new();
        for o in ["gamma", "alpha", "beta", "alpha"] {
            super::place(&mut served, o.to_owned(), parts());
        }
        super::place(&mut served, "beta".to_owned(), Vec::new());
        assert_eq!(served.iter().map(|(o, _)| o.as_str()).collect::<Vec<_>>(), ["alpha", "gamma"]);
    }

    /// What a part of a real map costs from the line to being ready to stage, stage by stage:
    /// `PARTS_DIR=<a server's resources/.cache> cargo test -p sixm --release --lib
    /// own_models::tests::real_parts -- --ignored --nocapture`. With `PARTS_COMPACT=1`: in the
    /// compact form, their pictures sent apart.
    #[test]
    #[ignore]
    fn real_parts() {
        use std::time::{Duration, Instant};
        use sixm_script::{content, model_collision as col, model_picture as pic};
        let dir = std::path::PathBuf::from(std::env::var("PARTS_DIR").unwrap());
        let mut packed: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir).unwrap().flatten()
            .filter(|f| f.path().extension().is_some_and(|e| e == "z"))
            .map(|f| (f.file_name().to_string_lossy().into_owned(), std::fs::read(f.path()).unwrap())).collect();
        packed.sort();
        // `PARTS_COMPACT=1`: as a server sends them to a game that reads the compact form.
        if std::env::var_os("PARTS_COMPACT").is_some() {
            let t = Instant::now();
            for (_, z) in &mut packed {
                let mut b: larp_net::proto::Bundle = serde_json::from_slice(&larp_net::proto::unpack(z, 64 << 20).unwrap()).unwrap();
                b.files = sixm_script::compact::files(&b.files, &Default::default()).unwrap();
                sixm_script::compact::take_pictures(&mut b.files);
                *z = larp_net::proto::pack(&serde_json::to_vec(&b).unwrap()).unwrap();
            }
            println!("made compact in {:.1} ms a part", t.elapsed().as_secs_f64() * 1e3 / packed.len() as f64);
        }
        const STAGES: [&str; 9] = ["unpack", "json", "choose files", "models: read", "models: plan", "collision: read",
            "collision: prepare", "read_served (all of it)", "put in a layer"];
        let (mut sum, mut worst, mut bytes, mut whole) = ([Duration::ZERO; 9], [Duration::ZERO; 9], [0usize; 2], Vec::new());
        for (name, z) in &packed {
            let mut at = [Duration::ZERO; 9];
            let mut t = Instant::now();
            let mut lap = |i: usize, t: &mut Instant| { at[i] += t.elapsed(); *t = Instant::now(); };
            let text = larp_net::proto::unpack(z, 64 << 20).unwrap();
            lap(0, &mut t);
            let b: larp_net::proto::Bundle = serde_json::from_slice(&text).unwrap();
            lap(1, &mut t);
            bytes[0] += z.len();
            bytes[1] += text.len();
            let models = content::declared(&b.files).unwrap().1;
            let (input, _) = content::model_inputs(&models, &b.files, larp_net::proto::MAX_BUNDLE);
            lap(2, &mut t);
            for (path, text) in &input {
                if path.starts_with(col::SIDECAR_PREFIX) {
                    t = Instant::now();
                    let mesh = if sixm_script::compact::is(text) {
                        sixm_script::compact::read_mesh(text, &mut sixm_script::compact::MAX_RESOURCE.clone()).unwrap()
                    } else {
                        col::from_wire(text).unwrap()
                    };
                    lap(5, &mut t);
                    std::hint::black_box(super::mesh_bound::Entry::prepared(&mesh));
                    lap(6, &mut t);
                } else if path.starts_with("models/") && !path.starts_with(pic::SIDECAR_PREFIX) {
                    t = Instant::now();
                    let Ok((p, _, _)) = super::sent(text) else { continue };
                    lap(3, &mut t);
                    for (p, _) in &p { let _ = std::hint::black_box(super::grow::plan(p)); }
                    lap(4, &mut t);
                }
            }
            t = Instant::now();
            let (parts, _, _) = super::read_served(name, &input, &|| true).unwrap();
            lap(7, &mut t);
            let mut lazy = super::swaps::Lazy::default();
            for (p, st, plan, _, _) in &parts { let _ = lazy.add_planned(p, *st, plan.clone(), None); }
            lap(8, &mut t);
            for i in 0..9 { sum[i] += at[i]; worst[i] = worst[i].max(at[i]); }
            whole.push(b);
        }
        println!("{} parts, {:.1} MB packed, {:.1} MB of text", packed.len(), bytes[0] as f64 / 1e6, bytes[1] as f64 / 1e6);
        for i in 0..9 {
            println!("{:<26} {:7.1} ms a part, worst {:7.1} ms", STAGES[i], sum[i].as_secs_f64() * 1e3 / packed.len() as f64, worst[i].as_secs_f64() * 1e3);
        }
        for readers in [1, 2, 4, 8] {
            let (t, next) = (Instant::now(), std::sync::atomic::AtomicUsize::new(0));
            std::thread::scope(|s| for _ in 0..readers {
                s.spawn(|| while let Some(b) = whole.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let models = content::declared(&b.files).unwrap().1;
                    let (input, _) = content::model_inputs(&models, &b.files, larp_net::proto::MAX_BUNDLE);
                    std::hint::black_box(super::read_served(&b.name, &input, &|| true));
                });
            });
            println!("{readers} reader(s): {:.2} s for all", t.elapsed().as_secs_f64());
        }
    }

    #[test]
    fn the_queue_takes_every_resource_once() {
        let job = |o: &str| (o.to_owned(), 1, super::Files::default());
        let mut q = std::collections::VecDeque::new();
        // 500 area resources' models waiting at once: all of them, no count refuses one.
        for i in 0..500 {
            super::enqueue(&mut q, job(&format!("r{i}")));
        }
        assert_eq!((q.len(), q[0].0.as_str()), (500, "r0"));
        // A restart of one waiting takes its place, not a new one.
        let mut newer = job("r5");
        newer.1 = 2;
        super::enqueue(&mut q, newer);
        assert_eq!((q.len(), q[5].1), (500, 2));
        super::unqueue(&mut q, Some("r7"));
        assert_eq!(q.len(), 499);
        // The nearest is read first, and of equals the one that waits longest.
        let far = |o: &str| if o == "r400" { 0.0 } else { 9.0 };
        assert_eq!(super::next_job(&mut q, far).unwrap().0, "r400");
        assert_eq!(super::next_job(&mut q, far).unwrap().0, "r0");
        assert_eq!(super::next_job(&mut q, far).unwrap().0, "r1");
        super::unqueue(&mut q, None);
        assert!(q.is_empty());
    }

    #[test]
    fn a_result_that_lands_while_the_last_resource_stops_is_still_taken() {
        // The tick drained the queue; a worker's result lands; then the last resource stops,
        // and its `off` clears the installed-model activity.
        super::result_ready();
        super::BUSY.store(false, std::sync::atomic::Ordering::Release);
        assert!(super::wants_tick(), "the result still wakes the tick");
        assert!(super::begin_tick(), "and the tick sees it waits");
        assert!(super::BUSY.load(std::sync::atomic::Ordering::Acquire), "taken results keep the tick going");
    }

    #[test]
    fn a_newer_models_on_never_waits_for_the_one_being_read() {
        // A request is left for the running worker, never joined on the command path.
        let dir = std::env::temp_dir().join("sixm-own-models-coalesce-test");
        let _ = std::fs::create_dir_all(&dir);
        super::LOCAL_RUNNING.store(true, std::sync::atomic::Ordering::Release);
        let t = std::time::Instant::now();
        super::plan_local(dir.clone()).unwrap();
        super::plan_local(dir.clone()).unwrap();
        assert!(t.elapsed() < std::time::Duration::from_millis(500));
        let (_, n) = super::LOCAL_JOB.lock().unwrap().take().expect("the latest waits");
        assert_eq!(n, super::LOCAL_WANTED.load(std::sync::atomic::Ordering::Acquire), "only the latest is kept");
        super::LOCAL_RUNNING.store(false, std::sync::atomic::Ordering::Release);
    }

    #[test]
    fn every_resource_with_models_is_taken_with_no_count() {
        let mut asks = Vec::new();
        // 1,000 ordinary resources and 1,000 area resources: every one is taken (the old cap was
        // 64 in all); what runs out instead is the game's model store, key by key.
        for i in 0..1000 {
            assert!(super::ask_in(&mut asks, &format!("r{i}"), true, false, i as u64));
            assert!(super::ask_in(&mut asks, &format!("city_{i}"), true, true, 5000 + i as u64));
        }
        // Resources without models are never taken (nothing to take).
        assert!(!super::ask_in(&mut asks, "plain", false, false, 9000));
        // A restart of one keeps one entry.
        assert!(super::ask_in(&mut asks, "r3", true, false, 9001));
        assert_eq!(asks.iter().filter(|(_, _, m, _)| *m).count(), 2000);
    }

    #[test]
    fn the_area_budget_is_the_games_real_room_with_what_areas_hold_counted_back() {
        use crate::area_reach::{Budget, Cost};
        let held = Cost { keys: 300, bytes: 10 << 20, pictures: 40 };
        // 9,000 free model slots: a sixteenth kept back for the rest of the game.
        let b = super::area_budget_of(Some(9_000), Some(2 << 30), Some(1_000), 16_384, held);
        assert_eq!(b, Budget { keys: Some(9_000 - 562 + 300), bytes: Some((2 << 30) + (10 << 20)), pictures: Some(1_040), returning: 0 });
        // Nearly full: at least 64 kept back.
        assert_eq!(super::area_budget_of(Some(100), None, None, 16_384, Cost::default()).keys, Some(36));
        // A key waits only while others are on their way back, never for a store that is just full.
        assert!(super::slots_short(500, Some(64), 0.0) && !super::slots_short(500, Some(65), 0.0));
        assert!(!super::slots_short(0, Some(0), 900.0) && !super::slots_short(500, None, 900.0));
        // One far ahead leaves room for the parts the player comes to first.
        assert!(super::slots_short(500, Some(640), 201.0) && !super::slots_short(500, Some(641), 201.0));
        // Unreadable (another title build): no limit from it.
        assert_eq!(super::area_budget_of(None, None, None, 16_384, held), Budget::default());
    }

    #[test]
    fn the_area_budget_never_credits_pictures_or_room_past_what_is_real() {
        use crate::area_reach::Cost;
        // A server says its areas hold a million pictures, but only 24 records are made: only
        // those 24 come back, so the room is never more than the store has.
        let held = Cost { keys: u64::MAX, bytes: u64::MAX, pictures: 1_000_000 };
        let b = super::area_budget_of(Some(9_000), Some(u64::MAX), Some(1_000), 1_024, held);
        assert_eq!(b.pictures, Some(1_024));
        // Huge numbers saturate instead of wrapping.
        assert_eq!(b.keys, Some(u64::MAX));
        assert_eq!(b.bytes, Some(u64::MAX));
        // Nothing made yet: nothing to credit.
        assert_eq!(super::area_budget_of(None, None, Some(1_024), 1_024, held).pictures, Some(1_024));
    }

    #[test]
    fn work_a_newer_ask_replaced_stops() {
        let (first, _) = super::ask("own-models-test", true, false);
        assert!(super::current("own-models-test", first));
        let (second, _) = super::ask("own-models-test", true, false);
        assert!(!super::current("own-models-test", first) && super::current("own-models-test", second));
        let files = vec![("a.model.json".to_owned(), data()), ("b.model.json".to_owned(), data())];
        // Replaced before it starts, or between files: nothing comes of it.
        assert!(super::read_served("own-models-test", &files, &|| super::current("own-models-test", first)).is_none());
        let asked = std::cell::Cell::new(0);
        let live = || { asked.set(asked.get() + 1); asked.get() < 3 };
        assert!(super::read_served("own-models-test", &files, &live).is_none(), "stopped at the second file");
        assert_eq!(asked.get(), 3);
        let (parts, said, _) = super::read_served("own-models-test", &files, &|| true).unwrap();
        assert_eq!((parts.len(), said.len()), (2, 0));
        // A stop retires it: nothing read for it is taken up, and the table keeps nothing of it.
        super::retire(Some("own-models-test"));
        assert!(!super::current("own-models-test", second));
        assert!(!super::ASKS.lock().unwrap().iter().any(|(o, _, _, _)| o == "own-models-test"));
    }

    #[test]
    fn server_files_meet_the_loader_rules() {
        let (parts, own, _) = super::sent(&data()).unwrap();
        assert_eq!((parts.len(), own), (1, None));
        let keyed = data().replacen("\"version\":1,", "\"version\":1,\"key\":\"0x5a5a000000000001\",\"like\":\"0x441b6c555b268ee6\",", 1);
        assert_eq!(super::sent(&keyed).unwrap().1, Some((0x5a5a_0000_0000_0001, 0x441b_6c55_5b26_8ee6)));
        for half in ["\"key\":\"0x5a5a000000000001\",", "\"like\":\"0x441b6c555b268ee6\","] {
            assert!(super::sent(&keyed.replacen(half, "", 1)).is_err(), "{half}");
        }
        assert!(super::sent(&keyed.replacen("0x5a5a000000000001", "0xzz", 1)).is_err());
        // Switch distances: with a key and rising only.
        let with = |text: &str, d: &str| text.replacen("\"version\":1,", &format!("\"version\":1,\"switch\":{d},"), 1);
        assert_eq!(super::sent(&with(&keyed, "[13.5,19,26.9]")).unwrap().2.switch, Some([13.5, 19., 26.9]));
        assert_eq!(super::sent(&keyed).unwrap().2, super::Distances::default());
        // A draw distance: with a key, in range, past the last switch.
        let draw = |text: &str, d: &str| text.replacen("\"version\":1,", &format!("\"version\":1,\"draw\":{d},"), 1);
        assert_eq!(super::sent(&draw(&with(&keyed, "[13.5,19,26.9]"), "100")).unwrap().2,
            super::Distances { switch: Some([13.5, 19., 26.9]), draw: Some(100.) });
        for bad in ["20", "0.5", "7000"] {
            assert!(super::sent(&draw(&with(&keyed, "[13.5,19,26.9]"), bad)).is_err(), "{bad}");
        }
        assert!(super::sent(&draw(&data(), "100")).is_err(), "no key, no draw distance");
        for bad in ["[19,13.5,26.9]", "[0.1,1,2]", "[1,2,9000]"] {
            assert!(super::sent(&with(&keyed, bad)).is_err(), "{bad}");
        }
        assert!(super::sent(&with(&data(), "[13.5,19,26.9]")).is_err(), "no key, no distances");
        assert_eq!(parts[0].0.corners[2].position, [0., 1., 2.]);
        for (from, to) in [("[0,1,2,0,0,1]", "[0,1,3000,0,0,1]"), ("[[0,1,2]]", "[[0,1,5]]"), ("\"version\":1", "\"version\":2"), (SHA, "x")] {
            assert!(super::sent(&data().replacen(from, to, 1)).is_err(), "{to}");
        }
    }
}

#[cfg(test)]
mod levels_tests {
    use super::bounds::LevelPart;

    #[test]
    fn the_levels_line_says_per_part_whether_its_table_is_at_a_pinned_place() {
        let p = |buffer, corners| Some(LevelPart { buffer, corners, stride: 24, held: None });
        let levels = [
            Some(vec![vec![Some(LevelPart { held: Some(([-2., -2., 3.6], [2., 2., 4.])), ..p(1, 1143).unwrap() })]]),
            Some(vec![vec![p(2, 590), None]]),
            None,
            Some(vec![vec![]]),
        ];
        let line = super::levels_text(0xdcc5_c5d7_f061_a12e, &levels, |x| match x.buffer {
            1 => (Some((0x590, 0x1F0, true)), Some(0x1F0)),
            _ => (Some((0x4B0, 0x2A0, false)), None),
        });
        assert_eq!(
            line,
            "levels 0xdcc5c5d7f061a12e | lod0 1 model(s) m0: 1143x24 box -2.00,-2.00,3.60..2.00,2.00,4.00 place 0x590:0x1f0 link 0x1f0 \
             | lod1 1 model(s) m0: 590x24 place ?0x4b0:0x2a0 link - unread | lod2 none | lod3 1 model(s) m0: -"
        );
    }

    #[test]
    fn the_fields_are_shown_raw_and_as_floats() {
        assert_eq!(super::fields_text(&[("d+0x70", vec![Some(0x4348_0000), None]), ("info+0x40", vec![Some(0)])]),
            " | d+0x70: 43480000=200 ? | info+0x40: 00000000=0");
    }
}

#[cfg(test)]
mod retry_tests {
    use super::{Duration, Instant, Retry, collision::Piece};
    use std::sync::Arc;

    fn boxes() -> Arc<Vec<Piece>> {
        Arc::new(vec![Piece { low: [-1.; 3], high: [1.; 3] }])
    }

    #[test]
    fn a_model_not_ready_reuses_its_box_until_its_walk_is_due() {
        let (mut r, t) = (Retry::new(), Instant::now());
        assert!(r.waiting(1, 0x100, t).is_none(), "never walked: walk it");
        r.not_yet(1, 0x100, boxes(), t);
        // Four asks in the same pass, and more before it is due: none walks.
        for ms in [0, 0, 0, 0, 100, 499] {
            assert_eq!(r.waiting(1, 0x100, t + Duration::from_millis(ms)), Some(boxes()), "{ms}");
        }
        let due = t + Retry::FIRST;
        assert!(r.waiting(1, 0x100, due).is_none(), "due: walked again");
        // Still not ready: twice as long, then longer, never past LONGEST.
        r.not_yet(1, 0x100, boxes(), due);
        assert!(r.waiting(1, 0x100, due + Retry::FIRST).is_some());
        assert!(r.waiting(1, 0x100, due + Retry::FIRST * 2).is_none());
        let mut at = due;
        for _ in 0..20 {
            r.not_yet(1, 0x100, boxes(), at);
            at += Retry::LONGEST;
            assert!(r.waiting(1, 0x100, at).is_none(), "never waits past LONGEST");
        }
    }

    #[test]
    fn a_model_read_whole_later_waits_no_more_and_a_reload_walks_at_once() {
        let (mut r, t) = (Retry::new(), Instant::now());
        r.not_yet(1, 0x100, boxes(), t);
        assert!(r.waiting(1, 0x200, t).is_none(), "loaded again at another address: walk it");
        r.not_yet(1, 0x200, boxes(), t);
        assert_eq!(r.models[0].walks, 1, "a new drawable starts over");
        r.done(1);
        assert!(r.waiting(1, 0x200, t).is_none());
        assert!(r.models.is_empty());
    }

    #[test]
    fn nothing_to_stand_in_is_kept_too() {
        let (mut r, t) = (Retry::new(), Instant::now());
        r.not_yet(1, 0x100, Arc::new(Vec::new()), t);
        assert_eq!(r.waiting(1, 0x100, t).map(|p| p.len()), Some(0), "no box yet: skipped, not walked");
    }

    #[test]
    fn walks_again_are_budgeted_over_all_models() {
        let (mut r, t) = (Retry::new(), Instant::now());
        for key in 0..10 {
            r.not_yet(key, 0x100, boxes(), t);
        }
        let due = t + Retry::FIRST;
        let walked = (0..10).filter(|&k| r.waiting(k, 0x100, due).is_none()).count();
        assert_eq!(walked as u32, Retry::MOST_PER_SECOND);
        // The others reuse their box, and walk in the next second.
        assert!(r.waiting(9, 0x100, due).is_some());
        assert!(r.waiting(9, 0x100, due + Duration::from_secs(1)).is_none());
    }

    #[test]
    fn at_most_so_many_models_wait() {
        let (mut r, t) = (Retry::new(), Instant::now());
        for key in 0..Retry::MOST_MODELS as u64 + 10 {
            r.not_yet(key, 0x100, boxes(), t + Duration::from_millis(key));
        }
        assert_eq!(r.models.len(), Retry::MOST_MODELS);
        assert!(r.models.iter().all(|w| w.key >= 10), "the ones due soonest made way");
    }
}

#[cfg(test)]
mod unload_tests {
    use super::off_within;
    use std::time::Duration;

    #[test]
    fn an_unload_stops_waiting_once_it_may() {
        // Works on the third try: no giving up.
        let mut tries = 0;
        assert_eq!(off_within(|| { tries += 1; if tries < 3 { Err("busy".into()) } else { Ok(()) } }, Duration::ZERO, || false), Ok(()));
        // Never works: past the wait it gives up as soon as it may, with the reason.
        let mut asked = 0;
        let r = off_within(|| Err("still loading".into()), Duration::from_millis(5), || { asked += 1; asked >= 2 });
        assert_eq!((r, asked), (Err("still loading".into()), 2));
    }
}
