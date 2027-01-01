//! Which area resources this game runs: those whose map is near the player.
//!
//! A server may run any number of area resources (a whole city, cut into parts). A game is told
//! of each one with its area (larp-net `ResourceRef::area`) and what running it costs
//! (`ResourceRef::cost`: model keys, bytes, pictures), and fetches, runs and takes the models of
//! those within [`Area::take`] of the player, nearest first, while what they cost fits what this
//! game really has room for ([`Budget`]: free model-store slots, memory, picture records, read at
//! run time). There is no fixed count: 500 small parts or 5 big ones, whatever fits. One runs
//! until the player is more than [`Area::keep`] from it, so a player on an edge doesn't make it
//! come and go. Then it is stopped like any resource: its map objects go and its models are let
//! go.

use sixm_script::content::Area;
use std::collections::{BTreeMap, BTreeSet};

/// How often the choice is made again.
pub const EVERY: std::time::Duration = std::time::Duration::from_secs(1);
/// The same while the player is held on the way into a map: only a few parts are asked for at once,
/// and they wait for all of them.
pub const EVERY_HELD: std::time::Duration = std::time::Duration::from_millis(150);
/// The same for a player faster than [`FAST`]: at 100 m/s a second is a whole part of a city.
pub const EVERY_FAST: std::time::Duration = std::time::Duration::from_millis(400);
/// Metres a second from which a player is on the way somewhere: what lies ahead is run too.
pub const FAST: f32 = 12.0;
/// How far ahead: where the player is this long from now, at most [`AHEAD_MOST`] m off. An area's
/// files come, its keys are made and its models stream in within it, before its edge is in view.
pub const AHEAD: f32 = 12.0;
pub const AHEAD_MOST: f32 = 1200.0;

/// The way ahead of a player moving at `velocity` (m/s, on the ground), and how soon to choose again.
pub fn way(velocity: [f32; 2]) -> ([f32; 2], Duration) {
    let speed = velocity[0].hypot(velocity[1]);
    if !(FAST..1000.0).contains(&speed) { return ([0.0; 2], EVERY); }
    let far = (speed * AHEAD).min(AHEAD_MOST) / speed;
    (velocity.map(|v| v * far), EVERY_FAST)
}

/// What is asked for, read and staged first: by [`on_way`]'s rank, far placements' areas after every
/// area of near shapes a game keeps. The ground a player drives onto is in one of those.
pub fn rank(area: &Area, at: [f32; 2], way: [f32; 2]) -> f32 {
    rank_as(area, at, way, for_far(area))
}

fn rank_as(area: &Area, at: [f32; 2], way: [f32; 2], far: bool) -> f32 {
    on_way(area, at, way).1 + if far { FAR_PAST } else { 0.0 }
}

/// A far placements' area counts past every near one a game keeps (at most 800 m).
const FAR_PAST: f32 = {
    use sixm_script::content::{AREA_KEEP, AREA_REACH_MOST, AREA_TAKE};
    AREA_REACH_MOST + (AREA_KEEP - AREA_TAKE)
};

/// Whether `area` looks like one of far placements, before it ever ran and said ([`set_far`]): near
/// ones are shown to 195 m whatever they say, so few give a near one the farthest reach there is.
fn for_far(area: &Area) -> bool {
    area.reach >= sixm_script::content::AREA_REACH_MOST
}

/// Extra range for distant scenery only. Keep the placement, its model and the
/// area carrying it in step. Near objects are still released at the usual range.
fn extra_metres() -> f32 {
    static EXTRA: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("SIXM_FAR_EXTRA_M").ok().and_then(|v| v.parse::<u16>().ok())
            .map_or(150., |m| f32::from(m.min(200)))
    });
    *EXTRA
}

fn extended(distance: f32, extra: f32) -> f32 {
    if distance < sixm_script::content::AREA_REACH_MOST { return distance; }
    (distance + extra).min(6000.)
}

pub(crate) fn far_distance(distance: f32) -> f32 {
    extended(distance, extra_metres())
}

/// The way ahead that counts for an area: half of it for far placements, which come after all else
/// and have others standing in for them.
fn way_for(way: [f32; 2], far: bool) -> [f32; 2] {
    if far { way.map(|v| v * 0.5) } else { way }
}

/// The nearest `area` comes to a player at `at` on their `way`, and its rank for them: that and
/// half of the way to there, so of two as near to the way the one reached first goes first.
fn on_way(area: &Area, at: [f32; 2], way: [f32; 2]) -> (f32, f32) {
    let long = way[0].hypot(way[1]);
    let steps = if long > 0.0 { (long / 50.0).ceil() as u32 } else { 0 };
    let here = area.distance(at);
    // Behind a fast player: every second makes it matter less.
    if steps > 0 && area.distance([at[0] + way[0] / steps as f32, at[1] + way[1] / steps as f32]) > here {
        return (here, 2.0 * here);
    }
    (0..=steps).map(|k| {
        let t = if steps == 0 { 0.0 } else { k as f32 / steps as f32 };
        let d = area.distance([at[0] + way[0] * t, at[1] + way[1] * t]);
        (d, d + 0.5 * t * long)
    }).fold((f32::MAX, f32::MAX), |a, b| (a.0.min(b.0), a.1.min(b.1)))
}

/// The area a resource reference names, if it is a usable one.
pub fn area_of(r: &larp_net::proto::ResourceRef) -> Option<Area> {
    let [lx, ly, hx, hy] = r.area?;
    // An older server leaves the reach out: its box was grown by the draw distance already.
    let reach = r.reach.map_or(0.0, f32::from);
    let a = Area { low: [lx as f32, ly as f32], high: [hx as f32, hy as f32], reach };
    a.valid().then_some(a)
}

/// What running an area resource costs this game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cost {
    /// Model keys it registers (one model-store slot each).
    pub keys: u64,
    /// Bytes of its client files (held in memory while it runs).
    pub bytes: u64,
    /// Pictures (textures) its models wear.
    pub pictures: u64,
}

impl Cost {
    /// The most of each kind a server's word is taken for: far past any game's room (the model
    /// store, memory and the picture store are all far smaller), so a larger word still never
    /// fits, but sums of them can't come near wrapping.
    pub const MOST: Cost = Cost { keys: 1 << 24, bytes: 1 << 40, pictures: 1 << 24 };

    /// What the server says one costs (`None`: an older server, or not an area resource), each
    /// kind held to [`Cost::MOST`]: the wire is the server's word, not a fact.
    pub fn of(r: &larp_net::proto::ResourceRef) -> Option<Cost> {
        r.cost.map(|[keys, bytes, pictures]| Cost {
            keys: keys.min(Self::MOST.keys),
            bytes: bytes.min(Self::MOST.bytes),
            pictures: pictures.min(Self::MOST.pictures),
        })
    }

    /// Both together, each kind saturating.
    pub fn plus(self, o: Cost) -> Cost {
        Cost {
            keys: self.keys.saturating_add(o.keys),
            bytes: self.bytes.saturating_add(o.bytes),
            pictures: self.pictures.saturating_add(o.pictures),
        }
    }

    /// What a running area resource holds of this game now: the model keys it declared and the
    /// bytes of its files (both measured here), and its pictures by the server's word (`said`)
    /// only once it has loaded (`loaded`: its files are in and it declared its models). One
    /// chosen but not loaded yet holds nothing: crediting its pictures would count room the game
    /// still has as held, and overstate what there is.
    pub fn held(keys: u64, bytes: u64, said: Option<Cost>, loaded: bool) -> Cost {
        Cost { keys, bytes, pictures: if loaded { said.map_or(0, |c| c.pictures) } else { 0 } }
    }

    /// The larger of each kind: the server's word and what it really took here.
    pub fn max(self, o: Cost) -> Cost {
        Cost { keys: self.keys.max(o.keys), bytes: self.bytes.max(o.bytes), pictures: self.pictures.max(o.pictures) }
    }
}

/// What this game has room for, for all its area resources together (what running ones hold
/// counted in): read from the game at run time. `None`: no limit known of that kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Budget {
    pub keys: Option<u64>,
    pub bytes: Option<u64>,
    pub pictures: Option<u64>,
    /// Model keys of parts this game stopped, on their way back: room again within seconds. Counted
    /// as gone, every part stopped would leave less room, and the next would be stopped for it
    /// (seen in the game: 2,902 keys, a second later 887).
    pub returning: u64,
}

impl Budget {
    /// Whether what is `chosen` needs keys that are still on their way back.
    pub fn short_of_keys<'a>(&self, chosen: impl IntoIterator<Item = &'a Cost>) -> bool {
        let need = chosen.into_iter().fold(0u64, |n, c| n.saturating_add(c.keys));
        self.keys.is_some_and(|room| need > room)
    }

    /// Whether `c` fits in what is left of this budget, and if not, which limit it hits.
    fn take(&mut self, c: Cost) -> Result<(), Limit> {
        let fits = |room: Option<u64>, n: u64| room.is_none_or(|r| n <= r);
        if !fits(self.keys, c.keys) { return Err(Limit::Keys); }
        if !fits(self.bytes, c.bytes) { return Err(Limit::Bytes); }
        if !fits(self.pictures, c.pictures) { return Err(Limit::Pictures); }
        let less = |room: &mut Option<u64>, n: u64| if let Some(r) = room { *r -= n };
        less(&mut self.keys, c.keys);
        less(&mut self.bytes, c.bytes);
        less(&mut self.pictures, c.pictures);
        Ok(())
    }

    /// Takes `c` past what is left: each room it overruns is left at none.
    fn drain(&mut self, c: Cost) {
        let less = |room: &mut Option<u64>, n: u64| if let Some(r) = room { *r = r.saturating_sub(n) };
        less(&mut self.keys, c.keys);
        less(&mut self.bytes, c.bytes);
        less(&mut self.pictures, c.pictures);
    }
}

/// The real limit that left an area resource within reach out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// The game's model store has no more free slots for model keys.
    Keys,
    /// The memory this game can still spare.
    Bytes,
    /// The picture records or picture memory left.
    Pictures,
}

impl Limit {
    pub fn text(self) -> &'static str {
        match self {
            Limit::Keys => "the game's model store is full (free model slots)",
            Limit::Bytes => "this computer's free memory",
            Limit::Pictures => "the picture room (records or memory) is full",
        }
    }
}

/// What [`choose`] chose, and the limit that left one within reach out (`None`: every area
/// within reach was chosen).
#[derive(Debug, Default, PartialEq)]
pub struct Choice {
    pub chosen: BTreeSet<String>,
    pub short: Option<(Limit, usize)>,
}

/// Area resources whose maps are far placements (map rows with `lod_of`), as the copy of each
/// said when it last loaded ([`set_far`]). It outlives a part this game stops: one that made room for
/// nearer ones and was then taken for near again came back at the next look, for others to go, and
/// so on every second (seen in the game: a player who stood still saw nothing stay). It holds only
/// what this server runs now: a resource the server stops or changes is taken out ([`forget_far`]),
/// and leaving the server empties it ([`clear_far`]).
static FAR: std::sync::Mutex<BTreeMap<String, bool>> = std::sync::Mutex::new(BTreeMap::new());

/// Area resource `owner` loaded its maps, with far placements (`far`) or none: when room runs
/// short a far one goes before every area of near shapes within reach ([`choose`]).
pub fn set_far(owner: &str, far: bool) {
    FAR.lock().unwrap_or_else(|e| e.into_inner()).insert(owner.to_owned(), far);
}

/// The server stopped resource `owner` or runs other files of it: what its maps were is no more known.
pub fn forget_far(owner: &str) {
    FAR.lock().unwrap_or_else(|e| e.into_inner()).remove(owner);
}

/// The player left the server: nothing it ran is known.
pub fn clear_far() {
    FAR.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// The part of the model keys' room that must stay free for a part to be taken that doesn't run yet.
const SPARE: u64 = 16;
/// Near parts within this (m) are taken whenever they fit: things are shown from 195 m.
const NEEDED: f32 = 200.0;

/// The area resources to run now. `areas`: every one the server runs, by name, with what each
/// costs; `running`: the ones this game runs; `at`: where the player is on the ground (None: not
/// known, so nothing changes); `budget`: the room this game has for them all. Nearest first, each
/// one whose cost still fits is taken: when room runs short the farthest go first, and far
/// placements' areas ([`set_far`]) before any other. `way`: the way ahead of a moving player
/// ([`way`]); an area it comes near is as good as near.
pub fn choose(areas: &BTreeMap<String, (Area, Cost)>, running: &BTreeSet<String>, at: Option<[f32; 2]>, way: [f32; 2], mut budget: Budget)
    -> Choice {
    let Some(at) = at else {
        // Where the player is isn't known: keep what runs, take nothing new.
        return Choice { chosen: running.iter().filter(|n| areas.contains_key(*n)).cloned().collect(), short: None };
    };
    budget.keys = budget.keys.map(|k| k.saturating_add(budget.returning));
    let far = FAR.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut near: Vec<(bool, f32, bool, &String, Cost)> = areas.iter()
        .filter_map(|(name, (area, cost))| {
            let kept = running.contains(name);
            let far = far.get(name).copied().unwrap_or_else(|| for_far(area));
            let (nearest, rank) = on_way(area, at, way_for(way, far));
            let extra = if for_far(area) { extra_metres() } else { 0. };
            (nearest <= area.take() + extra || kept && area.distance(at) <= area.keep() + extra)
                .then_some((far, rank, !kept, name, *cost))
        })
        .collect();
    // Every area of near shapes before any of far placements; then nearest first; at the same
    // distance, one already running first, then by name.
    near.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)).then(a.3.cmp(b.3)));
    let mut out = Choice::default();
    // What is free is not quite the same number with a part running and without: one that only just
    // fits would come and go at every look. So to one that isn't running and isn't needed at once,
    // a little less is free.
    let spare = if running.is_empty() { 0 } else { budget.keys.unwrap_or(0) / SPARE };
    for (i, (far, rank, new, name, cost)) in near.into_iter().enumerate() {
        let tight = i != 0 && new && (far || rank > NEEDED) && budget.keys.is_some_and(|left| left < cost.keys.saturating_add(spare));
        match if tight { Err(Limit::Keys) } else { budget.take(cost) } {
            Ok(()) => { out.chosen.insert(name.clone()); }
            // The nearest one is taken whatever a budget says: a room read wrong (or a computer
            // short for a moment) must never leave the player standing in an empty world. What
            // it takes leaves nothing for the rest.
            Err(_) if i == 0 => {
                out.chosen.insert(name.clone());
                budget.drain(cost);
            }
            Err(limit) => {
                let left = out.short.map_or(0, |(_, n)| n);
                out.short = Some((out.short.map_or(limit, |(l, _)| l), left + 1));
            }
        }
    }
    out
}

/// `choice` and, with what room it leaves, those of `running` around the places `been` that it
/// would stop: a player on the way in went on from there for want of ground and may come back
/// ([`crate::world_map::been`]). It takes nothing new and never costs a chosen one its room.
pub fn keep_around(mut choice: Choice, areas: &BTreeMap<String, (Area, Cost)>, running: &BTreeSet<String>,
    been: &[[f32; 2]], mut budget: Budget) -> Choice {
    if been.is_empty() {
        return choice;
    }
    budget.keys = budget.keys.map(|k| k.saturating_add(budget.returning));
    for (_, cost) in choice.chosen.iter().filter_map(|n| areas.get(n)) {
        budget.drain(*cost);
    }
    let mut kept: Vec<(f32, &String, Cost)> = running.iter()
        .filter(|n| !choice.chosen.contains(*n))
        .filter_map(|n| {
            let (area, cost) = areas.get(n)?;
            let d = been.iter().map(|p| area.distance(*p)).min_by(f32::total_cmp)?;
            (d <= area.take()).then_some((d, n, *cost))
        })
        .collect();
    kept.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(b.1)));
    for (_, name, cost) in kept {
        if budget.take(cost).is_ok() {
            choice.chosen.insert(name.clone());
        }
    }
    choice
}

/// How far the player was from each area resource at the last look ([`rank`]: metres, 0 inside it), and
/// whether that counts it as a far placements' one.
static DISTANCES: std::sync::Mutex<BTreeMap<String, (f32, bool)>> = std::sync::Mutex::new(BTreeMap::new());

/// Notes how near each area is to a player at `at` on their `way`, for the order keys are made in.
pub fn note_distances<'a>(areas: impl IntoIterator<Item = (&'a String, &'a Area)>, at: [f32; 2], way: [f32; 2]) {
    let known = FAR.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let near = areas.into_iter().map(|(n, a)| {
        let far = known.get(n).copied().unwrap_or_else(|| for_far(a));
        (n.clone(), (rank_as(a, at, way, far), far))
    }).collect();
    *DISTANCES.lock().unwrap_or_else(|e| e.into_inner()) = near;
}

/// How far resource `owner` was from the player: its area's distance (a far placements' area as
/// [`choose`] ranks it), 0 for a resource that is no area (its models are wanted wherever the
/// player is), and past everything when unknown.
pub fn distance_of(owner: &str) -> f32 {
    let d = DISTANCES.lock().unwrap_or_else(|e| e.into_inner());
    if d.is_empty() { return 0.0; }
    let far = FAR.lock().unwrap_or_else(|e| e.into_inner());
    d.get(owner).map_or(0.0, |&(v, counted)| match far.get(owner) {
        Some(true) if !counted => v + FAR_PAST,
        Some(false) if counted => v - FAR_PAST,
        _ => v,
    })
}

/// Where in `queue` the resource is that the player is in or comes to first ([`distance_of`]).
pub fn nearest<T>(queue: &std::collections::VecDeque<T>, name: impl Fn(&T) -> &str) -> Option<usize> {
    let far: Vec<f32> = queue.iter().map(|q| distance_of(name(q))).collect();
    (0..far.len()).min_by(|&a, &b| far[a].total_cmp(&far[b]))
}

/// Most area resources asked for and not come yet at once. Pacing, not a limit on how many are
/// taken: a server sends large answers one after another, so more asks waiting there make nothing
/// come sooner, and every chosen area is asked for as the ones before it come, nearest first.
/// Kept well under the large asks a server keeps waiting for one game (32 in released servers;
/// past that it drops them).
pub const MAX_ASKING: usize = 8;
/// How long an ask may go without any area resource coming before it is taken as lost and made
/// again; twice that for each try after, up to [`ASK_AGAIN_MOST`].
pub const ASK_AGAIN: Duration = Duration::from_secs(15);
/// The longest wait before an ask is made again, however many tries it took.
pub const ASK_AGAIN_MOST: Duration = Duration::from_secs(120);

use std::time::{Duration, Instant};

/// Most ordinary resources asked for and not come yet. The server keeps about 30 large ones
/// waiting for one player, [`MAX_ASKING`] area resources and a few pictures among them, and drops
/// an ask past those.
pub const MAX_ASKING_OTHERS: usize = 20;
/// As [`ASK_AGAIN`], for ordinary resources: one can be large and take a slow line a while.
pub const ASK_AGAIN_OTHERS: Duration = Duration::from_secs(30);

/// The area resources this game chose and asked for, and that have not come yet. One stays here
/// while it is chosen and missing, and is asked for again when its ask looks lost. The other
/// resources have one of their own ([`OtherAsks`]).
pub struct Asks {
    most: usize,
    again: Duration,
    /// Only one is asked for again each time nothing came for the wait: on a slow line all those
    /// behind a large one look lost, and each would come twice.
    one_again: bool,
    /// When one was last asked for again.
    repeated: Option<Instant>,
    /// Name -> when it was last asked for, and how many times.
    asked: BTreeMap<String, (Instant, u32)>,
    /// When one asked for last came.
    came: Option<Instant>,
}

impl Default for Asks {
    fn default() -> Self {
        Asks { most: MAX_ASKING, again: ASK_AGAIN, one_again: false, repeated: None, asked: BTreeMap::new(), came: None }
    }
}

impl Asks {
    /// For the resources that are not area resources.
    fn others() -> Self {
        Asks { most: MAX_ASKING_OTHERS, again: ASK_AGAIN_OTHERS, one_again: true, ..Asks::default() }
    }

    fn wait(&self, tries: u32) -> Duration {
        self.again.saturating_mul(1 << tries.saturating_sub(1).min(8)).min(ASK_AGAIN_MOST)
    }

    /// Whether the ask made at `at` (its `tries`th) looks lost at `now`: nothing came for its
    /// wait since it was made (the server answers large ones one after another, so one still
    /// coming is behind those that do), or it is older than [`ASK_AGAIN_MOST`] in any case.
    fn lost(&self, at: Instant, tries: u32, now: Instant) -> bool {
        let since = self.came.map_or(at, |c| c.max(at));
        let since = self.repeated.filter(|_| self.one_again).map_or(since, |r| r.max(since));
        now.saturating_duration_since(since) >= self.wait(tries)
            || !self.one_again && now.saturating_duration_since(at) >= ASK_AGAIN_MOST
    }

    /// Which of `missing` (the chosen area resources not running with their files, nearest
    /// first) to ask for at `now`: new ones and those whose ask looks lost, while fewer than
    /// [`MAX_ASKING`] (or its own most) are on their way, `reading` more of them being read from the cache now (one
    /// after another as well: what is given there can't be passed by a part the player comes to
    /// sooner). Forgets the asks of any no longer missing.
    pub fn due(&mut self, missing: &[String], reading: usize, now: Instant) -> Vec<String> {
        self.asked.retain(|n, _| missing.contains(n));
        let mut out = Vec::new();
        // A slow ordinary download can leave the entire queue looking lost. Keep those
        // places occupied and retry just the oldest, breaking ties in request order.
        let mut asking = reading + if self.one_again {
            if self.asked.values().any(|&(at, tries)| self.lost(at, tries, now)) {
                let oldest = missing.iter().filter_map(|n| {
                    let &(at, tries) = self.asked.get(n)?;
                    self.lost(at, tries, now).then_some((n, at, tries))
                }).min_by_key(|&(_, at, _)| at);
                if let Some((n, _, tries)) = oldest {
                    self.asked.insert(n.clone(), (now, tries.saturating_add(1)));
                    self.repeated = Some(now);
                    out.push(n.clone());
                }
            }
            self.asked.len()
        } else {
            self.asked.values().filter(|(at, tries)| !self.lost(*at, *tries, now)).count()
        };
        for n in missing {
            if asking >= self.most {
                break;
            }
            let tries = match self.asked.get(n).copied() {
                Some((at, tries)) if self.one_again || !self.lost(at, tries, now) => continue,
                Some((_, tries)) => tries + 1,
                None => 1,
            };
            self.asked.insert(n.clone(), (now, tries));
            asking += 1;
            out.push(n.clone());
        }
        out
    }

    /// Resource `name`'s files came at `now`.
    pub fn came(&mut self, name: &str, now: Instant) {
        if self.asked.remove(name).is_some() {
            self.came = Some(now);
        }
    }

    /// Resource `name` is wanted anew (other files, or another connection): asked for at once.
    pub fn forget(&mut self, name: &str) {
        self.asked.remove(name);
    }

    /// Forgets every ask (the connection ended, or the server changed).
    pub fn clear(&mut self) {
        self.asked.clear();
        (self.came, self.repeated) = (None, None);
    }
}

/// [`Asks::others`], by default.
pub struct OtherAsks(Asks);

impl Default for OtherAsks {
    fn default() -> Self {
        OtherAsks(Asks::others())
    }
}

impl std::ops::Deref for OtherAsks {
    type Target = Asks;
    fn deref(&self) -> &Asks {
        &self.0
    }
}

impl std::ops::DerefMut for OtherAsks {
    fn deref_mut(&mut self) -> &mut Asks {
        &mut self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f32, y: f32, half: f32) -> Area {
        Area { low: [x - half, y - half], high: [x + half, y + half], reach: 0. }
    }

    /// Areas of no known cost, chosen with no limit known: by distance alone.
    fn costless(areas: &BTreeMap<String, Area>) -> BTreeMap<String, (Area, Cost)> {
        areas.iter().map(|(n, a)| (n.clone(), (*a, Cost::default()))).collect()
    }

    fn choose(areas: &BTreeMap<String, Area>, running: &BTreeSet<String>, at: Option<[f32; 2]>) -> BTreeSet<String> {
        super::choose(&costless(areas), running, at, [0.; 2], Budget::default()).chosen
    }

    #[test]
    fn extended_scenery_keeps_near_distances_and_obeys_the_model_limit() {
        assert_eq!(extended(195., 150.), 195.);
        assert_eq!(extended(600., 0.), 600.);
        assert_eq!(extended(600., 150.), 750.);
        assert_eq!(extended(650., 150.), 800.);
        assert_eq!(extended(5950., 150.), 6000.);
    }

    #[test]
    fn a_part_drawn_from_far_is_taken_sooner_and_let_go_once_well_away() {
        use sixm_script::content::{AREA_REACH_MOST, AREA_TAKE};
        // As the server tells it now: the box where things stand, and their draw distance.
        let r = larp_net::proto::ResourceRef { name: "city_1".into(), hash: String::new(),
            area: Some([0, 0, 200, 200]), reach: Some(1000), cost: None };
        let areas: BTreeMap<String, Area> = [("city_1".to_owned(), area_of(&r).unwrap())].into();
        let none = BTreeSet::new();
        assert_eq!(choose(&areas, &none, Some([200. + AREA_REACH_MOST - 1., 100.])).len(), 1, "taken within its capped reach");
        let running: BTreeSet<String> = ["city_1".to_owned()].into();
        // 1.5 km away (the live drive): let go.
        assert!(choose(&areas, &running, Some([1700., 100.])).is_empty());
        // From an older server (no reach): the usual distances.
        let old = area_of(&larp_net::proto::ResourceRef { reach: None, ..r }).unwrap();
        assert_eq!(old.take(), AREA_TAKE);
    }

    #[test]
    fn what_loads_around_a_place_gone_on_from_is_kept_while_there_is_room() {
        let areas: BTreeMap<String, (Area, Cost)> = [("here", 0.0), ("there", 9000.0), ("else", 20000.0), ("new", 9100.0)]
            .map(|(n, x)| (n.to_owned(), (square(x, 0.0, 50.0), Cost { keys: 10, bytes: 0, pictures: 0 }))).into();
        let running: BTreeSet<String> = ["there", "else"].map(String::from).into();
        let room = |keys| Budget { keys: Some(keys), ..Budget::default() };
        let names = |c: Choice| c.chosen.into_iter().collect::<Vec<_>>();
        let choose = |b| super::choose(&areas, &running, Some([0.0, 0.0]), [0.0; 2], b);
        let been = [[9000.0, 0.0]];
        assert_eq!(names(choose(room(100))), ["here"]);
        // The one that runs there; not one that doesn't yet, nor one that is near neither place.
        assert_eq!(names(keep_around(choose(room(100)), &areas, &running, &been, room(100))), ["here", "there"]);
        // No room for both: the place they are going to comes first.
        assert_eq!(names(keep_around(choose(room(15)), &areas, &running, &been, room(15))), ["here"]);
        assert_eq!(names(keep_around(choose(room(100)), &areas, &running, &[], room(100))), ["here"]);
    }

    #[test]
    fn near_ones_are_taken_far_ones_let_go_with_slack_between() {
        // A row of 200 m parts along x, 1 km apart (edges 800 m apart).
        let areas: BTreeMap<String, Area> = (0..10).map(|i| (format!("city_{i}"), square(i as f32 * 1000., 0., 100.))).collect();
        let none = BTreeSet::new();
        let got = choose(&areas, &none, Some([0., 0.]));
        assert_eq!(got.into_iter().collect::<Vec<_>>(), ["city_0"]);
        // 350 m past city_0's edge, towards city_1 (450 m away): nothing new taken...
        let got = choose(&areas, &none, Some([450., 0.]));
        assert!(got.is_empty(), "{got:?}");
        // ...but city_0 is kept, running, until 500 m past its edge.
        let running: BTreeSet<String> = ["city_0".to_owned()].into();
        assert_eq!(choose(&areas, &running, Some([450., 0.])), running);
        let got = choose(&areas, &running, Some([620., 0.]));
        assert_eq!(got.into_iter().collect::<Vec<_>>(), ["city_1"], "city_0 let go, city_1 within 300 m");
    }

    #[test]
    fn five_hundred_areas_within_reach_are_all_chosen_when_the_budget_allows() {
        // 500 parts all around the player (the grid's middle; its corners 245 m off), each with
        // 17 keys, 200 KiB and 2 pictures.
        let cost = Cost { keys: 17, bytes: 200 << 10, pictures: 2 };
        let areas: BTreeMap<String, (Area, Cost)> = (0..500)
            .map(|i| (format!("p{i:03}"), (square((i % 25) as f32 * 20., (i / 25) as f32 * 20., 10.), cost)))
            .collect();
        let room = Budget { keys: Some(500 * 17), bytes: Some(500 * (200 << 10)), pictures: Some(1000), returning: 0 };
        let got = super::choose(&areas, &BTreeSet::new(), Some([240., 190.]), [0.; 2], room);
        assert_eq!(got.chosen.len(), 500);
        assert_eq!(got.short, None);
        // With no limit known (an older game build, another title) all are chosen too.
        assert_eq!(super::choose(&areas, &BTreeSet::new(), Some([240., 190.]), [0.; 2], Budget::default()).chosen.len(), 500);
    }

    #[test]
    fn when_a_real_limit_runs_short_the_farthest_go_and_it_is_named() {
        // 100 parts in a row at 10..109 m, 10 keys each; room for 64 of them in the model store.
        let cost = Cost { keys: 10, ..Cost::default() };
        let areas: BTreeMap<String, (Area, Cost)> = (0..100).map(|i| (format!("p{i:03}"), (square(i as f32 + 10., 0., 0.5), cost))).collect();
        let got = super::choose(&areas, &BTreeSet::new(), Some([0., 0.]), [0.; 2], Budget { keys: Some(640), ..Budget::default() });
        assert_eq!(got.chosen.len(), 64);
        assert!(got.chosen.contains("p000") && got.chosen.contains("p063") && !got.chosen.contains("p064"));
        assert_eq!(got.short, Some((Limit::Keys, 36)));
        // One big part near and many small ones: the big one first, then what still fits.
        let mut mixed = areas.clone();
        mixed.insert("big".into(), (square(5., 0., 0.5), Cost { keys: 600, ..Cost::default() }));
        let got = super::choose(&mixed, &BTreeSet::new(), Some([0., 0.]), [0.; 2], Budget { keys: Some(640), ..Budget::default() });
        assert!(got.chosen.contains("big"));
        assert_eq!(got.chosen.len(), 5, "600 + 4 x 10 keys");
        // Memory and pictures are limits as well, each named.
        let got = super::choose(&areas, &BTreeSet::new(), Some([0., 0.]), [0.; 2],
            Budget { bytes: Some(0), ..Budget::default() });
        assert_eq!(got.short.map(|s| s.0), None, "parts of no bytes fit no matter what");
        let heavy: BTreeMap<String, (Area, Cost)> = areas.iter()
            .map(|(n, (a, _))| (n.clone(), (*a, Cost { bytes: 1 << 20, pictures: 3, keys: 0 }))).collect();
        let got = super::choose(&heavy, &BTreeSet::new(), Some([0., 0.]), [0.; 2], Budget { bytes: Some(10 << 20), ..Budget::default() });
        assert_eq!((got.chosen.len(), got.short.map(|s| s.0)), (10, Some(Limit::Bytes)));
        let got = super::choose(&heavy, &BTreeSet::new(), Some([0., 0.]), [0.; 2], Budget { pictures: Some(30), ..Budget::default() });
        assert_eq!((got.chosen.len(), got.short.map(|s| s.0)), (10, Some(Limit::Pictures)));
    }

    #[test]
    fn far_placements_areas_go_first_when_room_is_short_never_the_near_shapes() {
        // Three areas the player stands in or near, room for two: the far placements' one (the
        // nearest of all) is the one left out.
        set_far("city_far", true);
        let areas: BTreeMap<String, (Area, Cost)> = [("city_far", 0.), ("city_1", 100.), ("city_2", 250.)]
            .into_iter().map(|(n, x)| (n.to_owned(), (square(x, 0., 50.), Cost { keys: 10, bytes: 1, pictures: 1 }))).collect();
        let budget = Budget { keys: Some(20), bytes: None, pictures: None, returning: 0 };
        let got = super::choose(&areas, &BTreeSet::new(), Some([0., 0.]), [0.; 2], budget);
        assert_eq!(got.chosen, ["city_1".to_owned(), "city_2".to_owned()].into());
        assert!(got.short.is_some());
        // With room, it is taken too.
        let budget = Budget { keys: Some(30), bytes: None, pictures: None, returning: 0 };
        assert_eq!(super::choose(&areas, &BTreeSet::new(), Some([0., 0.]), [0.; 2], budget).chosen.len(), 3);
        // A running near area kept out at 700 m still goes before a far one the player stands in.
        set_far("city_far2", true);
        set_far("city_kept", false);
        let mut wide = BTreeMap::new();
        wide.insert("city_far2".to_owned(), (square(0., 0., 50.), Cost { keys: 10, ..Cost::default() }));
        wide.insert("city_kept".to_owned(), (Area { reach: 600., ..square(750., 0., 50.) }, Cost { keys: 10, ..Cost::default() }));
        let running: BTreeSet<String> = ["city_kept".to_owned(), "city_far2".to_owned()].into();
        let got = super::choose(&wide, &running, Some([0., 0.]), [0.; 2], Budget { keys: Some(10), ..Budget::default() });
        assert_eq!(got.chosen, ["city_kept".to_owned()].into());
    }

    #[test]
    fn a_stopped_part_does_not_take_its_room_with_it() {
        // Ten parts of 100 keys in a row, room for six; each look the player is a part further.
        let areas: BTreeMap<String, (Area, Cost)> = (0..10).map(|k| (format!("row_{k}"),
            (square(k as f32 * 200., 0., 100.), Cost { keys: 100, ..Cost::default() }))).collect();
        let mut running = BTreeSet::new();
        let mut back = 0;
        for step in 0..10 {
            // What stopped is still on its way back; the game's free slots don't have it.
            let budget = Budget { keys: Some(600u64.saturating_sub(back)), returning: back, ..Budget::default() };
            let got = super::choose(&areas, &running, Some([step as f32 * 200., 0.]), [0.; 2], budget).chosen;
            assert!(got.len() >= 2, "at {step}: {got:?}");
            assert!(got.contains(&format!("row_{step}")));
            back += running.difference(&got).count() as u64 * 100;
            let need: Vec<Cost> = got.iter().map(|n| areas[n].1).collect();
            assert_eq!(budget.short_of_keys(&need), need.len() as u64 * 100 > budget.keys.unwrap());
            running = got;
        }
    }

    #[test]
    fn a_part_that_only_just_fits_does_not_come_and_go() {
        // Four far parts of 100 keys. The room reads 40 less while the fourth runs.
        let areas: BTreeMap<String, (Area, Cost)> = (0..4).map(|k| (format!("edge_{k}"),
            (Area { reach: 600., ..square(k as f32 * 100., 0., 50.) }, Cost { keys: 100, ..Cost::default() }))).collect();
        for k in 0..4 { set_far(&format!("edge_{k}"), true); }
        let mut running = BTreeSet::new();
        let mut changes = 0;
        for _ in 0..20 {
            let room = if running.len() == 4 { 370 } else { 410 };
            let got = super::choose(&areas, &running, Some([0., 0.]), [0.; 2], Budget { keys: Some(room), ..Budget::default() }).chosen;
            changes += usize::from(got != running);
            running = got;
        }
        assert_eq!((running.len(), changes), (3, 2), "in once, the fourth out once");
    }

    #[test]
    fn a_far_part_dropped_for_near_ones_stays_out() {
        // Room for one, and a far part that doesn't look like one until it has run.
        let areas: BTreeMap<String, (Area, Cost)> = [("sway_far", 0.), ("sway_near", 100.)]
            .into_iter().map(|(n, x)| (n.to_owned(), (square(x, 0., 50.), Cost { keys: 10, ..Cost::default() }))).collect();
        let mut running = BTreeSet::new();
        let mut seen = Vec::new();
        for _ in 0..6 {
            let got = super::choose(&areas, &running, Some([0., 0.]), [0.; 2], Budget { keys: Some(10), ..Budget::default() }).chosen;
            for n in &got { set_far(n, n == "sway_far"); }
            // This game stops the other: what it said of itself stays known.
            running = got;
            seen.push(running.iter().next().cloned().unwrap_or_default());
        }
        assert_eq!(seen, ["sway_far", "sway_near", "sway_near", "sway_near", "sway_near", "sway_near"]);
    }

    #[test]
    fn what_is_far_holds_until_the_server_changes_it() {
        let areas: BTreeMap<String, (Area, Cost)> = [("scoped_a", 0.), ("scoped_b", 100.)]
            .into_iter().map(|(n, x)| (n.to_owned(), (square(x, 0., 50.), Cost { keys: 10, ..Cost::default() }))).collect();
        let one = Budget { keys: Some(10), ..Budget::default() };
        let first = || super::choose(&areas, &BTreeSet::new(), Some([0., 0.]), [0.; 2], one).chosen;
        set_far("scoped_a", true);
        assert_eq!(first(), ["scoped_b".to_owned()].into());
        // The server stops it: no more far. It starts again with only near shapes: not far either.
        forget_far("scoped_a");
        assert_eq!(first(), ["scoped_a".to_owned()].into());
        set_far("scoped_a", true);
        set_far("scoped_a", false);
        assert_eq!(first(), ["scoped_a".to_owned()].into());
        // (Leaving the server empties it all, clear_far: not run here, as tests run side by side.)
    }

    #[test]
    fn a_running_far_part_makes_way_for_a_nearer_one_when_room_is_short() {
        let cost = Cost { keys: 10, ..Cost::default() };
        let areas: BTreeMap<String, (Area, Cost)> = [
            ("near".to_owned(), (square(10., 0., 1.), cost)),
            ("far".to_owned(), (square(250., 0., 1.), cost)),
        ].into();
        let running: BTreeSet<String> = ["far".to_owned()].into();
        // The room counts what running ones hold: 10 keys, for one of them.
        let got = super::choose(&areas, &running, Some([0., 0.]), [0.; 2], Budget { keys: Some(10), ..Budget::default() });
        assert_eq!(got.chosen.into_iter().collect::<Vec<_>>(), ["near"]);
    }

    #[test]
    fn an_unknown_or_zero_room_still_takes_the_area_the_player_stands_in() {
        // The live case: the player stands in one part (0 m), others around; the memory room read
        // as nothing.
        let cost = Cost { keys: 40, bytes: 3 << 20, pictures: 6 };
        let areas: BTreeMap<String, (Area, Cost)> = (0..12)
            .map(|i| (format!("p{i:02}"), (square(i as f32 * 300., 0., 100.), cost))).collect();
        let none = BTreeSet::new();
        let zero = Budget { keys: Some(0), bytes: Some(0), pictures: Some(0), returning: 0 };
        let got = super::choose(&areas, &none, Some([0., 0.]), [0.; 2], zero);
        assert_eq!(got.chosen.into_iter().collect::<Vec<_>>(), ["p00"], "zero room: the nearest still comes");
        let zero_bytes = Budget { bytes: Some(0), ..Budget::default() };
        let got = super::choose(&areas, &none, Some([350., 0.]), [0.; 2], zero_bytes);
        assert_eq!(got.chosen.into_iter().collect::<Vec<_>>(), ["p01"], "only memory short: the nearest");
        assert_eq!(got.short.map(|s| s.0), Some(Limit::Bytes));
        // Unknown room (nothing read): no limit, every part within reach.
        let got = super::choose(&areas, &none, Some([350., 0.]), [0.; 2], Budget::default());
        assert!(got.chosen.contains("p01") && got.short.is_none(), "{got:?}");
        // The room as the game builds it, from an unreadable and from a zero memory reading.
        use crate::memory_room::Reading;
        for reading in [None, Some(Reading { total: 16 << 30, ..Reading::default() }), Some(Reading::default())] {
            let bytes = crate::memory_room::spare_of(reading);
            assert!(bytes.is_some_and(|b| b > 0), "{reading:?} gave {bytes:?}");
            let got = super::choose(&areas, &none, Some([0., 0.]), [0.; 2], Budget { bytes, ..Budget::default() });
            assert!(got.chosen.contains("p00"), "{reading:?}");
        }
    }

    #[test]
    fn where_unknown_keeps_what_runs() {
        let areas: BTreeMap<String, Area> = [("a".to_owned(), square(0., 0., 10.)), ("b".to_owned(), square(5000., 0., 10.))].into();
        let running: BTreeSet<String> = ["b".to_owned(), "gone".to_owned()].into();
        assert_eq!(choose(&areas, &running, None).into_iter().collect::<Vec<_>>(), ["b"]);
    }

    #[test]
    fn the_servers_costs_are_held_to_a_bound_and_add_without_wrapping() {
        let mut r = larp_net::proto::ResourceRef { name: "a".into(), hash: String::new(), area: None, reach: None,
            cost: Some([u64::MAX, u64::MAX, u64::MAX]) };
        assert_eq!(Cost::of(&r), Some(Cost::MOST));
        r.cost = Some([3, 4, 5]);
        assert_eq!(Cost::of(&r), Some(Cost { keys: 3, bytes: 4, pictures: 5 }));
        let big = Cost { keys: u64::MAX, bytes: u64::MAX - 1, pictures: 7 };
        assert_eq!(big.plus(Cost { keys: 1, bytes: 9, pictures: 1 }), Cost { keys: u64::MAX, bytes: u64::MAX, pictures: 8 });
        // A bounded word never fits a real room, so it is still refused (but the nearest one).
        let mut b = Budget { keys: Some(1_000_000), bytes: Some(64 << 30), pictures: Some(16_384), returning: 0 };
        assert_eq!(b.take(Cost::MOST), Err(Limit::Keys));
    }

    #[test]
    fn pictures_of_an_area_not_loaded_yet_are_not_counted_as_held() {
        let said = Some(Cost { keys: 900, bytes: 1 << 30, pictures: 4_000 });
        // Chosen, files not in yet: it holds nothing of the game.
        assert_eq!(Cost::held(0, 0, said, false), Cost::default());
        // Loaded: what it measured here, and its pictures by the server's word.
        assert_eq!(Cost::held(12, 345, said, true), Cost { keys: 12, bytes: 345, pictures: 4_000 });
        // An older server says nothing: no pictures credited.
        assert_eq!(Cost::held(12, 345, None, true).pictures, 0);
    }

    #[test]
    fn a_reference_names_its_area_in_whole_metres() {
        let r = larp_net::proto::ResourceRef { name: "x".into(), hash: String::new(), area: Some([-10, -20, 30, 40]), reach: Some(70), cost: None };
        assert_eq!(area_of(&r), Some(Area { low: [-10., -20.], high: [30., 40.], reach: 70. }));
        let bad = larp_net::proto::ResourceRef { area: Some([10, 0, -10, 0]), ..r.clone() };
        assert_eq!(area_of(&bad), None);
        assert_eq!(area_of(&larp_net::proto::ResourceRef { area: None, ..r }), None);
    }

    /// A server as the game meets it: large answers one at a time, at most 32 waiting (more
    /// are dropped), and answers to asks it dropped never come.
    struct Server {
        waiting: std::collections::VecDeque<String>,
        most: usize,
    }

    impl Server {
        fn ask(&mut self, name: &str) {
            if self.waiting.len() < self.most {
                self.waiting.push_back(name.to_owned());
            }
        }
    }

    #[test]
    fn a_cold_spot_choosing_64_areas_gets_them_all_a_few_at_a_time() {
        let names: Vec<String> = (0..64).map(|i| format!("city_{i}")).collect();
        let mut asks = Asks::default();
        let mut have = BTreeSet::new();
        // Other large asks (a big resource at join) already fill most of the server's room.
        let mut server = Server { waiting: (0..28).map(|i| format!("other_{i}")).collect(), most: 32 };
        let mut now = Instant::now();
        let mut most_asking = 0;
        for _tick in 0..2000 {
            let missing: Vec<String> = names.iter().filter(|n| !have.contains(*n)).cloned().collect();
            if missing.is_empty() {
                break;
            }
            for n in asks.due(&missing, 0, now) {
                server.ask(&n);
            }
            most_asking = most_asking.max(asks.asked.len());
            // One large answer a second.
            if let Some(n) = server.waiting.pop_front() {
                asks.came(&n, now);
                if n.starts_with("city_") { have.insert(n); }
            }
            now += Duration::from_secs(1);
        }
        assert_eq!(have.len(), 64);
        assert!(most_asking <= MAX_ASKING, "{most_asking}");
    }

    /// 100 large resources at a join: asked for all at once, the server dropped those past 32 and
    /// they never came.
    #[test]
    fn a_join_with_many_large_resources_gets_them_all() {
        let names: Vec<String> = (0..100).map(|i| format!("res_{i:03}")).collect();
        let (mut asks, mut now) = (OtherAsks::default(), Instant::now());
        // Area resources wait there too.
        let mut server = Server { waiting: (0..MAX_ASKING).map(|i| format!("city_{i}")).collect(), most: 31 };
        let (mut have, mut sent) = (BTreeSet::new(), 0);
        for _ in 0..150 {
            let missing: Vec<String> = names.iter().filter(|n| !have.contains(*n)).cloned().collect();
            for n in asks.due(&missing, 0, now) {
                sent += 1;
                server.ask(&n);
            }
            if let Some(n) = server.waiting.pop_front() {
                asks.came(&n, now);
                have.insert(n);
            }
            now += Duration::from_secs(1);
        }
        assert!(names.iter().all(|n| have.contains(n)));
        assert_eq!(sent, 100, "none dropped, none asked for twice");
    }

    #[test]
    fn a_stalled_join_keeps_its_limit_and_retries_the_oldest_first() {
        let names: Vec<String> = (0..40).map(|i| format!("res_{i}")).collect();
        let (mut asks, mut now) = (OtherAsks::default(), Instant::now());
        let first = &names[..MAX_ASKING_OTHERS];
        assert_eq!(asks.due(&names, 0, now), first);
        // Even after hitting the backoff ceiling, every stalled name gets another turn.
        for delay in [30, 60, 120, 120] {
            for name in first {
                now += Duration::from_secs(delay);
                assert_eq!(asks.due(&names, 0, now), std::slice::from_ref(name));
                assert!(asks.due(&names, 0, now + Duration::from_secs(1)).is_empty());
            }
        }
        asks.came(&names[0], now);
        assert_eq!(asks.due(&names[1..], 0, now), std::slice::from_ref(&names[first.len()]));
    }

    #[test]
    fn a_lost_resource_is_asked_for_again_but_those_behind_a_slow_one_are_not_all() {
        let missing: Vec<String> = (0..10).map(|i| format!("res_{i}")).collect();
        let (mut asks, t) = (OtherAsks::default(), Instant::now());
        assert_eq!(asks.due(&missing, 0, t), missing);
        let after = |s| t + Duration::from_secs(s);
        assert!(asks.due(&missing, 0, after(29)).is_empty());
        // Nothing for 30 s: lost, or one slow one. One is asked for again, then the next.
        assert_eq!(asks.due(&missing, 0, after(30)), ["res_0"]);
        assert!(asks.due(&missing, 0, after(31)).is_empty());
        assert_eq!(asks.due(&missing, 0, after(60)), ["res_1"]);
        // While others come nothing is.
        asks.came("res_2", after(80));
        let left: Vec<String> = missing.iter().filter(|n| *n != "res_2").cloned().collect();
        assert!(asks.due(&left, 0, after(100)).is_empty());
        // One that never comes keeps no other waiting: a new one goes at once.
        let more: Vec<String> = left.iter().cloned().chain(["new".to_owned()]).collect();
        assert_eq!(asks.due(&more, 0, after(101)), ["new"]);
        // Its files changed: asked for at once.
        asks.forget("res_5");
        assert_eq!(asks.due(&more, 0, after(102)), ["res_5"]);
    }

    #[test]
    fn what_is_read_from_the_cache_takes_the_same_few_places() {
        // A fast player over a cached city: 40 parts wanted, and one more under them a moment later.
        let mut missing: Vec<String> = (0..40).map(|n| format!("city_{n}")).collect();
        let (mut asks, t) = (Asks::default(), Instant::now());
        let first = asks.due(&missing, 0, t);
        assert_eq!(first.len(), MAX_ASKING);
        missing.retain(|n| !first.contains(n)); // on the disk thread: no longer missing
        missing.insert(0, "under".into());
        assert!(asks.due(&missing, MAX_ASKING, t).is_empty());
        assert_eq!(asks.due(&missing, MAX_ASKING - 1, t), ["under"], "next, not behind the other 32");
    }

    #[test]
    fn a_lost_ask_is_made_again_later_and_later() {
        let missing = vec!["city_1".to_owned()];
        let mut asks = Asks::default();
        let t0 = Instant::now();
        assert_eq!(asks.due(&missing, 0, t0), missing);
        // On its way: not asked again.
        assert!(asks.due(&missing, 0, t0 + ASK_AGAIN / 2).is_empty());
        // Lost: asked again, then after twice as long.
        let t1 = t0 + ASK_AGAIN;
        assert_eq!(asks.due(&missing, 0, t1), missing);
        assert!(asks.due(&missing, 0, t1 + ASK_AGAIN).is_empty());
        let t2 = t1 + ASK_AGAIN * 2;
        assert_eq!(asks.due(&missing, 0, t2), missing);
        // Never longer than the longest wait.
        let mut t = t2;
        for _ in 0..10 {
            t += ASK_AGAIN_MOST;
            assert_eq!(asks.due(&missing, 0, t), missing);
        }
        // Come, or no longer chosen: forgotten.
        asks.came("city_1", t);
        assert!(asks.asked.is_empty());
        asks.due(&missing, 0, t);
        assert!(asks.due(&[], 0, t).is_empty() && asks.asked.is_empty());
    }

    /// An area let go and its cached files pruned is asked for again on every trip back.
    #[test]
    fn an_evicted_area_is_asked_for_on_every_trip_back() {
        let missing = vec!["city_1".to_owned()];
        let mut asks = Asks::default();
        let mut t = Instant::now();
        for _trip in 0..20 {
            assert_eq!(asks.due(&missing, 0, t), missing, "asked on arrival");
            asks.came("city_1", t + Duration::from_secs(2));
            // Left: no longer chosen, so nothing is asked.
            t += Duration::from_secs(60);
            assert!(asks.due(&[], 0, t).is_empty());
        }
    }

    /// At 100 m/s: what lies ahead is run long before it is near, what is behind goes first when
    /// room is short, and one the player reaches sooner is asked for sooner.
    #[test]
    fn a_fast_player_runs_what_lies_ahead() {
        let one = |x: f32| Area { low: [x, -100.], high: [x + 100., 100.], reach: 300. };
        let row = |x: i32| (format!("a{x:05}"), (one(x as f32), Cost { keys: 10, ..Cost::default() }));
        let areas: BTreeMap<String, (Area, Cost)> = (-20..40).map(|k| row(k * 100)).collect();
        let none = BTreeSet::new();
        let still = super::choose(&areas, &none, Some([50., 0.]), [0.; 2], Budget::default()).chosen;
        assert!(!still.contains("a01300"));
        let (way, every) = super::way([100., 0.]);
        assert_eq!((way, every), ([1200., 0.], EVERY_FAST));
        let moving = super::choose(&areas, &none, Some([50., 0.]), way, Budget::default()).chosen;
        assert!(moving.contains("a01300") && moving.is_superset(&still));
        // Room for ten of them: those on the way, not those behind.
        let short = super::choose(&areas, &none, Some([50., 0.]), way, Budget { keys: Some(100), ..Budget::default() }).chosen;
        assert!(short.contains("a00000") && short.contains("a00500") && !short.contains("a-0300"), "{short:?}");
        assert!(rank(&one(200.), [50., 0.], way) < rank(&one(700.), [50., 0.], way), "the one reached first goes first");
        assert_eq!(super::way([5., 5.]), ([0.; 2], EVERY), "on foot nothing changes");
        assert_eq!(super::way([f32::NAN, 0.]), ([0.; 2], EVERY));
    }
}
