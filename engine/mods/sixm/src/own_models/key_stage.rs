//! Staging of worker-validated model parts, on a worker of its own ([`Progress::begin`]): a step
//! takes one part or one bounded group transition, and the whole finder is built, its keys put in
//! order and the picture store opened off the game's thread. The game's thread only takes the
//! finished staging up and registers its keys, one per unit of [`super::key_budget::slice`]. Only
//! a completed finder can register keys.
use super::frame_steps::{self as steps, Step};
use super::{Fingerprint, Served, State, keys, pictures, swaps};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(super) type Sources = Vec<(String, Arc<Vec<Served>>)>;
type Row = (usize, usize);
pub(super) type KeySet = std::collections::BTreeSet<u64>;
/// A key to make: its resource, key, template, route and picture.
type Queued = (String, u64, u64, swaps::SlotRoute, Option<Arc<pictures::Source>>);

pub(super) struct Stage {
    sources: Sources,
    /// Keys an earlier layer has already ([`super::layers`]): a new resource's parts for one of
    /// them conflict, as parts of one key from two resources do.
    claimed: HashSet<u64>,
    owner: usize,
    part: usize,
    /// The stock parts changed so far, by corner block, and whose they are (none: an older
    /// layer's).
    stock: HashMap<Fingerprint, Option<usize>>,
    groups: BTreeMap<u64, Group>,
    current: Option<Checking>,
    /// A finder for each resource.
    lazies: BTreeMap<usize, swaps::Lazy>,
    /// Resources that wanted a stock part or a key another one wants too.
    contested: HashSet<usize>,
    ready: VecDeque<Queued>,
    has_pictures: bool,
}

struct Group {
    owner: usize,
    like: u64,
    rows: Vec<Row>,
    conflict: bool,
}

struct Checking {
    key: u64,
    group: Group,
    vertices: Vec<Fingerprint>,
    at: usize,
    adding: bool,
    route: swaps::SlotRoute,
}

impl Stage {
    pub(super) fn new(sources: Sources) -> Self {
        Self { sources, claimed: HashSet::new(), owner: 0, part: 0, stock: HashMap::new(), groups: BTreeMap::new(),
            current: None, lazies: BTreeMap::new(), contested: HashSet::new(), ready: VecDeque::new(), has_pictures: false }
    }

    /// A stage of the resources in `sources` that `adopted` (the layers in use) doesn't have:
    /// the keys those layers have count as taken. `None` when a new resource overlaps an older
    /// layer in a way only a stage of everything at once (in name order, as every game does it)
    /// settles the same everywhere: a stock part of its with a block (corners or triangles) an
    /// older layer's stock part has, or parts of a key an older layer has (one key from two
    /// resources fails as a whole). Then everything is staged afresh.
    fn added(sources: &Sources, adopted: &Sources) -> Option<Self> {
        let fresh: Sources = sources.iter().filter(|(o, p)| !adopted.iter().any(|(a, q)| a == o && Arc::ptr_eq(p, q)))
            .cloned().collect();
        let mut stage = Self::new(Vec::new());
        let mut blocks = HashSet::new();
        for (_, parts) in adopted {
            for (_, st, _, own, _) in parts.iter() {
                match own {
                    Some((key, _)) => { stage.claimed.insert(*key); }
                    None => {
                        stage.stock.insert(st.target.vertices, None);
                        blocks.extend([st.target.vertices, st.target.indices]);
                    }
                }
            }
        }
        for (_, parts) in &fresh {
            for (_, st, _, own, _) in parts.iter() {
                let overlaps = match own {
                    Some((key, _)) => stage.claimed.contains(key),
                    None => blocks.contains(&st.target.vertices) || blocks.contains(&st.target.indices),
                };
                if overlaps { return None; }
            }
        }
        stage.sources = fresh;
        Some(stage)
    }

    /// True when another stage step is possible.
    fn step(&mut self, mut log: impl FnMut(&str), failed: &mut usize, settled: &mut KeySet) -> bool {
        if let Some((owner, parts)) = self.sources.get(self.owner) {
            if let Some((p, st, plan, own, _)) = parts.get(self.part) {
                if let Some((key, like)) = *own {
                    let g = self.groups.entry(key).or_insert_with(|| Group {
                        owner: self.owner, like, rows: Vec::new(), conflict: false,
                    });
                    if g.owner != self.owner {
                        self.contested.extend([g.owner, self.owner]);
                    }
                    if g.owner != self.owner || g.like != like || g.rows.len() >= super::MAX_PARTS
                        || self.claimed.contains(&key) {
                        g.conflict = true;
                    }
                    if !g.conflict { g.rows.push((self.owner, self.part)); }
                } else if let Some(&other) = self.stock.get(&st.target.vertices) {
                    if other != Some(self.owner) {
                        self.contested.extend(other.into_iter().chain([self.owner]));
                    }
                    log(&format!("models: [{owner}] a stock part another resource already changes, skipped"));
                } else {
                    self.stock.insert(st.target.vertices, Some(self.owner));
                    if let Err(e) = self.lazies.entry(self.owner).or_default().add_planned(p, *st, plan.clone(), None) {
                        log(&format!("models: [{owner}] {e}"));
                    }
                }
                self.part += 1;
            } else {
                self.owner += 1;
                self.part = 0;
            }
            return true;
        }

        if let Some(mut c) = self.current.take() {
            let owner = &self.sources[c.group.owner].0;
            if let Some(&(s, i)) = c.group.rows.get(c.at) {
                let (p, st, plan, _, _) = &self.sources[s].1[i];
                let ok = if c.adding {
                    self.lazies.entry(c.group.owner).or_default().add_planned(p, *st, plan.clone(), Some((c.key, c.route.clone()))).is_ok()
                } else {
                    let vertex = st.target.vertices;
                    let unique = !c.vertices.contains(&vertex);
                    c.vertices.push(vertex);
                    unique && swaps::Lazy::check_plan(p, *st, plan).is_ok()
                };
                if ok {
                    c.at += 1;
                    self.current = Some(c);
                } else {
                    *failed += 1;
                    settled.insert(c.key);
                    log(&format!("models: [{owner}] {:016x}: conflicting or invalid keyed parts", c.key));
                }
            } else if !c.adding {
                c.at = 0;
                c.adding = true;
                self.current = Some(c);
            } else {
                if let Some(slot) = keys::known_slot(c.key) {
                    // A fresh route has never been bound.
                    let _ = c.route.set(slot);
                }
                let (o, i) = c.group.rows[0];
                let picture = self.sources[o].1[i].4.clone();
                self.has_pictures |= picture.is_some();
                self.ready.push_back((owner.clone(), c.key, c.group.like, c.route, picture));
            }
            return true;
        }

        let Some((key, group)) = self.groups.pop_first() else { return false };
        if group.conflict {
            *failed += 1;
            settled.insert(key);
            log(&format!("models: [{}] {key:016x}: conflicting or too many keyed parts", self.sources[group.owner].0));
        } else {
            self.current = Some(Checking { key, group, vertices: Vec::new(), at: 0,
                adding: false, route: swaps::SlotRoute::default() });
        }
        true
    }
}

/// A key whose template the game doesn't know yet waits this long between asks.
const TEMPLATE_RETRY: Duration = Duration::from_millis(500);
/// And is asked for this many times before it fails (about 15 s).
const TEMPLATE_TRIES: u8 = 30;

/// One resource's models in use: a finder of their own, so that a resource that stops takes only
/// its own out, and one that starts adds only its own ([`super::layers`]).
pub(super) struct Layer {
    owner: String,
    parts: Arc<Vec<Served>>,
    lazy: Arc<swaps::Lazy>,
    /// Another resource wants a stock part or a key of its too: which of them has it is settled
    /// by staging everything at once, so its going does that again.
    contested: bool,
}

/// A staging run to its end on the worker: what the game's thread takes up.
struct Staged {
    layers: Vec<Layer>,
    /// Staged from everything at once (not a layer on the ones in use).
    fresh: bool,
    /// In the order the keys are made ([`in_order`]).
    ready: Vec<Queued>,
    failed: usize,
    settled: KeySet,
    said: Vec<String>,
    took: Duration,
}

/// Lines a staging logs at most (the rest are counted).
const SAID_MOST: usize = 32;

impl Stage {
    /// Steps to the end (or until `cancelled`), then puts the keys in order: the worker's part.
    fn run(mut self, cancelled: &AtomicBool, class: impl Fn(u64) -> u8, distance: impl Fn(&str) -> f32)
        -> Option<Staged> {
        let started = Instant::now();
        let (mut failed, mut settled, mut said, mut more) = (0, KeySet::new(), Vec::new(), 0usize);
        while self.step(|l| if said.len() < SAID_MOST { said.push(l.to_owned()) } else { more += 1 },
            &mut failed, &mut settled) {
            if cancelled.load(Ordering::Acquire) { return None; }
        }
        if more != 0 { said.push(format!("models: {more} more staging messages suppressed")); }
        let ready = in_order(self.ready.into_iter().collect(), class, distance);
        if self.has_pictures {
            // Open/adopt here, before the game's thread takes the native lock for the keys.
            pictures::prepare_store();
        }
        let (mut lazies, contested) = (self.lazies, self.contested);
        let layers = self.sources.into_iter().enumerate().map(|(i, (owner, parts))| Layer {
            owner, parts, lazy: Arc::new(lazies.remove(&i).unwrap_or_default()), contested: contested.contains(&i),
        }).collect();
        Some(Staged { layers, fresh: false, ready, failed, settled, said, took: started.elapsed() })
    }
}

/// One staging on its worker: its result once done, and its cancel flag.
struct Staging {
    done: Arc<Mutex<Option<Option<Staged>>>>,
    cancelled: Arc<AtomicBool>,
    /// What it stages (a snapshot of the served models).
    sources: Sources,
}

/// Stagings' workers, joined at unload ([`join_workers`]) so no thread runs this DLL's code
/// after it.
fn workers<R>(f: impl FnOnce(&mut Vec<std::thread::JoinHandle<()>>) -> R) -> R {
    type Workers = Mutex<Vec<std::thread::JoinHandle<()>>>;
    #[cfg(not(test))]
    static WORKERS: Workers = Mutex::new(Vec::new());
    // A test joins its own: one beside it that took them all would leave it nothing to wait for.
    #[cfg(test)]
    std::thread_local! { static WORKERS: Workers = const { Mutex::new(Vec::new()) }; }
    #[cfg(not(test))]
    return f(&mut WORKERS.lock().unwrap_or_else(|e| e.into_inner()));
    #[cfg(test)]
    WORKERS.with(|w| f(&mut w.lock().unwrap_or_else(|e| e.into_inner())))
}

/// Keeps `h` to be joined; those done already go.
fn keep_worker(h: std::thread::JoinHandle<()>) {
    workers(|w| {
        w.retain(|h| !h.is_finished());
        w.push(h);
    });
}

impl Staging {
    /// `run` on a worker; with no thread to be had, run here (as before: the game's thread).
    fn start(run: impl FnOnce(&AtomicBool) -> Option<Staged> + Send + 'static) -> Self {
        let done = Arc::new(Mutex::new(None));
        let cancelled = Arc::new(AtomicBool::new(false));
        let (d, c) = (done.clone(), cancelled.clone());
        let job = move || {
            // A panic ends the staging as a cancel would: nothing registered, nothing pending.
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&c))).unwrap_or(None);
            *d.lock().unwrap_or_else(|e| e.into_inner()) = Some(out);
        };
        let job = Arc::new(Mutex::new(Some(job)));
        let worker_job = job.clone();
        let spawned = std::thread::Builder::new().name("sixm-models-stage".into()).spawn(move || {
            if let Some(job) = worker_job.lock().unwrap_or_else(|e| e.into_inner()).take() { job(); }
        });
        match spawned {
            Ok(h) => keep_worker(h),
            Err(_) => {
                if let Some(job) = job.lock().unwrap_or_else(|e| e.into_inner()).take() { job(); }
            }
        }
        Self { done, cancelled, sources: Vec::new() }
    }

    /// The staging once its worker is done: `Some(None)` when it was cancelled.
    fn take(&self) -> Option<Option<Staged>> {
        self.done.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        // A staging no longer wanted stops at its next step; its finder is dropped on the worker.
        self.cancelled.store(true, Ordering::Release);
    }
}

/// Finders and models no longer in use, let go of on a worker: what they hold (every corner, every
/// block built) takes milliseconds to free. What they saw load stays known ([`super::KEPT`]), as
/// their models may still be loaded in the game.
pub(super) fn let_go(finders: Vec<Arc<swaps::Lazy>>, parts: Vec<Arc<Vec<Served>>>) {
    if finders.is_empty() && parts.is_empty() { return; }
    let load = Arc::new(Mutex::new(Some((finders, parts))));
    let job = load.clone();
    let run = move || {
        let Some((finders, parts)) = job.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        for l in &finders {
            let grown = l.keyed_grown(None);
            super::keep(&mut super::KEPT.lock().unwrap_or_else(|e| e.into_inner()), grown);
        }
        drop((finders, parts));
    };
    match std::thread::Builder::new().name("sixm-models-bin".into()).spawn(run.clone()) {
        Ok(h) => keep_worker(h),
        Err(_) => run(),
    }
}

/// Unload: stagings stop at their next step and their workers end before the DLL goes.
pub(super) fn join_workers() {
    for h in workers(std::mem::take) {
        let _ = h.join();
    }
}

/// A staging is begun once the resources stopped arriving for this long...
const QUIET: Duration = Duration::from_millis(1500);
/// ...or once it was first asked for this long ago, so a city arriving for a minute shows its
/// keys as it comes. Each staging makes every key again (only a route for the ones made already,
/// counted as `again`): begun on every arrival, a city of 107 resources made them ~15 times over.
const MOST_WAIT: Duration = Duration::from_secs(10);

/// ...or this long, for a player on the way somewhere ([`hurry`]): new parts of the map arrive
/// every second then, and ten seconds of a drive is past the next of them.
const MOST_WAIT_MOVING: Duration = Duration::from_secs(2);

/// Said by one tick and read by a later one, which the game may run on another of its threads.
#[derive(Default)]
struct Way {
    hurry: AtomicBool,
    moved: AtomicBool,
}
#[cfg(not(test))]
static WAY: Way = Way { hurry: AtomicBool::new(false), moved: AtomicBool::new(false) };
#[cfg(test)]
thread_local!(static WAY: &'static Way = Box::leak(Box::default()));

fn with_way<R>(f: impl FnOnce(&Way) -> R) -> R {
    #[cfg(not(test))]
    { f(&WAY) }
    #[cfg(test)]
    { WAY.with(|w| f(w)) }
}

/// Said whenever the parts near the player are chosen again (`on`: they move fast through a map): keys
/// are made sooner after they are asked for, and those that wait are put in order from here.
pub(crate) fn hurry(on: bool) {
    with_way(|w| { w.hurry.store(on, Ordering::Release); w.moved.store(true, Ordering::Release); });
}

/// Whether a staging first asked for at `first` and last at `last` is begun at `now`. `layer`: it
/// only adds layers of the resources that came.
pub(crate) fn staging_due(first: Instant, last: Instant, now: Instant, layer: bool) -> bool {
    let (quiet, most) = match layer {
        true => (QUIET_LAYER, MOST_WAIT_LAYER),
        false => (QUIET, if with_way(|w| w.hurry.load(Ordering::Acquire)) { MOST_WAIT_MOVING } else { MOST_WAIT }),
    };
    now.saturating_duration_since(last) >= quiet || now.saturating_duration_since(first) >= most
}

/// The same two for resources that add layers of their own to the ones in use: only what came is
/// staged, so there is little to save by waiting, and at 100 m/s a second is 100 m.
const QUIET_LAYER: Duration = Duration::from_millis(250);
const MOST_WAIT_LAYER: Duration = Duration::from_secs(1);
/// How long a finder of a resource that went stays asked for the loads that began through it.
const RETIRED_FOR: Duration = Duration::from_secs(2);

/// Whether each resource has a layer of its own that comes and goes with it: on unless
/// `models layers off` or `SIXM_MODEL_LAYERS=0`. Off: a resource that stops takes every model out
/// and all are staged again, as before.
static LAYERS_ON: std::sync::LazyLock<AtomicBool> =
    std::sync::LazyLock::new(|| AtomicBool::new(std::env::var_os("SIXM_MODEL_LAYERS").is_none_or(|v| v != "0")));
pub(super) fn set_layers(on: bool) { LAYERS_ON.store(on, Ordering::Release); }
pub(super) fn layers_on() -> bool { LAYERS_ON.load(Ordering::Acquire) }

/// A staging asked for and not begun yet: what to stage, when first and last asked.
struct Asked {
    sources: Sources,
    first: Instant,
    last: Instant,
    /// Only adds layers to the ones in use ([`QUIET_LAYER`]).
    layer: bool,
}

impl Asked {
    fn due(&self, now: Instant) -> bool {
        staging_due(self.first, self.last, now, self.layer)
    }
}

/// Whether every resource of `old` is still served, with the same models (`served`): then what
/// was staged from `old` is still valid, for those resources, and may stay or be taken up.
fn covered(old: &Sources, served: &Sources) -> bool {
    old.iter().all(|(o, parts)| serves(served, o, parts))
}

/// Whether `owner` is served with these very models.
fn serves(served: &Sources, owner: &str, parts: &Arc<Vec<Served>>) -> bool {
    // By name, as `served` is kept in that order ([`super::place`]); the tests' needn't be.
    served.iter().any(|(n, p)| Arc::ptr_eq(p, parts) && n == owner)
}

/// What a resource's going came to ([`Progress::leave`]).
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Left {
    /// Every resource in use is still served.
    Nothing,
    /// Its layer went: the finder ([`Progress::finder`]) is to be handed to the loader again.
    Layers,
    /// Another resource wanted what it had: everything is to be staged again.
    Everything,
}

#[derive(Default)]
pub(super) struct Progress {
    /// The models in use: one layer for each resource ([`super::layers`]).
    layers: Vec<Layer>,
    /// Finders of resources that went, or that a staging of everything replaced: only for the
    /// loads that began through them ([`RETIRED_FOR`]).
    retired: Vec<(Arc<swaps::Lazy>, Instant)>,
    /// When [`Progress::arrived`] last looked.
    looked: Option<Instant>,
    asked: Option<Asked>,
    /// When the stagings asked since the last one began were first asked: kept through the
    /// cancels each arrival makes ([`super::refresh`]), so [`MOST_WAIT`] holds.
    first_ask: Option<Instant>,
    staging: Option<Staging>,
    /// Keys to make, each with how many times its template was asked for already: a key left
    /// here when a frame's slice ends keeps its count into the next.
    waiting: VecDeque<(Queued, u8)>,
    /// Keys whose template the game had no model of yet (some stock keys are only known once
    /// asked for): the template was asked for, the key is made again when due. With its tries.
    deferred: Vec<(Queued, Instant, u8)>,
    pub(super) settled: KeySet,
    /// Keys registered by this session's stagings: new ones, and ones still registered from
    /// before (a restaging, an area resource back in reach) that only got their route again.
    made: usize,
    again: usize,
    failed: usize,
    max: Duration,
    /// The info pool was said to be full (once until a key is made again).
    pool_full_said: bool,
}

impl Progress {
    pub(super) const fn new() -> Self {
        Self { layers: Vec::new(), retired: Vec::new(), looked: None, asked: None, first_ask: None, staging: None, waiting: VecDeque::new(), deferred: Vec::new(), settled: KeySet::new(), made: 0, again: 0, failed: 0, max: Duration::ZERO, pool_full_said: false }
    }

    /// A staging of `sources` is wanted: begun on its worker once the arrivals pause ([`QUIET`],
    /// at most [`MOST_WAIT`] after the first ask). A staging running is cancelled: it is
    /// staged again with what came since.
    pub(super) fn begin(&mut self, sources: Sources) {
        self.begin_at(sources, Instant::now());
    }

    fn begin_at(&mut self, sources: Sources, now: Instant) {
        self.ask(sources, now, false);
    }

    fn ask(&mut self, sources: Sources, now: Instant, layer: bool) {
        let first = *self.first_ask.get_or_insert(now);
        self.asked = Some(Asked { sources, first, last: now, layer });
    }

    /// What the models in use were staged from.
    fn adopted(&self) -> Sources {
        self.layers.iter().map(|l| (l.owner.clone(), l.parts.clone())).collect()
    }

    /// The finder of the layers in use, and of the retired ones their loads may still ask.
    pub(super) fn finder(&self) -> Arc<super::layers::Layers> {
        Arc::new(super::layers::Layers(self.retired.iter().map(|(l, _)| l.clone())
            .chain(self.layers.iter().map(|l| l.lazy.clone())).collect()))
    }

    /// Resources went (or changed: their old models): their layers retire, their keys still to be
    /// made are dropped, and every other resource's models stay as they are.
    pub(super) fn leave(&mut self, served: &Sources, now: Instant) -> Left {
        let gone = |l: &Layer| !serves(served, &l.owner, &l.parts);
        if !self.layers.iter().any(gone) { return Left::Nothing; }
        if self.layers.iter().any(|l| l.contested && gone(l)) { return Left::Everything; }
        let (went, stay): (Vec<Layer>, Vec<Layer>) = std::mem::take(&mut self.layers).into_iter().partition(gone);
        self.layers = stay;
        self.retire(went, now);
        Left::Layers
    }

    fn retire(&mut self, went: Vec<Layer>, now: Instant) {
        let owners: HashSet<&str> = went.iter().map(|l| l.owner.as_str()).collect();
        self.waiting.retain(|(q, _)| !owners.contains(q.0.as_str()));
        self.deferred.retain(|(q, _, _)| !owners.contains(q.0.as_str()));
        for l in &went {
            // Its models back later: their keys are made (or only routed) again, and wait for it.
            for row in l.parts.iter() {
                if let Some((key, _)) = row.3 { self.settled.remove(&key); }
            }
            l.lazy.retire();
            self.retired.push((l.lazy.clone(), now));
        }
        // What they saw load is known at once, their finders go later ([`Progress::sweep`]).
        let (finders, parts) = went.into_iter().map(|l| (l.lazy, l.parts)).unzip();
        let_go(finders, parts);
    }

    /// Retired finders whose loads are over go: whether any did (the loader then gets the
    /// finder without them).
    pub(super) fn sweep(&mut self, now: Instant) -> bool {
        let over = |(l, since): &(Arc<swaps::Lazy>, Instant)| now.saturating_duration_since(*since) >= RETIRED_FOR && l.receipts_out() == 0;
        if !self.retired.iter().any(over) { return false; }
        let (gone, stay): (Vec<_>, Vec<_>) = std::mem::take(&mut self.retired).into_iter().partition(over);
        self.retired = stay;
        let_go(gone.into_iter().map(|(l, _)| l).collect(), Vec::new());
        true
    }

    /// Whether every served resource is in use or being staged.
    fn has_all(&self, served: &Sources) -> bool {
        served.iter().all(|(o, p)| self.layers.iter().any(|l| l.owner == *o && Arc::ptr_eq(&l.parts, p))
            || self.staging.as_ref().is_some_and(|s| serves(&s.sources, o, p)))
    }

    /// Resources came or went, and those that went are out ([`Progress::leave`]): what is served
    /// and not in use yet is staged, on top of what is. A staging running goes on: what went
    /// meanwhile is left out when it is taken up.
    pub(super) fn layer(&mut self, served: Sources) {
        self.layer_at(served, Instant::now());
    }

    fn layer_at(&mut self, served: Sources, now: Instant) {
        if self.has_all(&served) {
            self.asked = None;
            self.first_ask = None;
        } else {
            self.ask(served, now, true);
        }
    }

    /// Those of `owners` whose models are in use, every key of theirs made or refused: taken out
    /// of the list. Looked at every quarter second at most.
    pub(super) fn arrived(&mut self, owners: &mut Vec<String>, now: Instant) -> Vec<String> {
        if owners.is_empty() || self.looked.is_some_and(|t| now.saturating_duration_since(t) < QUIET_LAYER) {
            return Vec::new();
        }
        self.looked = Some(now);
        let waiting: HashSet<&str> = self.waiting.iter().map(|(q, _)| q.0.as_str())
            .chain(self.deferred.iter().map(|(q, _, _)| q.0.as_str())).collect();
        let (done, rest) = std::mem::take(owners).into_iter()
            .partition(|o| !waiting.contains(o.as_str()) && self.layers.iter().any(|l| l.owner == *o));
        *owners = rest;
        done
    }

    /// Whether the finder in use (and a staging running) may stay while `served` is staged
    /// again: no resource of theirs went or changed, so only new ones came.
    pub(super) fn keeps(&self, served: &Sources) -> bool {
        self.layers.iter().all(|l| serves(served, &l.owner, &l.parts))
    }

    /// More resources came ([`Progress::keeps`] said yes): the finder in use stays, a staging
    /// running finishes and is taken up, and `served` is staged after it (later arrivals
    /// coalesce into that one ask). So a city that keeps arriving still gets its models.
    pub(super) fn restage(&mut self, served: Sources) {
        self.restage_at(served, Instant::now());
    }

    fn restage_at(&mut self, served: Sources, now: Instant) {
        if self.staging.as_ref().is_some_and(|st| !covered(&st.sources, &served)) {
            self.staging = None;
        }
        self.begin_at(served, now);
    }

    /// The asked staging, once due, goes to its worker.
    fn start_due(&mut self, now: Instant) {
        // Only what the layers in use don't have: they stay as they are.
        let adopted = self.adopted();
        self.start_due_with(now, |sources| Staging::start(move |cancelled| {
            // The hooks' one-time installs (hundreds of ms) here, not in a frame.
            super::hook::install_ahead();
            keys::hooks_ahead();
            let (stage, fresh) = match Stage::added(&sources, &adopted) {
                Some(stage) => (stage, adopted.is_empty()),
                None => (Stage::new(sources), true),
            };
            stage.run(cancelled, key_class, crate::area_reach::distance_of).map(|s| Staged { fresh, ..s })
        }));
    }

    fn start_due_with(&mut self, now: Instant, start: impl FnOnce(Sources) -> Staging) {
        if self.staging.is_some() || !self.asked.as_ref().is_some_and(|a| a.due(now)) { return; }
        let Some(asked) = self.asked.take() else { return };
        self.first_ask = None;
        let mut staging = start(asked.sources.clone());
        staging.sources = asked.sources;
        self.staging = Some(staging);
        steps::staging_begins();
    }

    /// The staging, once its worker is done (and was not cancelled), with what it staged.
    fn take_staged(&mut self) -> Option<Option<(Staged, Sources)>> {
        let done = self.staging.as_ref()?.take()?;
        let staging = self.staging.take()?;
        Some(done.map(|staged| (staged, staging.sources.clone())))
    }

    pub(super) fn cancel(&mut self) {
        let went = std::mem::take(&mut self.layers);
        let mut finders: Vec<_> = std::mem::take(&mut self.retired).into_iter().map(|(l, _)| l).collect();
        let mut parts = Vec::with_capacity(went.len());
        for l in went {
            finders.push(l.lazy);
            parts.push(l.parts);
        }
        let_go(finders, parts);
        self.asked = None;
        self.staging = None;
        self.waiting.clear();
        self.deferred.clear();
        self.settled.clear();
    }

    pub(super) fn pending(&self) -> bool { self.asked.is_some() || self.staging.is_some() || !self.waiting.is_empty() || !self.deferred.is_empty() }

    /// Deferred keys now due go back to the front of the queue, with their tries.
    fn due(&mut self, now: Instant) {
        let mut i = 0;
        while i < self.deferred.len() {
            if self.deferred[i].1 <= now {
                let (q, _, n) = self.deferred.swap_remove(i);
                self.waiting.push_front((q, n));
            } else {
                i += 1;
            }
        }
    }

    /// A key whose template the game had no model of, asked for `tried` times before: waits to
    /// be made again when due (`Ok`), or has had its tries and is given back (`Err`).
    fn defer(&mut self, q: Queued, tried: u8, now: Instant) -> Result<(), Queued> {
        if tried >= TEMPLATE_TRIES { return Err(q); }
        self.deferred.push((q, now + TEMPLATE_RETRY, tried + 1));
        Ok(())
    }

    pub(super) fn placement_pending(&self, key: u64, declared: bool, refreshing: bool) -> bool {
        declared && !self.settled.contains(&key) && (self.pending() || refreshing)
    }

    /// A registration came back: `known` when the key was registered already before it.
    fn counted(&mut self, ok: bool, known: bool) {
        match (ok, known) {
            (false, _) => self.failed += 1,
            (true, false) => self.made += 1,
            (true, true) => self.again += 1,
        }
    }

    pub(super) fn status(&self) -> String {
        let queued = self.waiting.len() + self.deferred.len();
        let (_, visit, minute) = steps::worst(Step::Frame);
        let ms = |d: Duration| d.as_secs_f64() * 1000.;
        format!("; keys queued={queued} made={} again={} failed={} worst frame={:.3} ms (visit {:.3} ms, 60s {:.3} ms){}{}",
            self.made, self.again, self.failed, ms(self.max), ms(visit), ms(minute),
            if self.staging.is_some() { " (staging on worker)" } else if self.asked.is_some() { " (staging waits for arrivals to pause)" } else { "" },
            steps::status())
    }
}

pub(super) fn advance(m: &larp_mod_api::Mod, s: &mut State) {
    steps::set_stage_this_frame(Duration::ZERO);
    if !s.registration.pending() { return; }
    let started = Instant::now();
    s.registration.due(started);
    s.registration.start_due(started);
    super::key_budget::slice(|| started.elapsed(), || {
        if s.registration.staging.is_some() {
            // The worker still staging: nothing for this unit; keys of the finder in use (one
            // kept while more resources arrive) go on below.
            let Some(done) = s.registration.take_staged() else {
                return make_one(m, s);
            };
            let Some((staged, _)) = done else { return false };
            let taken = Instant::now();
            steps::worker_staged(staged.took);
            for l in &staged.said { m.log(l); }
            s.registration.failed += staged.failed;
            s.registration.settled.extend(staged.settled);
            // Adopt the existing process mapping even when an earlier DLL
            // already registered the game's key and we may not republish it
            // (the worker opened the store already when there were pictures).
            // Layers on the ones in use (their routes and loads in flight untouched), or a fresh
            // set: the layers in use then retire (they finish only the parts whose corners went
            // in through them, ahead of the new ones).
            let fresh = staged.fresh || s.registration.layers.is_empty();
            // What went while it was staged is left out.
            let (new, gone): (Vec<Layer>, Vec<Layer>) = staged.layers.into_iter()
                .partition(|l| serves(&s.served, &l.owner, &l.parts));
            let ready: Vec<Queued> = staged.ready.into_iter().filter(|q| new.iter().any(|l| l.owner == q.0)).collect();
            let again = gone.iter().any(|l| l.contested);
            let (finders, parts) = gone.into_iter().map(|l| (l.lazy, l.parts)).unzip();
            let_go(finders, parts);
            if again {
                // One of them had what another wanted too: that one's turn.
                s.registration.begin(s.served.clone());
                return false;
            }
            // Keys the game thread made after the worker looked: their routes bound before the
            // finder is published.
            for q in &ready {
                if let Some(slot) = keys::known_slot(q.1) { let _ = q.3.set(slot); }
            }
            let old = if fresh { std::mem::take(&mut s.registration.layers) } else { Vec::new() };
            s.registration.retired.extend(old.iter().map(|l| (l.lazy.clone(), taken)));
            s.registration.layers.extend(new);
            let active: Arc<dyn super::Live> = s.registration.finder();
            let swapped = steps::time(Step::HookSwap, || super::after_shape_hook(
                || super::hook::set(Some(active.clone() as Arc<dyn super::hook::Find>)),
                // Layers: only their keys (the older layers' keys made or still waiting go on).
                // A fresh set: all of them, in its order.
                || {
                    let new = ready.into_iter().map(|q| (q, 0));
                    if fresh { s.registration.waiting = new.collect(); } else {
                        s.registration.waiting.extend(new);
                        // A player who was moved: what is near now goes before what still waits.
                        reorder(s.registration.waiting.make_contiguous(), key_class, crate::area_reach::distance_of);
                    }
                },
            ));
            steps::note(Step::StageTake, taken.elapsed());
            if let Err(e) = swapped {
                if !s.stuck { m.log(&format!("models: the server's models can't be used here ({e}); no keys registered")); }
                s.stuck = true;
                s.registration.cancel();
                return false;
            }
            if fresh {
                // What the finders it replaces grew stays known, as `off` does. Layers retire
                // rather than going off: nothing of a load in flight is left half ours. Another
                // kind of finder (none normally: `off` took it) goes off.
                let retiring = !old.is_empty();
                for l in &old { l.lazy.retire(); }
                let (finders, parts) = old.into_iter().map(|l| (l.lazy, l.parts)).unzip();
                let_go(finders, parts);
                if let Some(old) = s.active.take() && !retiring {
                    old.disable();
                    super::keep(&mut super::KEPT.lock().unwrap_or_else(|e| e.into_inner()), old.keyed_grown(None));
                }
                s.registration.deferred.clear();
            }
            s.active = Some(active);
            s.from_server = true;
            s.stuck = false;
            return !s.registration.waiting.is_empty();
        }
        make_one(m, s)
    });
    let took = started.elapsed();
    s.registration.max = s.registration.max.max(took);
    steps::note(Step::Frame, took);
    steps::set_stage_this_frame(took);
}

/// One waiting key made: whether more wait.
fn make_one(m: &larp_mod_api::Mod, s: &mut State) -> bool {
    // The parts were chosen again: what waits goes on in the order of now.
    if with_way(|w| w.moved.swap(false, Ordering::AcqRel)) {
        reorder(s.registration.waiting.make_contiguous(), key_class, crate::area_reach::distance_of);
    }
    // Chosen on slots still on their way back: they wait for them, in their order.
    if s.registration.waiting.front().is_some_and(|(q, _)|
        keys::known_slot(q.1).is_none() && super::waits_for_slots(crate::area_reach::distance_of(&q.0))) {
        return false;
    }
    let Some((queued, tried)) = s.registration.waiting.pop_front() else { return false };
    // make holds the native lock for one registration and publishes the key
    // only after the shape hook and route are ready.
    let known = keys::known_slot(queued.1).is_some();
    let result = steps::time(Step::KeyMake, || keys::make(queued.1, queued.2, &queued.3));
    let queued = match &result {
        Err(e) if waits(e) => {
            // No template yet: ask the game for it. No info cell: keys given back free some.
            // Either way the key is made again later (not in this slice).
            let like = queued.2;
            let ask = e == keys::NO_TEMPLATE;
            if !ask && !s.registration.pool_full_said {
                s.registration.pool_full_said = true;
                m.log("models: the game's model info pool is nearly full: new keys wait for cells to come back");
            }
            match s.registration.defer(queued, tried, Instant::now()) {
                Ok(()) => {
                    if ask { crate::world::load_model(m, like); }
                    return !s.registration.waiting.is_empty();
                }
                Err(q) => q,
            }
        }
        _ => queued,
    };
    let (owner, key, like, _route, picture) = queued;
    s.registration.settled.insert(key);
    s.registration.counted(result.is_ok(), known);
    match result {
        Ok(slot) => {
            s.registration.pool_full_said = false;
            // Every key is routed: one with no picture wears grey (pictures.rs), never the
            // template's own picture.
            let routes = s.picture_routes.get_or_insert_with(|| Arc::new(Vec::new()));
            // Made again by a later staging: its route once.
            let routes = Arc::make_mut(routes);
            routes.retain(|r| r.0 != key);
            routes.push((key, like, picture, slot));
        }
        Err(e) => {
            m.log(&format!("models: [{owner}] {key:016x}: {e}"));
        }
    }
    !s.registration.waiting.is_empty()
}

/// What a key is for: collision (a key with its own collision mesh: the ground and what stands on
/// it), another solid model, or a walk-through look. [`turn`] orders keys by it.
fn key_class(key: u64) -> u8 {
    if super::mesh_bound::of(key).is_some() { 0 } else if super::solid(key) { 1 } else { 2 }
}

/// Where a key comes in the order keys are made when the game's shape slots can't take them all: the
/// parts near the player before all others ([`super::NEAR_PART`]), in each lot what is solid first, then
/// the nearest. (Solids before every look on the whole map, as it was, gave the ground of a part a
/// kilometre ahead its key before the house 180 m ahead.)
pub(crate) fn turn(class: u8, distance: f32) -> (bool, u8, Far) {
    (distance > super::NEAR_PART, class, Far(distance))
}

/// `ready` keys in the order they are made: by [`turn`] (`distance` of the owner), then as staged.
fn in_order(ready: Vec<Queued>, class: impl Fn(u64) -> u8, distance: impl Fn(&str) -> f32) -> Vec<Queued> {
    let mut ready: Vec<_> = ready.into_iter().map(|q| (q, 0)).collect();
    reorder(&mut ready, class, distance);
    ready.into_iter().map(|(q, _)| q).collect()
}

/// [`in_order`] for keys that wait already (each with its tries).
fn reorder(waiting: &mut [(Queued, u8)], class: impl Fn(u64) -> u8, distance: impl Fn(&str) -> f32) {
    let mut far = std::collections::HashMap::new();
    for (q, _) in waiting.iter() {
        if !far.contains_key(&q.0) { far.insert(q.0.clone(), distance(&q.0)); }
    }
    waiting.sort_by_cached_key(|(q, _)| turn(class(q.1), far[&q.0]));
}

/// A distance as something to sort by.
#[derive(PartialEq)]
pub(crate) struct Far(f32);
impl Eq for Far {}
impl PartialOrd for Far {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> { Some(self.cmp(o)) }
}
impl Ord for Far {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering { self.0.total_cmp(&o.0) }
}

/// Whether a key that couldn't be made now waits to be made again: its template isn't known yet,
/// or the game's model info pool has no cell to spare (making it anyway would stop the game).
fn waits(e: &str) -> bool {
    e == keys::NO_TEMPLATE || e == keys::INFO_POOL_FULL
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_without_an_info_cell_waits_like_one_without_a_template() {
        assert!(waits(keys::NO_TEMPLATE));
        assert!(waits(keys::INFO_POOL_FULL));
        assert!(!waits("the template is not a drawable or fragment"));
    }

    #[test]
    fn a_key_waiting_for_its_template_is_pending_until_due() {
        let mut progress = Progress::new();
        let t = Instant::now();
        let q = |key| -> Queued { ("r".into(), key, 7, swaps::SlotRoute::default(), None) };
        progress.deferred.push((q(1), t + TEMPLATE_RETRY, 3));
        progress.deferred.push((q(2), t + 2 * TEMPLATE_RETRY, 1));
        assert!(progress.pending(), "a deferred key keeps the registration pending");
        progress.due(t);
        assert!(progress.waiting.is_empty());
        progress.due(t + TEMPLATE_RETRY);
        assert_eq!(progress.waiting.iter().map(|(q, n)| (q.1, *n)).collect::<Vec<_>>(), [(1, 3)]);
        assert_eq!(progress.deferred.len(), 1);
        progress.cancel();
        assert!(!progress.pending());
    }

    #[test]
    fn due_keys_left_queued_by_a_slice_keep_their_tries_into_the_next() {
        let mut progress = Progress::new();
        let t = Instant::now();
        let q = |key| -> Queued { ("r".into(), key, 7, swaps::SlotRoute::default(), None) };
        for (key, n) in [(1, 5), (2, 9), (3, TEMPLATE_TRIES)] {
            progress.deferred.push((q(key), t, n));
        }
        // Tick 1: all three due; the slice ends after one (still no template: deferred again).
        progress.due(t);
        assert_eq!(progress.waiting.len(), 3);
        let (first, tried) = progress.waiting.pop_front().unwrap();
        let first_key = first.1;
        assert!(progress.defer(first, tried, t).is_ok());
        // Tick 2 (nothing newly due): the two left over still carry their counts.
        progress.due(t);
        let mut left: Vec<(u64, u8)> = progress.waiting.iter().map(|(q, n)| (q.1, *n)).collect();
        left.sort();
        let mut want: Vec<(u64, u8)> = [(1, 5), (2, 9), (3, TEMPLATE_TRIES)].into_iter().filter(|&(k, _)| k != first_key).collect();
        want.sort();
        assert_eq!(left, want, "not back to zero");
        while let Some((q, tried)) = progress.waiting.pop_front() {
            let key = q.1;
            match progress.defer(q, tried, t) {
                Ok(()) => assert!(tried < TEMPLATE_TRIES, "{key}"),
                Err(q) => assert_eq!((q.1, tried), (3, TEMPLATE_TRIES), "only the key out of tries fails"),
            }
        }
        // The deferred ones count on from theirs.
        let mut counts: Vec<(u64, u8)> = progress.deferred.iter().map(|(q, _, n)| (q.1, *n)).collect();
        counts.sort();
        assert_eq!(counts, [(1, 6), (2, 10)]);
    }

    #[test]
    fn a_map_look_between_slices_only_retries_the_keys_that_settled() {
        let mut progress = Progress::new();
        progress.begin(Vec::new());
        assert!(progress.placement_pending(1, true, false));
        assert!(progress.placement_pending(2, true, false));
        assert!(!progress.placement_pending(3, false, false));
        // Key 1 was made by this slice; key 2 is still paused.
        progress.settled.insert(1);
        assert!(!progress.placement_pending(1, true, false));
        assert!(progress.placement_pending(2, true, false));
        // A refused registration likewise becomes eligible for the normal
        // validity check, which refuses it instead of deferring it forever.
        progress.settled.insert(2);
        assert!(!progress.placement_pending(2, true, false));
        progress.cancel();
        assert!(!progress.placement_pending(2, true, false));
    }

    #[test]
    fn staged_keys_keep_order_and_conflicts_do_not_block_later_keys() {
        let json = super::super::sent_tests::data();
        let picture = Arc::new(pictures::Source::staging_fixture());
        let row = |key| {
            let (mut p, st) = super::super::sent(&json).unwrap().0.pop().unwrap();
            if key == 3 { p.corners[0].uv = Some([0.5, 1.0]); }
            let plan = super::super::grow::plan(&p).map(Arc::new);
            (Arc::new(p), st, plan, Some((key, 7)), (key == 3).then(|| picture.clone()))
        };
        let source = vec![
            ("alpha".into(), Arc::new(vec![row(9), row(3), row(5)])),
            ("beta".into(), Arc::new(vec![row(5)])),
        ];
        let mut stage = Stage::new(source);
        let mut failed = 0;
        let mut settled = KeySet::new();
        assert!(stage.step(|_| {}, &mut failed, &mut settled));
        assert!(stage.ready.is_empty(), "one staging unit does not publish a key");
        while stage.step(|_| {}, &mut failed, &mut settled) {}
        assert_eq!(failed, 1);
        assert_eq!(settled, KeySet::from([5]), "only the rejected key settled, not queued keys");
        assert_eq!(stage.ready.iter().map(|x| x.1).collect::<Vec<_>>(), [3, 9]);
        assert!(Arc::ptr_eq(stage.ready[0].4.as_ref().unwrap(), &picture));
        assert!(stage.ready[1].4.is_none());
        assert_eq!(stage.lazies[&0].staged_uv(3), Some([0.5, 1.0]));
        assert_eq!(stage.contested, HashSet::from([0, 1]), "both wanted key 5");

        let mut progress = Progress::new();
        progress.waiting = stage.ready.into_iter().map(|q| (q, 0)).collect();
        assert!(progress.pending());
        progress.cancel();
        assert!(!progress.pending(), "resource cancellation discards pending keys");
    }

    #[test]
    fn collision_keys_and_near_resources_are_made_first() {
        let q = |owner: &str, key: u64| -> Queued { (owner.into(), key, 0, swaps::SlotRoute::default(), None) };
        // Keys 1x: collision meshes, 2x: solid, 3x: walk-through; areas a (900 m), b (0 m), c (300 m).
        let ready = vec![q("a", 31), q("a", 11), q("b", 31 + 1), q("c", 21), q("b", 22), q("c", 12), q("a", 21)];
        let class = |k: u64| (k / 10) as u8 - 1;
        let distance = |o: &str| match o { "a" => 900.0, "b" => 0.0, _ => 300.0 };
        let got: Vec<(String, u64)> = in_order(ready, class, distance).into_iter().map(|q| (q.0, q.1)).collect();
        let want = [("b", 22), ("b", 32), ("c", 12), ("a", 11), ("c", 21), ("a", 21), ("a", 31)];
        assert_eq!(got, want.map(|(o, k)| (o.to_owned(), k)), "what is near whole, before the ground far off");
    }

    #[test]
    fn a_staging_runs_on_its_worker_and_puts_its_keys_in_order() {
        let json = super::super::sent_tests::data();
        let row = |key| {
            let (p, st) = super::super::sent(&json).unwrap().0.pop().unwrap();
            let plan = super::super::grow::plan(&p).map(Arc::new);
            (Arc::new(p), st, plan, Some((key, 7)), None)
        };
        let sources: Sources = vec![("far".into(), Arc::new(vec![row(21)])), ("near".into(), Arc::new(vec![row(22)]))];
        let staging = Staging::start(move |c| Stage::new(sources).run(c, |_| 0, |o| if o == "near" { 0.0 } else { 9.0 }));
        let staged = loop {
            if let Some(done) = staging.take() { break done.expect("not cancelled"); }
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(staged.ready.iter().map(|q| q.1).collect::<Vec<_>>(), [22, 21], "nearest first");
        assert_eq!((staged.failed, staged.settled.len()), (0, 0));
        assert!(staging.take().is_none(), "taken once");
    }

    #[test]
    fn a_cancelled_staging_stops_and_gives_nothing() {
        let json = super::super::sent_tests::data();
        let (p, st) = super::super::sent(&json).unwrap().0.pop().unwrap();
        let plan = super::super::grow::plan(&p).map(Arc::new);
        let p = Arc::new(p);
        let rows: Vec<Served> = (0..50).map(|k| (p.clone(), st, plan.clone(), Some((k, 7)), None)).collect();
        let stage = Stage::new(vec![("r".into(), Arc::new(rows))]);
        let cancelled = AtomicBool::new(true);
        assert!(stage.run(&cancelled, |_| 0, |_| 0.0).is_none());
        // Dropping a staging (cancel) raises its flag for its worker.
        let staging = Staging::start(|c| {
            while !c.load(Ordering::Acquire) { std::thread::sleep(Duration::from_millis(1)); }
            None
        });
        let flag = staging.cancelled.clone();
        let done = staging.done.clone();
        drop(staging);
        assert!(flag.load(Ordering::Acquire));
        join_workers();
        assert!(matches!(*done.lock().unwrap(), Some(None)), "the worker saw the cancel and ended");
    }

    #[test]
    fn a_progress_with_its_staging_on_the_worker_is_pending_until_cancelled() {
        let mut progress = Progress::new();
        let t = Instant::now();
        progress.begin_at(Vec::new(), t);
        assert!(progress.pending());
        assert!(progress.status().contains("(staging waits for arrivals to pause)"), "{}", progress.status());
        progress.start_due(t + QUIET);
        assert!(progress.pending());
        assert!(progress.status().contains("(staging on worker)"), "{}", progress.status());
        progress.cancel();
        assert!(!progress.pending());
    }

    #[test]
    fn a_city_arriving_resource_by_resource_is_staged_a_few_times_not_on_every_arrival() {
        let mut progress = Progress::new();
        let t = Instant::now();
        let mut begun = 0;
        // 107 resources, one every half second (a live city), each arrival a refresh: cancel + ask.
        for i in 0..107u64 {
            let now = t + Duration::from_millis(500 * i);
            progress.cancel();
            progress.begin_at(Vec::new(), now);
            progress.start_due(now + Duration::from_millis(1));
            if progress.staging.take().is_some() { begun += 1; }
        }
        assert!(progress.staging.is_none() && progress.asked.is_some());
        assert_eq!(begun, 5, "one per MOST_WAIT while they arrive");
        // They stop: begun once more after the quiet.
        let end = t + Duration::from_millis(500 * 106);
        progress.start_due(end + QUIET - Duration::from_millis(1));
        assert!(progress.staging.is_none(), "not before the quiet");
        progress.start_due(end + QUIET);
        assert!(progress.staging.is_some() && progress.asked.is_none());
        progress.cancel();
        assert!(!progress.pending());
    }

    /// A staging the test finishes itself: its result slot.
    fn fake_staging() -> (Staging, Arc<Mutex<Option<Option<Staged>>>>) {
        let done = Arc::new(Mutex::new(None));
        (Staging { done: done.clone(), cancelled: Arc::new(AtomicBool::new(false)), sources: Vec::new() }, done)
    }

    /// A layer of `parts`, its finder made as a staging makes it.
    fn layer_of((owner, parts): (String, Arc<Vec<Served>>)) -> Layer {
        let staged = Stage::new(vec![(owner, parts)]).run(&AtomicBool::new(false), |_| 0, |_| 0.0).unwrap();
        staged.layers.into_iter().next().unwrap()
    }

    fn queued(owner: &str, key: u64) -> Queued { (owner.into(), key, 7, swaps::SlotRoute::default(), None) }

    #[test]
    fn a_resource_that_stops_takes_only_its_own_layer_out() {
        let served: Sources = (0..5u64).map(|i| (format!("r{i}"), rows_of(Some(100 + i)))).collect();
        let mut p = Progress::new();
        p.layers = served.iter().cloned().map(layer_of).collect();
        let before: Vec<_> = p.layers.iter().map(|l| l.lazy.clone()).collect();
        p.settled = (100..105).collect();
        p.waiting = [(queued("r2", 102), 0), (queued("r3", 103), 0)].into();
        p.deferred = vec![(queued("r2", 102), Instant::now(), 1)];
        let t = Instant::now();
        assert_eq!(p.leave(&served, t), Left::Nothing);
        let mut now = served.clone();
        now.remove(2);
        assert_eq!(p.leave(&now, t), Left::Layers);
        // The others' finders are the very same, and nothing is staged again.
        assert_eq!(p.layers.len(), 4);
        assert!(p.layers.iter().zip([0, 1, 3, 4]).all(|(l, i)| Arc::ptr_eq(&l.lazy, &before[i]) && !l.lazy.is_retiring()));
        p.layer_at(now.clone(), t);
        assert!(p.asked.is_none() && p.staging.is_none(), "nothing new to stage");
        // Its keys no longer wait, and wait for a staging if it comes back.
        assert_eq!(p.waiting.iter().map(|(q, _)| q.1).collect::<Vec<_>>(), [103]);
        assert!(p.deferred.is_empty() && !p.settled.contains(&102) && p.settled.contains(&103));
        // Its finder stays for loads that began through it, then goes; the finder shows both.
        assert!(before[2].is_retiring());
        assert_eq!(p.finder().0.len(), 5);
        let mut routed = Vec::new();
        super::super::Live::each_key(&*p.finder(), &mut |k| routed.push(k));
        assert!(!routed.contains(&102) && routed.contains(&103));
        assert!(!p.sweep(t + RETIRED_FOR / 2));
        assert!(p.sweep(t + RETIRED_FOR));
        assert_eq!(p.finder().0.len(), 4);
        join_workers();
        assert_eq!(Arc::strong_count(&before[2]), 1, "nobody holds a finder that went");
    }

    #[test]
    fn a_resource_back_in_reach_is_staged_alone_and_soon() {
        let served: Sources = (0..4u64).map(|i| (format!("r{i}"), rows_of(Some(200 + i)))).collect();
        let mut p = Progress::new();
        p.layers = served[..3].iter().cloned().map(layer_of).collect();
        let t = Instant::now();
        p.layer_at(served.clone(), t);
        let mut staged_of = None;
        p.start_due_with(t + QUIET_LAYER - Duration::from_millis(1), |_| unreachable!("not before the quiet"));
        p.start_due_with(t + QUIET_LAYER, |s| { staged_of = Some(s); fake_staging().0 });
        let stage = Stage::added(&staged_of.unwrap(), &p.adopted()).unwrap();
        assert_eq!(stage.sources.iter().map(|(o, _)| o.as_str()).collect::<Vec<_>>(), ["r3"]);
        // One that goes while it runs leaves the staging alone: it is left out when it is taken.
        let mut now = served.clone();
        now.remove(0);
        assert_eq!(p.leave(&now, t), Left::Layers);
        p.staging.as_mut().unwrap().sources = served.clone();
        p.layer_at(now, t);
        assert!(p.staging.is_some() && p.asked.is_none());
        join_workers();
    }

    #[test]
    fn a_resource_that_had_what_another_wants_has_everything_staged_again() {
        let served: Sources = vec![("a".into(), rows_of(None)), ("b".into(), rows_of(None)), ("c".into(), rows_of(Some(3)))];
        let staged = Stage::new(served.clone()).run(&AtomicBool::new(false), |_| 0, |_| 0.0).unwrap();
        assert_eq!(staged.layers.iter().map(|l| l.contested).collect::<Vec<_>>(), [true, true, false]);
        let mut p = Progress::new();
        p.layers = staged.layers;
        // c shares nothing: only its layer goes. a had the stock part b wants: b's turn.
        assert_eq!(p.leave(&served[..2].to_vec(), Instant::now()), Left::Layers);
        assert_eq!(p.leave(&served[1..2].to_vec(), Instant::now()), Left::Everything);
        join_workers();
    }

    #[test]
    fn flying_through_a_city_never_stages_a_part_twice() {
        // 100 m/s over 200 m parts, 5 in reach: every 2 s one comes and one goes, 200 times.
        let parts: Sources = (0..205u64).map(|i| (format!("p{i:03}"), rows_of(Some(1000 + i)))).collect();
        let mut p = Progress::new();
        let (t, mut stagings, mut most) = (Instant::now(), 0, 0);
        for i in 0..200usize {
            let served: Sources = parts[i..i + 5].to_vec();
            let now = t + Duration::from_secs(2 * i as u64);
            assert_ne!(p.leave(&served, now), Left::Everything);
            p.layer_at(served.clone(), now);
            let mut new = Vec::new();
            let adopted = p.adopted();
            p.start_due_with(now + QUIET_LAYER, |s| {
                new = Stage::added(&s, &adopted).unwrap().run(&AtomicBool::new(false), |_| 0, |_| 0.0).unwrap().layers;
                fake_staging().0
            });
            p.staging = None;
            stagings += new.len();
            p.layers.extend(new);
            p.sweep(now + Duration::from_secs(1));
            most = most.max(p.finder().0.len());
            assert!(p.has_all(&served));
        }
        assert_eq!(stagings, 204, "each part once");
        assert!(most <= 7, "what went is let go of: {most}");
        join_workers();
    }

    /// One part comes and one goes, as [`flying_through_a_city_never_stages_a_part_twice`] has it.
    fn move_on(p: &mut Progress, served: Sources, now: Instant) {
        p.leave(&served, now);
        p.layer_at(served, now);
        let (mut new, adopted) = (Vec::new(), p.adopted());
        p.start_due_with(now + QUIET_LAYER, |s| {
            new = Stage::added(&s, &adopted).unwrap().run(&AtomicBool::new(false), |_| 0, |_| 0.0).unwrap().layers;
            fake_staging().0
        });
        p.staging = None;
        p.layers.extend(new);
        for row in p.layers.iter().flat_map(|l| l.parts.iter()) {
            if let Some((key, _)) = row.3 { p.settled.insert(key); }
        }
        p.sweep(now + Duration::from_secs(1));
    }

    #[test]
    fn twenty_kilometres_through_a_map_hold_no_more_than_two() {
        use std::sync::Weak;
        // 200 m parts, 5 in reach, one of them new every 200 m. Read when they come near, as the
        // workers do: nothing but the progress holds them.
        let mut p = Progress::new();
        let mut served = Sources::new();
        let mut read: Vec<(Weak<Vec<Served>>, Weak<super::super::format::Part>, Weak<swaps::Lazy>)> = Vec::new();
        let t = Instant::now();
        let mut held = Vec::new();
        for i in 0..100u64 {
            let rows = rows_of(Some(5000 + i));
            let part = Arc::downgrade(&rows[0].0);
            read.push((Arc::downgrade(&rows), part, Weak::new()));
            served.push((format!("p{i:03}"), rows));
            if served.len() > 5 { super::super::let_go_of(&mut served, |o| o == format!("p{:03}", i - 5)); }
            move_on(&mut p, served.clone(), t + Duration::from_secs(2 * i));
            read.last_mut().unwrap().2 = Arc::downgrade(&p.layers.iter().find(|l| l.owner == format!("p{i:03}")).unwrap().lazy);
            join_workers();
            held.push((read.iter().filter(|r| r.0.strong_count() > 0).count(), read.iter().filter(|r| r.1.strong_count() > 0).count(),
                read.iter().filter(|r| r.2.strong_count() > 0).count(), p.settled.len(), p.layers.len()));
        }
        assert_eq!(held[99], held[10], "at 20 km what it was at 2 km");
        let (sources, parts, finders, settled, layers) = held[99];
        assert_eq!((sources, settled, layers), (5, 5, 5));
        // A finder stays for the loads that began through it, and holds its parts so long.
        assert!(parts <= 7 && finders <= 7, "{parts} parts, {finders} finders");
    }

    /// The same drive with a real map's parts, in bytes: `PARTS_DIR=<a server's resources/.cache>
    /// cargo test -p sixm --release --lib real_drive -- --ignored --nocapture` (by itself).
    #[test]
    #[ignore]
    fn real_drive() {
        let dir = std::path::PathBuf::from(std::env::var("PARTS_DIR").unwrap());
        let files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|f| f.path())
            .filter(|p| p.extension().is_some_and(|e| e == "z")).collect();
        let mut p = Progress::new();
        let mut served = Sources::new();
        let (t, start) = (Instant::now(), crate::world_markers::tests::live_bytes());
        let mut at = Vec::new();
        // One of 200 m a step, ten in reach: 20 km. Past the map's end it starts over.
        for i in 0..100usize {
            let bundle: larp_net::proto::Bundle = serde_json::from_slice(
                &larp_net::proto::unpack(&std::fs::read(&files[i % files.len()]).unwrap(), 64 << 20).unwrap()).unwrap();
            let models = sixm_script::content::declared(&bundle.files).unwrap().1;
            let (input, _) = sixm_script::content::model_inputs(&models, &bundle.files, larp_net::proto::MAX_BUNDLE);
            let (rows, _, _) = super::super::read_served("p", &input, &|| true).unwrap();
            drop((models, input));
            drop(bundle);
            served.push((format!("p{i:03}"), Arc::new(rows)));
            if served.len() > 10 {
                let gone = served[0].1.iter().filter_map(|r| r.3.map(|(k, _)| k)).collect::<Vec<_>>();
                super::super::let_go_of(&mut served, |o| o == format!("p{:03}", i - 10));
                // As the give-back does once the game let go of them.
                for key in gone { super::super::mesh_bound::forget_now(key); }
            }
            move_on(&mut p, served.clone(), t + Duration::from_secs(5 * i as u64));
            join_workers();
            at.push((crate::world_markers::tests::live_bytes() - start) as f64 / 1e6);
            if i % 10 == 9 { println!("{:4.1} km: {:7.1} MB held for {} parts", (i + 1) as f64 / 5., at[i], served.len()); }
        }
        // The parts differ in size: a window of ten against the windows around 2 km, one round of the map on.
        let round = files.len();
        println!("the same ten parts, a round of the map later: {:.1} MB, then {:.1} MB", at[20], at[20 + round]);
        assert!(at[20 + round] < at[20] * 1.05 + 1.);
    }

    #[test]
    fn a_resources_server_props_are_made_again_once_its_own_keys_are() {
        let mut p = Progress::new();
        p.layers = ["a", "b"].map(|o| layer_of((o.into(), rows_of(Some(o.len() as u64))))).into();
        p.waiting = [(queued("b", 9), 0)].into();
        let mut owners = vec!["a".to_owned(), "b".into(), "not yet".into()];
        let t = Instant::now();
        assert_eq!(p.arrived(&mut owners, t), ["a"]);
        p.waiting.clear();
        assert!(p.arrived(&mut owners, t + Duration::from_millis(9)).is_empty(), "not every frame");
        assert_eq!(p.arrived(&mut owners, t + QUIET_LAYER), ["b"]);
        assert_eq!(owners, ["not yet"]);
    }

    fn staged() -> Staged {
        Staged { layers: Vec::new(), fresh: false, ready: Vec::new(), failed: 0, settled: KeySet::new(), said: Vec::new(),
            took: Duration::ZERO }
    }

    #[test]
    fn only_new_resources_keep_what_was_staged() {
        let a: Arc<Vec<Served>> = Arc::new(Vec::new());
        let b: Arc<Vec<Served>> = Arc::new(Vec::new());
        let old: Sources = vec![("a".into(), a.clone())];
        assert!(covered(&old, &vec![("a".into(), a.clone()), ("b".into(), b.clone())]), "one came");
        assert!(!covered(&old, &vec![("b".into(), b.clone())]), "one went");
        assert!(!covered(&old, &vec![("a".into(), Arc::new(Vec::new()))]), "one changed");
        assert!(covered(&Vec::new(), &Vec::new()));
    }

    #[test]
    fn a_city_that_keeps_arriving_still_gets_its_finders_taken_up() {
        // A resource every 0.5 s for a minute; each staging takes 2 s on its worker (slower than
        // the gap). Every arrival restages (only new ones: the running staging stays).
        let mut progress = Progress::new();
        let t = Instant::now();
        let mut served: Sources = Vec::new();
        let mut running: Option<(Arc<Mutex<Option<Option<Staged>>>>, Instant)> = None;
        let mut adopted = Vec::new();
        for i in 0..120u64 {
            let now = t + Duration::from_millis(500 * i);
            served.push((format!("r{i:03}"), Arc::new(Vec::new())));
            assert!(progress.keeps(&served), "only new ones came");
            progress.restage_at(served.clone(), now);
            if let Some((done, since)) = &running
                && now.saturating_duration_since(*since) >= Duration::from_secs(2) {
                *done.lock().unwrap() = Some(Some(staged()));
            }
            if let Some(Some((_, sources))) = progress.take_staged() {
                running = None;
                adopted.push((i, sources.len()));
                progress.layers = sources.into_iter().map(layer_of).collect();
            }
            progress.start_due_with(now, |_| {
                let (st, done) = fake_staging();
                running = Some((done, now));
                st
            });
        }
        // Taken up all through the stream, each with more of the city than the last.
        assert!(adopted.len() >= 5, "{adopted:?}");
        assert!(adopted[0].0 < 30, "the first within 15 s: {adopted:?}");
        assert!(adopted.windows(2).all(|w| w[0].1 < w[1].1), "{adopted:?}");
        // One went: the finder in use can't stay.
        served.remove(0);
        assert!(!progress.keeps(&served));
    }

    #[test]
    fn a_restage_that_drops_a_resource_cancels_the_running_staging() {
        let mut progress = Progress::new();
        let t = Instant::now();
        let a: Sources = vec![("a".into(), Arc::new(Vec::new()))];
        progress.restage_at(a.clone(), t);
        progress.start_due_with(t + QUIET, |_| fake_staging().0);
        assert!(progress.staging.is_some());
        progress.restage_at(vec![("b".into(), Arc::new(Vec::new()))], t + QUIET);
        assert!(progress.staging.is_none(), "staged from a resource that went");
        assert!(progress.asked.is_some());
    }

    fn rows_of(key: Option<u64>) -> Arc<Vec<Served>> {
        let json = super::super::sent_tests::data();
        let (p, st) = super::super::sent(&json).unwrap().0.pop().unwrap();
        let plan = super::super::grow::plan(&p).map(Arc::new);
        Arc::new(vec![(Arc::new(p), st, plan, key.map(|k| (k, 7)), None)])
    }

    fn said_of(stage: Stage) -> Vec<String> {
        stage.run(&AtomicBool::new(false), |_| 0, |_| 0.0).unwrap().said
    }

    #[test]
    fn a_layer_stages_only_new_resources_and_a_shared_key_stages_everything() {
        let old: Sources = vec![("a".into(), rows_of(Some(1)))];
        let served: Sources = vec![old[0].clone(), ("b".into(), rows_of(Some(2)))];
        let staged = Stage::added(&served, &old).unwrap().run(&AtomicBool::new(false), |_| 0, |_| 0.0).unwrap();
        assert_eq!(staged.ready.iter().map(|q| q.1).collect::<Vec<_>>(), [2], "a's key 1 is not made again");
        let [layer] = staged.layers.as_slice() else { panic!("one resource, one layer") };
        assert!(layer.owner == "b" && !layer.contested && layer.lazy.has_key(2) && !layer.lazy.has_key(1));
        // A new resource with parts of a key an older layer has: staged at once, the key fails
        // as a whole (as in every game): everything afresh, not a layer.
        let served: Sources = vec![old[0].clone(), ("c".into(), rows_of(Some(1)))];
        assert!(Stage::added(&served, &old).is_none());
    }

    #[test]
    fn a_stock_part_two_resources_change_goes_by_name_whatever_order_they_arrive_in() {
        let (a, b) = (rows_of(None), rows_of(None));
        let both: Sources = vec![("a".into(), a.clone()), ("b".into(), b.clone())];
        // Both at once: "a" wins, "b"'s is skipped.
        let at_once = said_of(Stage::new(both.clone()));
        assert!(at_once.iter().any(|l| l.contains("[b] a stock part another resource already changes")), "{at_once:?}");
        // One after the other, in either order: no layer, everything afresh, as at once.
        assert!(Stage::added(&both, &vec![("a".into(), a.clone())]).is_none());
        assert!(Stage::added(&both, &vec![("b".into(), b.clone())]).is_none());
    }

    /// One stock part's rows with its corner block's fingerprint changed (its triangles the same).
    fn other_corners(rows: &Arc<Vec<Served>>) -> Arc<Vec<Served>> {
        let mut rows = (**rows).clone();
        for (p, st, _, _, _) in &mut rows {
            st.target.vertices.sha256[0] ^= 0xFF;
            Arc::make_mut(p).target = st.target;
        }
        Arc::new(rows)
    }

    #[test]
    fn parts_sharing_only_a_triangle_block_go_by_name_whatever_order_they_arrive_in() {
        let a = rows_of(None);
        let b = other_corners(&rows_of(None));
        assert_ne!(a[0].1.target.vertices, b[0].1.target.vertices);
        assert_eq!(a[0].1.target.indices, b[0].1.target.indices);
        let both: Sources = vec![("a".into(), a.clone()), ("b".into(), b.clone())];
        // At once, both are staged (distinct corners): a load's triangles go with its corners.
        let at_once = Stage::new(both.clone()).run(&AtomicBool::new(false), |_| 0, |_| 0.0).unwrap();
        assert!(at_once.said.is_empty(), "{:?}", at_once.said);
        // One after the other, in either order: the shared triangle block makes it a stage of
        // everything at once, never a layer whose arrival order would decide.
        assert!(Stage::added(&both, &vec![("a".into(), a.clone())]).is_none());
        assert!(Stage::added(&both, &vec![("b".into(), b.clone())]).is_none());
        // A resource sharing nothing is still a layer.
        let c = rows_of(Some(3));
        let three: Sources = vec![("a".into(), a.clone()), ("c".into(), c)];
        assert!(Stage::added(&three, &vec![("a".into(), a)]).is_some());
    }

    #[test]
    fn a_key_registered_already_counts_as_again_not_as_made() {
        // A live drive made 7,518 "made" of 2,245 keys: every restaging counted each key again.
        let mut p = Progress::new();
        p.counted(true, false);
        p.counted(true, true);
        p.counted(true, true);
        p.counted(false, false);
        assert!(p.status().contains("made=1 again=2 failed=1"), "{}", p.status());
    }
}
