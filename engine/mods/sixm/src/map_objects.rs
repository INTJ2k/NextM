//! The objects of a server's map files (`maps` in resource.toml), server
//! resources (`prop.place` / `prop.remove` / `prop.clear`, received over
//! `sixm:props1`), and client scripts (`prop.set` / `prop.clear` / `prop.hide` /
//! `prop.unhide`, and `world.place` / `world.remove`), placed in this game.
//!
//! A resource's map files come with its bundle, already checked by the server;
//! they are read again here and nothing in them is trusted. Server-placed and
//! client-script props share the same streaming placer and game limits. Each object is made when
//! the player comes within its `distance` and removed again beyond it (a little
//! farther, so that walking along the edge does not make and remove it over and
//! over). One the game takes away by itself is made again. The objects of a
//! resource go when it stops or restarts, and all of them when the player
//! leaves the server.
//!
//! The game makes an object a few frames after it is asked to and says nothing
//! about which one it made: the one found in its column (the game may lift a new
//! object by part of its own height), with that model, that belongs to us and is
//! no other entry's, is the one. Creation is asynchronous and the returned box is
//! not a handle we can keep: a site whose create is unresolved is never asked for
//! a second time, and a create still unmatched after [`LOST_AFTER`] is lost.
//!
//! Objects are only made while the title's script-entity table (one for every
//! object scripts make) keeps a reserve, nearest first; the rest wait.
//!
//! A hide entry takes the game's own parts of that model out of a sphere. The
//! game's hide acts only on the parts loaded when it is made (one made far away,
//! or before the place streams out and in again, takes nothing: tested
//! 2026-12-17), so while the player is within [`HIDE_RANGE`] of it it is made
//! again every [`HIDE_REFRESH`] (taken back and made in the same tick: nothing
//! shows in between), and beyond that it is taken back. It never takes objects
//! that scripts made (map files' objects included), so a map can swap a stock
//! part for its own at the same place.
//!
//! A far placement (`lod_of`: the positions of the placements it stands in for, a city's distance
//! model baked by tools/bake-map.py) is made only while one of those isn't in the game, and taken
//! back once every one of them is (a far placement among them counts as in the game while the
//! ones it stands in for are): the near shapes come in first, then the far one goes. It is never
//! released to the game (which culls released objects past ~223 m: [`RELEASED_REACH`]), so it is
//! made and kept out to its own distance.

use crate::labels::{Id, IdRef};
use crate::{clock, world};
use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod, Vector3, game};
use std::sync::Mutex;
use std::time::{Duration, Instant};

mod scenery;
#[cfg(all(test, windows))]
mod stream_sim;

// Map files' entries and hides have no count: a resource's bundle bounds what it sends, and
// what is made in the world goes nearest first by the title's real pools (the script-entity
// tracker and the side-record pool, read live: [`tracker_room`], [`pool_room`]).
/// The wire event carrying server-placed resource props (`prop.place` / `prop.remove` / `prop.clear`).
pub(crate) const SERVER_EVENT: &str = "sixm:props1";
/// The most server-placed props (`prop.place`) one resource, and all resources
/// together, may keep on the client.
pub(crate) const SERVER_PER_RESOURCE: usize = 512;
pub(crate) const SERVER_ALL: usize = 2048;
/// Objects one resource's client scripts keep placed in this game ([`script_place`]); they share
/// the game's own limits ([`SHOWN_MAX`] near the player at once, the title's pools) with every other.
pub(crate) const SCRIPT_PER_RESOURCE: usize = 2048;
/// The most keyed client-script props (`prop.set`) one resource, and all resources together, may keep.
const CLIENT_PROP_PER_RESOURCE: usize = 512;
const CLIENT_PROP_ALL: usize = 2048;
/// The most client-script hides (`prop.hide`) one resource may keep (sharing [`HIDES_MAX`]).
const SCRIPT_HIDES_PER_RESOURCE: usize = 64;
/// Ids handed to `world.place` objects in this game.
static SCRIPT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
const MAX_SERVER_OWNER_BYTES: usize = 64;
pub(crate) const DEFAULT_DISTANCE: f64 = 150.0;
/// The most in-place script prop moves and settle-property retries applied in one frame.
const MOVE_A_FRAME: usize = 32;
/// The most released models unloaded in one frame.
const UNLOAD_A_FRAME: usize = 32;
/// The most late-arrival specs probed in one look.
const LATE_A_LOOK: usize = 16;
/// Thresholds after which an unconfirmed delete logs once while staying alive for retry/handoff.
const DELETE_MAX_ATTEMPTS: u8 = 4;
const DELETE_FAIL_MAX_ATTEMPTS: u8 = 12;
const DELETE_FAIL_RETRY_MAX: Duration = Duration::from_secs(4);
const DELETE_MAX_AGE: Duration = Duration::from_secs(45);
/// Backoff and once-only log thresholds for failed cleanup natives (`DELETE_OBJECT`, `REMOVE_MODEL_HIDE`, model unload).
const CLEANUP_RETRY_AFTER: Duration = Duration::from_millis(500);
const CLEANUP_MAX_ATTEMPTS: u8 = 8;
const CLEANUP_MAX_AGE: Duration = Duration::from_secs(20);
/// Bounded retry cap for unlinking a stale cleanup ledger once all cleanup queues are already empty.
const UNLINK_MAX_ATTEMPTS: u8 = 4;
/// Immediate retry attempts during DLL unload before persisting survivors for reload.
const UNLOAD_IMMEDIATE_TRIES: usize = 3;
/// Same-process-instance ledger persisted on DLL unload when any cleanup remains unconfirmed.
const CLEANUP_LEDGER: &str = "map_objects_cleanup.txt";
/// Maximum cleanup ledger size read or written (384 KiB).
const CLEANUP_LEDGER_MAX_BYTES: usize = 384 * 1024;
/// Bounded exponential retry backoff for transiently refused `settle()` native calls.
const MOVE_RETRY_BASE: Duration = Duration::from_millis(200);
const MOVE_RETRY_MAX: Duration = Duration::from_secs(2);
const MOVE_MAX_ATTEMPTS: u8 = 10;
/// The farthest from the origin on any axis an entry may sit (m).
const REACH: f64 = 100_000.0;
/// The side of a cell of the entries' grid (m): a look only goes through the cells within reach
/// of the player and the entries in play, however many a map has.
const CELL: f32 = 128.0;
/// The most objects of map files in this game at once: the nearest ones.
const SHOWN_MAX: usize = 400;
/// The most map objects we keep released to the game at once (release mode), counting the ones
/// being taken back to delete. This is our own ceiling, not a measured limit of the game: the
/// title's real object limit is under investigation. When it is full, the farthest released
/// objects make room for nearer waiting ones ([`EVICT_MARGIN`], [`EVICT_NEVER_WITHIN`]).
const RELEASED_MAX: usize = 4_000;
/// A released object is freed for a waiting one only when the waiting one is at least this much
/// nearer the player (m): hysteresis, so a pair never swaps back and forth.
const EVICT_MARGIN: f32 = 25.0;
/// A released object nearer the player than this (m) is never freed to make room.
const EVICT_NEVER_WITHIN: f32 = 150.0;
/// The most released objects freed in one look, and in any one second.
const EVICT_A_LOOK: usize = 32;
const EVICT_A_SECOND: usize = 400;
/// Released objects this close in distance (m) count as tied: the one behind the player's travel
/// direction is freed first.
const EVICT_TIE: f32 = 5.0;
const CULL_GRACE: Duration = Duration::from_secs(15);
const RELEASE_MATCH: f32 = 1.0;
/// The most objects asked for in one look (a frame's worth of work).
const ASK_A_LOOK: usize = 4;
/// What placement takes of a frame at most, within what map work has left ([`crate::low_fps::map_work_left`]).
const STREAM_SLICE: Duration = Duration::from_millis(5);
#[cfg(windows)]
const STREAM_ATTEMPTS: usize = 24;
#[cfg(not(windows))]
const STREAM_ATTEMPTS: usize = 16;
const LOAD_AHEAD_MAX: usize = 128;
const PREPARE_RETRY: Duration = Duration::from_millis(45);
const RANK_DRIFT: f32 = 2.0;
const PREPARE_PROBES: usize = 64;
#[cfg(windows)]
const FIT_NEAR: usize = 48;
#[cfg(windows)]
const WARM_MAX: usize = 384;
/// Models asked of the game and not ready yet, past which only the solid ground on the player's way
/// ([`Placer::rank_ground`]) is asked for: the game loads some 60 to 80 a second, one after
/// another, so what is asked for behind this many comes a second later.
#[cfg(windows)]
const COLD_MOST: usize = 32;
/// As many as [`Window`] lets it grow to where the game loads faster than that (live 2026-12-23: 151
/// models in one second, 59 of them within 100 ms, with this never past 32).
#[cfg(windows)]
const COLD_MOST_FAST: usize = 128;
/// The same for entries whose model is being loaded, of the [`LOAD_AHEAD_MAX`].
const LOADING_REST_MOST: usize = 48;
#[cfg(windows)]
const WARM_RETIRE_A_FRAME: usize = 24;
/// How many of the models asked for the game is asked about in a model frame, and how often each.
#[cfg(windows)]
const WARM_POLLS: usize = 16;
#[cfg(windows)]
const WARM_POLL_EVERY: Duration = Duration::from_millis(150);
#[cfg(windows)]
const WARM_RETRY: Duration = Duration::from_secs(1);
#[cfg(windows)]
const AHEAD_SLICE: Duration = Duration::from_millis(1);
/// The same for a fast player (within what the rest of the tick leaves): a solid's collision takes
/// some 2 ms, and at 100 m/s a dense city has 40 and more new models a second.
#[cfg(windows)]
const AHEAD_SLICE_FAST: Duration = Duration::from_millis(5);
/// The same while the player is held on the way into a map ([`crate::low_fps::MAP_SHARE_HELD`]).
#[cfg(windows)]
const AHEAD_SLICE_HELD: Duration = Duration::from_millis(10);
#[cfg(windows)]
const WARM_FOR: Duration = Duration::from_secs(4);
/// How often the entries are looked at.
const LOOK_EVERY: Duration = Duration::from_millis(200);
/// The same for a player at 50 m/s or more ([`crate::low_fps::rush`]): what comes in reach waits for the
/// next look, and at 100 m/s that was 20 m of the 65 between there and 150 m.
const LOOK_EVERY_RUSH: Duration = Duration::from_millis(100);
/// An object goes this much beyond its distance (m).
const KEEP_BEYOND: f32 = 25.0;
/// How long the game may take to load a model before it is asked again (after
/// [`RETRY_AFTER`]). A dispatched create is never asked again: see [`LOST_AFTER`].
const LOAD_FOR: Duration = Duration::from_secs(10);
const RETRY_AFTER: Duration = Duration::from_secs(5);
/// How far from its place a new object is looked for (m): the game may put
/// a tall model's origin off the place it was asked for.
const FIND_WITHIN: f32 = 2.0;
/// When the shared script-entity tracker can't be read, our own outstanding and live
/// objects are bounded by this instead.
const FALLBACK_MAX: usize = 128;
/// Verified model bounds must be finite and their height sane.
const MAX_MATCH_HEIGHT: f32 = 512.0;
/// A create this recent is looked for between looks too ([`catch_early`]).
const EARLY_FOR: Duration = Duration::from_millis(800);
const EARLY_A_FRAME: usize = 16;
/// A create unmatched this long is lost: its admission goes back and it is never asked again.
const LOST_AFTER: Duration = Duration::from_secs(30);
/// Only after a closest hit was rejected; rotate through two offsets per probe.
const OFFSET_PROBES: u8 = 2;
/// How long an object that turns up for a request given up on is still looked for, to be deleted.
const LATE_FOR: Duration = Duration::from_secs(30);
/// How many shown objects are checked for still being there in one look.
const CHECK_A_LOOK: usize = 32;
/// The same for those that come back in reach (the player turned round): the game takes what is
/// some 223 m off, and until that is seen there is a hole where they were.
const RETURNED_A_LOOK: usize = 96;
const DELETE_A_FRAME: usize = 8;
const DELETE_SLICE: Duration = Duration::from_micros(750);
const STREAM_SAMPLE: Duration = Duration::from_secs(1);
const POP_IN_METRES: f32 = 150.0;

/// The most hides scripts set at once (`map.hide`, a runtime API; map files' hides have no count).
const HIDES_MAX: usize = 1024;
/// The most hides applied or taken back in one look.
const HIDE_A_LOOK: usize = 64;
/// A hide is kept while the player is this far beyond its sphere (m).
const HIDE_RANGE: f32 = 500.0;
/// How often a kept hide is made again, for parts that streamed in since.
const HIDE_REFRESH: Duration = Duration::from_secs(2);

/// What a hide needs now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum HideStep {
    Nothing,
    /// Make it (it is not in the game).
    Apply,
    /// Take it back and make it again (parts may have streamed in).
    Refresh,
    /// Take it back (the player is out of range).
    Withdraw,
}

/// `made`: when it was last made, if it is in the game; `near`: the player is
/// within range of it.
pub(crate) fn hide_step(made: Option<Instant>, near: bool, now: Instant) -> HideStep {
    match (made, near) {
        (None, true) => HideStep::Apply,
        (Some(at), true) if now.duration_since(at) >= HIDE_REFRESH => HideStep::Refresh,
        (Some(_), false) => HideStep::Withdraw,
        _ => HideStep::Nothing,
    }
}

/// One hide entry of a map file: the game's parts of `model` in the sphere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HideSpec {
    pub model: u64,
    pub pos: [f32; 3],
    pub radius: f32,
    pub entity: bool,
}

impl HideSpec {
    pub(crate) fn new(model: u64, pos: [f64; 3], radius: f64) -> Result<Self, &'static str> {
        if model == 0 {
            return Err("hide: model is a non-zero 16-hex-digit hash");
        }
        if !pos.iter().all(|v| v.is_finite() && v.abs() <= REACH) {
            return Err("hide: x, y and z must be finite numbers within 100000");
        }
        if !radius.is_finite() || !(0.1..=25.0).contains(&radius) {
            return Err("hide: radius must be a number from 0.1 to 25");
        }
        Ok(Self {
            model,
            pos: pos.map(|v| clean_zero(v as f32)),
            radius: radius as f32,
            entity: false,
        })
    }
}

struct Hide {
    // Map files and `prop.hide` entries have `key: None`. Zero queues a `props.world_hide` entry for withdrawal.
    key: Option<u32>,
    /// `Some(id)` for client script `prop.hide` entries (`key == None`, `generation == 0`).
    script_key: Option<Id>,
    owner: String,
    generation: u64,
    spec: HideSpec,
    /// When it was last made, while it is in the game.
    made: Option<Instant>,
}

/// One object of a map file, server `prop.place`, client `prop.set`, or `world.place`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spec {
    pub model: u64,
    pub pos: [f32; 3],
    /// Degrees about X, Y and Z.
    pub rotation: [f32; 3],
    pub solid: bool,
    pub frozen: bool,
    pub distance: f32,
}

impl Spec {
    pub(crate) fn new(
        model: u64,
        pos: [f64; 3],
        rotation: [f64; 3],
        solid: bool,
        frozen: bool,
        distance: f64,
    ) -> Result<Self, &'static str> {
        if model == 0 {
            return Err("server prop: model is a non-zero 16-hex-digit hash");
        }
        if !pos.iter().all(|v| v.is_finite() && v.abs() <= REACH) {
            return Err("server prop: x, y and z must be finite numbers within 100000");
        }
        if !rotation.iter().all(|v| v.is_finite() && v.abs() <= 360.0) {
            return Err("server prop: rx, ry and rz must be finite degrees from -360 to 360");
        }
        if !distance.is_finite() || !(1.0..=1000.0).contains(&distance) {
            return Err("server prop: distance must be a number from 1 to 1000");
        }
        Ok(Self {
            model,
            pos: pos.map(|v| clean_zero(v as f32)),
            rotation: rotation.map(|v| clean_zero(v as f32)),
            solid,
            frozen,
            distance: distance as f32,
        })
    }
}

fn clean_zero(v: f32) -> f32 {
    if v == 0.0 { 0.0 } else { v }
}

/// Parses a 64-bit model hash (`"0x"`/`"0X"` optional + 16 hex digits, nonzero).
pub(crate) fn parse_script_model(raw: &str) -> Option<u64> {
    let hex = raw
        .strip_prefix("0x")
        .or_else(|| raw.strip_prefix("0X"))
        .unwrap_or(raw);
    if hex.len() != 16 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(hex, 16).ok().filter(|&m| m != 0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    /// Not in this game.
    Away,
    /// Not in this game; not asked for again before then.
    Wait(Instant),
    Loading(Instant),
    /// `CREATE_OBJECT` ran: its object is looked for in the model's column until found or
    /// [`LOST_AFTER`]. Never asked for a second time meanwhile.
    Asked(Pending),
    /// In the game, together with the last confirmed `frozen`/`solid` flags written to it
    /// (`None` until the corresponding native call succeeds).
    Shown {
        guid: Guid,
        frozen: Option<bool>,
        solid: Option<bool>,
    },
    /// Settled, with a position receipt for checks after script ownership is dropped.
    /// While leaving it stays associated with this entry until cull or exact deletion.
    Released { guid: Guid, leaving: Option<Instant>, row_free: bool },
    /// No match after [`LOST_AFTER`]. Do not dispatch a duplicate for this entry.
    Lost,
    /// The game has no such model: never asked for.
    Refused,
}

/// A dispatched create: when, the model's height (the column it is matched in),
/// the original position `CREATE_OBJECT` was dispatched at (so in-place `prop.set`
/// moves while `Asked` still match the spawning entity and sweep late arrivals at
/// the right spot), and where the bounded column probe goes on from.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pending {
    since: Instant,
    height: f32,
    offset: u8,
    pos: [f32; 3],
}

impl Pending {
    fn new(since: Instant, height: f32, pos: [f32; 3]) -> Self {
        Self { since, height, offset: 0, pos }
    }

    fn expired(self, now: Instant) -> bool {
        now.saturating_duration_since(self.since) >= LOST_AFTER
    }
}

/// What `models status` counts of the placer's creates (since the last disconnect).
#[derive(Default)]
struct Lifecycle {
    sent: u64,
    /// `CREATE_OBJECT` gave no reply: looked for like a sent one, never sent again.
    uncertain: u64,
    found: u64,
    height_found: u64,
    late_found: u64,
    disappeared: u64,
    lost: u64,
    late_expired: u64,
}

impl State {
    fn guid(self) -> Option<Guid> {
        match self {
            Self::Shown { guid, .. } | Self::Released { guid, .. } => Some(guid),
            _ => None,
        }
    }
}

/// Per-component dirty flags for a `Shown` entry whose native write has not yet succeeded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DirtyProps {
    mission: bool,
    coords: bool,
    rotation: bool,
    frozen: bool,
    solid: bool,
}

impl DirtyProps {
    fn any(self) -> bool {
        self.mission || self.coords || self.rotation || self.frozen || self.solid
    }

    fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Confirmed collision-box installation state for an entry's spawned model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SolidState {
    /// Not requested solid (or not spawned yet).
    #[default]
    NotRequested,
    /// Confirmed solid before `CREATE_OBJECT` (installed boxes or native collision present).
    Ready,
    /// Collision installation transiently failed / drawable not ready yet; retries before spawning solid.
    Pending,
    /// Collision installation permanently refused for this model/run (e.g. off, unsupported build,
    /// no geometry, memory budget full, or `MOST_TRIES` exhausted).
    Refused,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Origin {
    /// Static entry from `.map.json`, retired by `(owner, generation)`.
    MapFile { generation: u64 },
    /// Client-side keyed script prop (`prop.set`), keyed by `(owner, key)` and released on script stop.
    ClientProp { key: Id },
    /// Authoritative server-placed prop (`prop.place`), keyed by server-assigned `id`.
    ServerProp { id: u64 },
    /// Placed by one of this game's client scripts (`world.place`): only this game has it.
    Script { id: u64 },
}

struct Entry {
    owner: String,
    origin: Origin,
    spec: Spec,
    state: State,
    /// Last confirmed world position of a `State::Released` entry while an in-place
    /// `prop.set` move is still pending in `flush_pending`, so identity checks and deletes
    /// match where the entity actually stands in the engine.
    released_pos: Option<[f32; 3]>,
    /// Per-component native writes still pending on a `Shown` or `Released` object after `prop.set` or partial `settle()`.
    dirty: DirtyProps,
    /// Earliest instant to retry transiently failed native writes on a `Shown` or `Released` object.
    dirty_retry_at: Option<Instant>,
    /// Consecutive native-write retry count (for bounded exponential backoff).
    dirty_failures: u8,
    /// Confirmed collision-box installation state from `own_models` before `CREATE_OBJECT`.
    solid_state: SolidState,
    prepare_after: Option<Instant>,
    /// Holds an object we regrabbed to move here ([`recycle`]) that isn't confirmed released yet:
    /// a regrab in flight until then (or until its delete is confirmed).
    regrab_held: bool,
    /// A far placement: the positions of the placements it stands in for ([`mark_far`]).
    lod_of: Option<Box<[[f32; 3]]>>,
    /// A far placement whose placements are all in the game, and stay there for now: not wanted
    /// ([`mark_far`]).
    lod_hidden: bool,
    /// How many layers of far placements it stands over: 0 a near placement, 1 a far one of near
    /// ones, 2 one of those... ([`index`]).
    layer: u8,
    /// Whether a plainer far placement stands in for it too ([`far_group`]).
    backed: bool,
    /// A far placement in the game, made not to be drawn: what it stands for is all there, and
    /// about to go ([`veil`]).
    veiled: bool,
    /// All it stands in for is in the game ([`mark_far`]): it isn't drawn.
    lod_covered: bool,
    /// Shown from no farther than this, while the script-entity rows are too few for every far
    /// placement within reach ([`far_room`]).
    held_to: f32,
}

impl Entry {
    fn new(owner: String, origin: Origin, spec: Spec) -> Self {
        Self { owner, origin, spec, state: State::Away, released_pos: None, dirty: DirtyProps::default(), dirty_retry_at: None, dirty_failures: 0, solid_state: SolidState::NotRequested, prepare_after: None, regrab_held: false, lod_of: None, lod_hidden: false, layer: 0, backed: false, veiled: false, lod_covered: false, held_to: f32::INFINITY }
    }

    /// Position where a `State::Released` entity is currently expected in the game world.
    fn expected_pos(&self) -> [f32; 3] {
        self.released_pos.unwrap_or(self.spec.pos)
    }

    /// How far it is shown from now (m).
    fn seen_from(&self) -> f32 {
        self.spec.distance.min(self.held_to)
    }

    fn is_map_file(&self) -> bool {
        matches!(self.origin, Origin::MapFile { .. })
    }

    fn is_client_prop(&self) -> bool {
        matches!(self.origin, Origin::ClientProp { .. })
    }

    fn client_key(&self) -> Option<&Id> {
        match &self.origin {
            Origin::ClientProp { key } => Some(key),
            _ => None,
        }
    }

    fn map_generation(&self) -> Option<u64> {
        match self.origin {
            Origin::MapFile { generation } => Some(generation),
            _ => None,
        }
    }

    fn is_server_prop(&self) -> bool {
        matches!(self.origin, Origin::ServerProp { .. })
    }

    fn server_id(&self) -> Option<u64> {
        match self.origin {
            Origin::ServerProp { id } => Some(id),
            _ => None,
        }
    }

    fn script_id(&self) -> Option<u64> {
        match self.origin {
            Origin::Script { id } => Some(id),
            _ => None,
        }
    }

    fn map_leaving(&self, leaving: &[(String, u64)]) -> bool {
        self.map_generation()
            .is_some_and(|g| leaves(leaving, &self.owner, g))
    }

    fn reset_away(&mut self) {
        self.veiled = false;
        self.state = State::Away;
        self.released_pos = None;
        self.regrab_held = false;
        self.prepare_after = None;
        self.solid_state = SolidState::NotRequested;
        self.dirty.clear();
        self.dirty_retry_at = None;
        self.dirty_failures = 0;
    }

    fn record_dirty_failure(&mut self, m: &Mod, now: Instant) -> bool {
        self.dirty_failures = self.dirty_failures.saturating_add(1);
        if self.dirty_failures >= MOVE_MAX_ATTEMPTS {
            m.log(&format!(
                "map objects: [{}] could not apply pending update for {:016x} after {} attempt(s)",
                self.owner, self.spec.model, self.dirty_failures
            ));
            self.dirty_retry_at = None;
            false
        } else {
            self.dirty_retry_at = Some(now + move_retry_delay(self.dirty_failures));
            true
        }
    }
}

/// Less than this share of the distance a thing shows within left when it got there: late. One that
/// shows from 100 m comes under 150 m always; that alone says nothing.
const LATE: f32 = 0.72;

#[derive(Default, Clone, Copy)]
struct StreamSample {
    acquired: u32,
    retired: u32,
    under_150m: u32,
    /// Collision without a picture: no pop-in, however near.
    undrawn: u32,
    /// Got only well inside what they show within ([`LATE`]), and the worst of them: at, of (m).
    behind: u32,
    worst_behind: Option<(f32, f32)>,
    nearest: Option<f32>,
    culled_near: u32,
    nearest_cull: Option<f32>,
    regrab_deletes: u32,
    /// Why far released objects weren't moved ([`Miss`]).
    recycle_miss: [u32; 6],
    /// Released objects freed to make room for nearer waiting ones, and the nearest of them (m).
    evicted: u32,
    /// Released objects moved to a waiting entry of the same model instead (no create, no delete).
    recycled: u32,
    nearest_evicted: Option<f32>,
    models_built: u64,
    models_prepared: u32,
    #[cfg(windows)]
    prep: PrepSample,
    stages: PlacementCosts,
}

#[cfg(windows)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct PrepSample {
    calls: u32, scanned: u32, tried: u32, finished: u32, stream: u32, requested: u32,
    full: u32, fit: u32, collision: u32, key: u32, cooldown: u32, invalid: u32, budget: u32,
    expired: u32, retired: u32, yield_place: u32, came: u32, came_ms: u32,
}

#[cfg(windows)]
impl PrepSample {
    fn merge(&mut self, s: Self) {
        macro_rules! sum { ($($field:ident),*) => { $(self.$field = self.$field.saturating_add(s.$field);)* }; }
        sum!(calls, scanned, tried, finished, stream, requested, full, fit, collision, key, cooldown, invalid, budget, expired, retired, yield_place, came, came_ms);
    }
}

#[cfg(windows)]
impl PrepSample {
    fn came(&mut self, window: &mut Window, now: Instant, begun: Instant) {
        let took = now.saturating_duration_since(begun);
        self.came += 1;
        self.came_ms = self.came_ms.saturating_add(took.as_millis() as u32);
        window.came(took, now);
    }
}

/// How many models may be on their way at once ([`COLD_MOST`] to [`COLD_MOST_FAST`]): what the game
/// loads in a second isn't the same everywhere, but how long one takes tells. A long queue makes the
/// ground wait behind all of it, a short one leaves a fast player's city unasked for.
#[cfg(windows)]
struct Window { most: usize, since: Option<Instant>, took: Duration, n: u32 }

#[cfg(windows)]
impl Default for Window {
    fn default() -> Self { Self::new() }
}

#[cfg(windows)]
impl Window {
    const EVERY: Duration = Duration::from_millis(250);
    /// One on its way takes this long: there is room for more, or there are too many.
    const QUICK: Duration = Duration::from_millis(350);
    const SLOW: Duration = Duration::from_millis(700);

    const fn new() -> Self { Self { most: COLD_MOST, since: None, took: Duration::ZERO, n: 0 } }

    fn came(&mut self, took: Duration, now: Instant) {
        self.took += took;
        self.n += 1;
        let since = *self.since.get_or_insert(now);
        if now.saturating_duration_since(since) < Self::EVERY || self.n < 4 { return; }
        let each = self.took / self.n;
        if each <= Self::QUICK { self.most = (self.most + 8).min(COLD_MOST_FAST); }
        else if each >= Self::SLOW { self.most = (self.most * 3 / 4).max(COLD_MOST); }
        *self = Self { most: self.most, ..Self::new() };
    }
}

#[derive(Clone, Copy)]
enum PlacementStage { Rank, Survey, Load, Prepare, Dimensions, Site, Safety, Create, Find, Settle, Identity, Release, Validate }

#[derive(Clone, Copy, Default)]
struct PlacementCosts([(Duration, Duration, u32); 13]);

impl PlacementCosts {
    fn time<T>(&mut self, stage: PlacementStage, work: impl FnOnce() -> T) -> T {
        let t = clock::now();
        let value = work();
        self.add(stage, clock::since(t));
        value
    }

    fn add(&mut self, stage: PlacementStage, elapsed: Duration) {
        let (total, max, count) = &mut self.0[stage as usize];
        *total += elapsed;
        *max = (*max).max(elapsed);
        *count = count.saturating_add(1);
    }

    fn has_work(self) -> bool { self.0.iter().any(|&(_, _, count)| count != 0) }

    fn status(self, acquired: u32) -> String {
        let names = ["rank", "survey", "load", "prepare", "dimensions", "site", "safety", "create", "find", "settle", "identity", "release", "validate"];
        let fields = names.iter().zip(self.0).map(|(name, (sum, max, count))| {
            let us = |d: Duration| d.as_secs_f64() * 1e6;
            let per_acquired = if acquired == 0 { "-".into() } else { format!("{:.0}", us(sum) / f64::from(acquired)) };
            format!("{name}={per_acquired}/{count}/{:.0}", us(max))
        }).collect::<Vec<_>>().join(" ");
        format!("map stages (acquired={acquired}; us/acquired, samples, max us; latest active window): {fields}")
    }
}

#[derive(Default)]
struct StreamCounters {
    since: Option<Instant>,
    current: StreamSample,
    last: StreamSample,
    recent_stages: StreamSample,
    recent_placed: StreamSample,
}

impl StreamCounters {
    fn rotate(&mut self, now: Instant) {
        let since = *self.since.get_or_insert(now);
        let elapsed = now.saturating_duration_since(since);
        if elapsed >= STREAM_SAMPLE {
            if self.current.stages.has_work() { self.recent_stages = self.current; }
            if self.current.acquired != 0 { self.recent_placed = self.current; }
            self.last = if elapsed < STREAM_SAMPLE * 2 { self.current } else { StreamSample::default() };
            self.current = StreamSample::default();
            self.since = Some(now);
        }
    }

    fn stage_status(&self) -> String {
        // Prefer a window that acquired an object over prep-only activity. Never
        // lose the only acquired sample because the status poll was a second late.
        let sample = if self.current.acquired != 0 { self.current } else if self.recent_placed.acquired != 0 {
            self.recent_placed
        } else if self.current.stages.has_work() { self.current } else { self.recent_stages };
        sample.stages.status(sample.acquired)
    }

    fn culled(&mut self, d: f32) {
        self.current.culled_near = self.current.culled_near.saturating_add(1);
        if d.is_finite() {
            self.current.nearest_cull = Some(self.current.nearest_cull.map_or(d, |old| old.min(d)));
        }
    }

    /// `drawn`: not one of a map's solids nothing stands for from afar, collision without a picture.
    fn acquired(&mut self, distance: Option<f32>, within: f32, drawn: bool) {
        self.current.acquired = self.current.acquired.saturating_add(1);
        if !drawn {
            self.current.undrawn = self.current.undrawn.saturating_add(1);
            return;
        }
        if let Some(d) = distance.filter(|d| d.is_finite()) {
            self.current.nearest = Some(self.current.nearest.map_or(d, |old| old.min(d)));
            if d < POP_IN_METRES {
                self.current.under_150m = self.current.under_150m.saturating_add(1);
            }
            if d < LATE * within {
                self.current.behind += 1;
                if self.current.worst_behind.is_none_or(|(at, of)| d * of < at * within) {
                    self.current.worst_behind = Some((d, within));
                }
            }
        }
    }
}

#[derive(Default)]
struct Placer {
    entries: Vec<Entry>,
    hides: Vec<Hide>,
    scenery: scenery::Objects,
    /// The (owner, generation) pairs whose entries and hides go at the next looks.
    leaving: Vec<(String, u64)>,
    /// Requests given up on (timed out, or their entry retired): an object that turns up for one
    /// is deleted, until [`LATE_FOR`].
    late: Vec<(Spec, Instant)>,
    /// Objects queued for deletion or awaiting confirmed teardown (retained until engine confirms).
    pending_deletes: Vec<PendingDelete>,
    /// Models released by removals/stops, retained until `SET_MODEL_AS_NO_LONGER_NEEDED` succeeds.
    pending_unloads: Vec<PendingUnload>,
    /// Where the player is held on the way into a map: the game pulls their body some 300 m a second
    /// away from there until there is ground, and that is where the ground is to be made.
    held_at: Option<[f32; 3]>,
    /// Which way the player goes, when at some speed: near things ahead are made earlier ([`Placer::due_at`]).
    going: Option<[f32; 2]>,
    /// Active hides removed or replaced, retained until `REMOVE_MODEL_HIDE` succeeds or re-adopted.
    pending_unhides: Vec<PendingUnhide>,
    generations: u64,
    looked: Option<Instant>,
    /// Where the existence check goes on from.
    check_from: usize,
    /// Where bounded delete confirmation/retry probes go on from.
    delete_from: usize,
    /// Where bounded `Loading` retries rotate from so stuck `Pending` entries cannot starve ready ones.
    load_from: usize,
    /// Nearest-first admissions for this look. Invalid when an entry index changes.
    due: std::collections::VecDeque<usize>,
    rank_at: Option<(Vector3, Option<[f32; 2]>)>,
    ranks: Vec<usize>,
    /// How many of them, from the first, are solid ground on the player's way ([`refresh_rank`]).
    rank_ground: usize,
    /// Whose turn among the loading ones of the ground it is, and every how many turns another has one.
    ground_from: usize,
    load_turn: usize,
    #[cfg(windows)]
    prep_from: usize,
    #[cfg(windows)]
    window: Window,
    #[cfg(windows)]
    model_prep: std::collections::HashMap<(u64, bool), (Instant, bool)>,
    #[cfg(windows)]
    warm: std::collections::HashMap<u64, WarmTicket>,
    /// Where the hides' look goes on from.
    hide_from: usize,
    /// Where bounded `settle()` retries go on from (round-robin fairness).
    move_from: usize,
    /// Where bounded late-object sweeps go on from.
    late_from: usize,
    /// Entry indices by cell ([`CELL`]), and the farthest any entry is wanted from (m).
    grid: std::collections::HashMap<(i32, i32), Vec<u32>>,
    reach: f32,
    /// Far placements (`lod_of`), outside the grid and its reach: each is looked at out to its
    /// own distance. And while there are any, every map entry by its exact position.
    lods: Vec<usize>,
    by_pos: std::collections::HashMap<[u32; 3], Vec<u32>>,
    /// How far far placements of near ones are shown from ([`far_room`]).
    /// `None`: from their own distance.
    far_held_to: [Option<f32>; FAR_GROUPS],
    /// Stable horizontal direction for sharing the limited distant scenery rows.
    far_view: Option<[f32; 2]>,
    /// [`mark_far`]'s answers: entry, all it stands for is there, some of it is about to go.
    far_marks: Vec<(usize, bool, bool)>,
    /// Far placements on a cycle of links ([`lod_cycles`]), worked out with the index.
    lod_cycles: std::collections::HashSet<u32>,
    /// Entries in play: asked for, loading, shown, released or waiting. Every other one is away, lost or refused.
    live: Vec<usize>,
    /// Indices into `entries` with `Origin::ClientProp`, so `prop.set` never scans map files.
    client_prop_idx: Vec<usize>,
    /// Indices into `entries` with `Origin::ServerProp`, so server prop lookups never scan map files.
    server_idx: Vec<usize>,
    /// Staged snapshot across a multi-chunk `snap` (`reset: true` .. `done: true`).
    /// Committed atomically on `done: true` (pruning replaced entries *before* inserting new ones).
    server_snap: Option<std::collections::BTreeMap<u64, (String, Spec)>>,
    /// Client-local visual offsets applied in place to live server props (`prop.offset`).
    visual_offsets: std::collections::HashMap<u64, VisualOffset>,
    /// Grid cells or max reach changed: rebuild `grid` on the next `look()` (never in `flush_pending`).
    grid_dirty: bool,
    model_keys: std::sync::Arc<[u64]>,
    /// `entries` shrank via `retain`: rebuild `live` before the next frame's moves/retries or look.
    live_dirty: bool,
    /// `entries` shrank via `retain`: rebuild `client_prop_idx` before the next `prop.set`/`prop.clear`.
    client_prop_dirty: bool,
    /// `entries` shrank via `retain`: rebuild `server_idx` before the next server prop lookup.
    server_dirty: bool,
    /// At least one `Shown` or `Released` entry has `dirty.any()` with retries remaining.
    pending_moves: bool,
    /// Active when DLL unload could not confirm cleanup retirement or async ledger handoff yet;
    /// keeps remaining receipts alive and defers final DLL unload via `can_unload()`.
    unload_handoff: Option<UnloadHandoff>,
    /// True once a non-empty reload cleanup ledger has been atomically committed during unload,
    /// so a repeated `unload()` call cannot unlink the committed ledger.
    ledger_handed_off: bool,
    /// Set when a reload cleanup ledger is being read/retried off the game frame; preserves
    /// the file on recoverable I/O errors and applies only generation-matched results.
    pending_ledger_load: Option<PendingLedgerLoad>,
    /// Single active background ledger worker (Read, Write, or Unlink).
    active_ledger_job: Option<LedgerJob>,
    /// Monotonic generation tag for background cleanup-ledger requests.
    ledger_gen: u64,
    /// Monotonic revision bumped whenever local unload survivors change (for Write commit ACK).
    survivors_rev: u64,
    /// Path confirmed absent/unlinked on disk so clean unloads skip redundant Unlink I/O.
    known_absent_path: Option<std::path::PathBuf>,
    /// Superseded background ledger jobs kept until finished & joined (never detached).
    retired_ledger_jobs: Vec<LedgerJob>,
    /// Where the bounded recent-create lookup goes on from.
    early_from: usize,
    find_from: usize,
    lifecycle: Lifecycle,
    streaming: StreamCounters,
    /// Shown at the last look, and wanted but held back for the table's reserve.
    shown: usize,
    waiting_rows: usize,
    loading_models: usize,
    tracker_room_now: Option<usize>,
    /// Creates held back for the title's side-record pool.
    pool_gate: PoolGate,
    waiting_world_cap: usize,
    release_mode: Option<bool>,
    identity_rejects: u64,
    /// Released objects farther than [`EVICT_NEVER_WITHIN`] at the last look.
    far_released: usize,
    /// The one-second window of [`EVICT_A_SECOND`]: when it began and how many were freed in it.
    evict_window: Option<(Instant, usize)>,
}

fn cell_of(pos: [f32; 3]) -> (i32, i32) {
    ((pos[0] / CELL).floor() as i32, (pos[1] / CELL).floor() as i32)
}

fn rebuild_live(p: &mut Placer) {
    p.live.clear();
    for (i, e) in p.entries.iter().enumerate() {
        if in_play(e.state) {
            p.live.push(i);
        }
    }
    p.live_dirty = false;
}

/// The grid, live list, client-prop index and server index made again from the entries.
fn index(p: &mut Placer) {
    p.rank_at = None;
    p.grid.clear();
    p.reach = 0.0;
    p.live.clear();
    p.client_prop_idx.clear();
    p.server_idx.clear();
    p.lods.clear();
    p.by_pos.clear();
    for (i, e) in p.entries.iter().enumerate() {
        if e.lod_of.is_some() {
            p.lods.push(i);
        } else {
            p.grid.entry(cell_of(e.spec.pos)).or_default().push(i as u32);
            p.reach = p.reach.max(e.spec.distance + KEEP_BEYOND);
        }
        if in_play(e.state) {
            p.live.push(i);
        }
        if e.is_client_prop() {
            p.client_prop_idx.push(i);
        } else if e.is_server_prop() {
            p.server_idx.push(i);
        }
    }
    p.lod_cycles.clear();
    if !p.lods.is_empty() {
        for (i, e) in p.entries.iter().enumerate() {
            if e.is_map_file() { p.by_pos.entry(e.spec.pos.map(f32::to_bits)).or_default().push(i as u32); }
        }
        p.lod_cycles = lod_cycles(p);
        layers(p);
    }
    let mut keys: Vec<_> = p.entries.iter().map(|e| e.spec.model).collect();
    keys.sort_unstable();
    keys.dedup();
    if keys.as_slice() != p.model_keys.as_ref() { p.model_keys = keys.into(); }
    p.grid_dirty = false;
    p.live_dirty = false;
    p.client_prop_dirty = false;
    p.server_dirty = false;
}

fn in_play(s: State) -> bool {
    !matches!(s, State::Away | State::Lost | State::Refused)
}

/// The entries a look goes through: those in play and those in the cells within reach of `me`,
/// in order, once each.
fn near(p: &Placer, me: Vector3) -> Vec<usize> {
    let mut out = p.live.clone();
    out.extend(p.lods.iter().copied().filter(|&i| in_reach(dist(p.entries[i].spec.pos, me), p.entries[i].seen_from(), true)));
    let r = (p.reach / CELL).ceil() as i32 + 1;
    let (cx, cy) = cell_of([me.x, me.y, 0.0]);
    for x in cx - r..=cx + r {
        for y in cy - r..=cy + r {
            if let Some(list) = p.grid.get(&(x, y)) {
                out.extend(list.iter().map(|&i| i as usize));
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

static PLACER: Mutex<Option<Placer>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Placer) -> R) -> R {
    let mut p = PLACER.lock().unwrap_or_else(|e| e.into_inner());
    f(p.get_or_insert_with(Placer::default))
}

/// Reads one map file: its objects and hides. `None` for a file that breaks
/// the server's rules.
pub(crate) fn parse(text: &str) -> Option<(Vec<Spec>, Vec<HideSpec>)> {
    parse_far(text).map(|(objects, hides)| (objects.into_iter().map(|(s, _)| s).collect(), hides))
}

/// [`parse`], with each object's `lod_of` (a far placement: `lod_distance` in place of
/// `distance`, `"solid": false`, 1 to [`sixm_script::content::LOD_OF_MOST`] positions).
#[allow(clippy::type_complexity)]
fn parse_far(text: &str) -> Option<(Vec<(Spec, Option<Box<[[f32; 3]]>>)>, Vec<HideSpec>)> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    if v.get("version")?.as_u64()? != 1 {
        return None;
    }
    let num = |v: &serde_json::Value| v.as_f64().filter(|x| x.is_finite());
    let three = |v: Option<&serde_json::Value>, max: f64| -> Option<[f32; 3]> {
        let a = v?.as_array()?;
        if a.len() != 3 {
            return None;
        }
        let mut out = [0.0; 3];
        for (o, x) in out.iter_mut().zip(a) {
            let x = num(x).filter(|x| x.abs() <= max)?;
            *o = x as f32;
        }
        Some(out)
    };
    let none = Vec::new();
    let list = |key: &str| match v.get(key) {
        Some(o) => o.as_array(),
        None => Some(&none),
    };
    let model = |o: &serde_json::Value| {
        let m = o.get("model")?.as_str()?.strip_prefix("0x").filter(|s| s.len() == 16)?;
        u64::from_str_radix(m, 16).ok().filter(|&m| m != 0)
    };
    let objects = list("objects")?;
    let mut out = Vec::new();
    for o in objects {
        let model = model(o)?;
        // An optional key given as null is as one left out, as the server takes it.
        let given = |k: &str| o.get(k).filter(|v| !v.is_null());
        let (distance, most, lod_of) = match (given("distance"), given("lod_distance"), given("lod_of")) {
            (Some(d), None, None) => (d, sixm_script::content::DISTANCE_MOST, None),
            (None, Some(d), Some(of)) => {
                let of = of.as_array().filter(|a| (1..=sixm_script::content::LOD_OF_MOST).contains(&a.len()))?;
                let mut of: Vec<[f32; 3]> = of.iter().map(|q| three(Some(q), 100_000.0)).collect::<Option<_>>()?;
                // A position named twice is one placement: looked at once.
                of.sort_by(|a, b| a.map(f32::to_bits).cmp(&b.map(f32::to_bits)));
                of.dedup_by(|a, b| a.map(f32::to_bits) == b.map(f32::to_bits));
                (d, sixm_script::content::LOD_DISTANCE_MOST, Some(of.into_boxed_slice()))
            }
            _ => return None,
        };
        let distance = num(distance).filter(|d| (1.0..=most).contains(d))? as f32;
        let solid = o.get("solid")?.as_bool()?;
        if solid && lod_of.is_some() { return None; }
        out.push((Spec {
            model,
            pos: three(o.get("pos"), 100_000.0)?,
            rotation: three(o.get("rotation"), 360.0)?,
            solid,
            frozen: o.get("frozen")?.as_bool()?,
            distance,
        }, lod_of));
    }
    let mut hides = Vec::new();
    for h in list("hide")? {
        hides.push(HideSpec {
            entity: false,
            model: model(h)?,
            pos: three(h.get("pos"), 100_000.0)?,
            radius: num(h.get("radius")?).filter(|r| (0.1..=25.0).contains(r))? as f32,
        });
    }
    Some((out, hides))
}

/// A resource's map files read, on any thread ([`load`] takes them up).
#[derive(Default)]
pub(crate) struct MapFiles {
    specs: Vec<(Spec, Option<Box<[[f32; 3]]>>)>,
    hides: Vec<HideSpec>,
    /// Files this game doesn't take.
    refused: Vec<String>,
}

/// Reads map files (the declared ones, path to text).
pub(crate) fn read_files<'a>(files: impl IntoIterator<Item = (&'a String, &'a String)>) -> MapFiles {
    let mut out = MapFiles::default();
    for (path, text) in files {
        match parse_far(text) {
            Some((mut s, h)) => {
                // Keep parsing and validation independent of local display settings.
                for (spec, of) in &mut s {
                    if of.is_some() { spec.distance = crate::area_reach::far_distance(spec.distance); }
                }
                out.specs.extend(s);
                out.hides.extend(h);
            }
            None => out.refused.push(path.clone()),
        }
    }
    out
}

/// The map files of a resource that starts ([`read_files`]): its objects from now on, in
/// place of any it had.
pub(crate) fn load(m: &Mod, owner: &str, files: MapFiles) {
    let MapFiles { specs, hides, refused } = files;
    for path in refused {
        m.log(&format!("map objects: [{owner}] {path} is not a map file this game takes"));
    }
    with(|p| load_into(m, p, owner, specs, hides));
}

type Placements = Vec<(Spec, Option<Box<[[f32; 3]]>>)>;

fn load_into(m: &Mod, p: &mut Placer, owner: &str, specs: Placements, hides: Vec<HideSpec>) {
    // A restart: the old objects go over the next looks, the new come in.
    // Its script hides stay: the stop before the start already retired
    // the old copy's, and those its scripts just set are this copy's.
    retire_files(p, owner);
    p.generations += 1;
    let generation = p.generations;
    if !hides.is_empty() {
        m.log(&format!("map objects: [{owner}] {} hides", hides.len()));
    }
    p.hides.extend(hides.into_iter().map(|spec| Hide {
        key: None,
        script_key: None,
        owner: owner.to_owned(),
        generation,
        spec,
        made: None,
    }));
    if !specs.is_empty() {
        m.log(&format!("map objects: [{owner}] {} objects", specs.len()));
    }
    let far = specs.iter().filter(|(_, of)| of.is_some()).count();
    p.entries.extend(specs.into_iter().map(|(spec, lod_of)| Entry { lod_of, ..Entry::new(owner.to_owned(), Origin::MapFile { generation }, spec) }));
    crate::area_reach::set_far(owner, far != 0);
    p.grid_dirty = true;
}

/// Whether what `owner` brought with `generation` is on its way out.
fn leaves(leaving: &[(String, u64)], owner: &str, generation: u64) -> bool {
    leaving.iter().any(|(o, g)| o == owner && *g == generation)
}

/// Every generation of `owner`'s map-file entries and hides now: what a stop or
/// a restart retires, and nothing that comes after (leaves server props alone).
fn retire(p: &mut Placer, owner: &str) {
    retire_some(p, owner, true);
}

/// As [`retire`], but only what `owner`'s map files brought: its script hides
/// (`props.world_hide`) stay.
fn retire_files(p: &mut Placer, owner: &str) {
    retire_some(p, owner, false);
}

fn retire_some(p: &mut Placer, owner: &str, script_hides: bool) {
    let mut gens: Vec<u64> = p
        .entries
        .iter()
        .filter(|e| e.owner == owner)
        .filter_map(Entry::map_generation)
        .chain(
            p.hides
                .iter()
                .filter(|h| h.owner == owner && h.script_key.is_none() && (script_hides || h.key.is_none()))
                .map(|h| h.generation),
        )
        .collect();
    gens.sort_unstable();
    gens.dedup();
    for g in gens {
        if !p.leaving.iter().any(|(o, x)| o == owner && *x == g) {
            p.leaving.push((owner.to_owned(), g));
        }
    }
}

fn change_hide(p: &mut Placer, owner: &str, key: u32, spec: Option<HideSpec>) -> bool {
    let old = p.hides.iter().position(|h| h.owner == owner && h.key == Some(key) && !leaves(&p.leaving, owner, h.generation));
    if let Some(i) = old {
        if Some(p.hides[i].spec) == spec {
            return true;
        }
    }
    if spec.is_some() && old.is_none() && p.hides.iter().filter(|h| is_active_hide(h, &p.leaving)).count() >= HIDES_MAX {
        return false;
    }
    if let Some(i) = old {
        if p.hides[i].made.is_some() {
            p.hides[i].key = Some(0);
        } else {
            p.hides.swap_remove(i);
        }
    }
    if let Some(spec) = spec {
        p.generations += 1;
        p.hides.push(Hide { key: Some(key), script_key: None, owner: owner.to_owned(), generation: p.generations, spec, made: None });
    }
    true
}

pub(crate) fn script_hide(owner: &str, key: u32, spec: Option<HideSpec>) -> bool {
    with(|p| change_hide(p, owner, key, spec))
}

pub(crate) fn remember_scenery(m: &Mod, g: Guid, model: u64, pos: [f32; 3]) -> bool {
    with(|p| remember_scenery_in(m, p, g, model, pos))
}

fn remember_scenery_in(m: &Mod, p: &mut Placer, g: Guid, model: u64, pos: [f32; 3]) -> bool {
    if !scenery::eligible(m, g, model, pos) || ours(p).contains(&g) {
        return false;
    }
    p.scenery.remember(g, model, pos);
    true
}

pub(crate) fn clear_script_hides(owner: &str) {
    with(|p| {
        p.hides.retain_mut(|h| {
            if h.owner == owner && h.key.is_some() {
                h.key = Some(0);
                return h.made.is_some();
            }
            true
        });
    });
}

/// A resource stops or fails to start: its objects go at the next look.
pub fn release(owner: &str) {
    with(|p| {
        p.visual_offsets.retain(|_, v| v.owner != owner);
        retire(p, owner);
        let now = clock::now();
        p.drop_scripted(|e| e.owner == owner, now);
        p.release_script(owner, now);
    });
}

/// The player leaves the server: every object goes and every hide is taken
/// back, now. Requests still open are given up: their models released, and an
/// object that turns up for one later is deleted (late spawns and unconfirmed
/// cleanups outlive this so subsequent ticks confirm or retry them).
pub fn clear(m: &Mod) {
    crate::area_reach::clear_far();
    let now = clock::now();
    let mut q = with(|p| {
        p.scenery.restore_unused(m, &[]);
        let mut q = take_all_for_cleanup(p, now);
        p.visual_offsets.clear();
        p.late = std::mem::take(&mut q.late);
        q
    });
    q.deletes.retain_mut(|pd| pd.expected.is_some() || !step_delete(m, pd, now));
    q.unhides.retain_mut(|uh| !step_unhide(m, uh, now));
    q.unloads.retain_mut(|ul| !step_unload(m, ul, now));
    if !q.deletes.is_empty() || !q.unhides.is_empty() || !q.unloads.is_empty() {
        with(|p| {
            let mut seen: std::collections::HashSet<_> = p.pending_deletes.iter().map(|d| d.guid).collect();
            p.pending_deletes.extend(q.deletes.into_iter().filter(|pd| seen.insert(pd.guid)));
            for uh in q.unhides {
                if !adopt_active_hide(&mut p.hides, &p.leaving, uh.spec, now) {
                    push_pending_unhide(&mut p.pending_unhides, uh);
                }
            }
            for ul in q.unloads {
                if !model_in_use(p, ul.model, None) {
                    push_pending_unload(&mut p.pending_unloads, ul);
                }
            }
            p.survivors_rev = p.survivors_rev.wrapping_add(1);
        });
    }
}

/// The game's call takes the hide's sphere as (place, radius) and a last flag
/// that is read as "apply now" when 0 (title+0x3C06B50, 0x3C35A10).
fn hide(m: &Mod, h: &HideSpec) -> bool {
    m.call(n::CREATE_MODEL_HIDE_EXCLUDING_SCRIPT_OBJECTS, &Args::new().vector(v3(h.pos)).float(h.radius).u64(h.model).int(0))
        .is_some()
}

fn unhide(m: &Mod, h: &HideSpec) -> bool {
    if h.entity { return true; }
    m.call(n::REMOVE_MODEL_HIDE, &Args::new().vector(v3(h.pos)).float(h.radius).u64(h.model).int(0))
        .is_some()
}

/// Which entries to ask for now: the nearest of those wanted, as many as
/// there is room for and at most `budget`. `wanted` is (index, distance).
#[cfg(test)]
fn pick(mut wanted: Vec<(usize, f32)>, room: usize, budget: usize) -> Vec<usize> {
    wanted.sort_unstable_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    wanted.into_iter().take(room.min(budget)).map(|(i, _)| i).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TrackerCount {
    pub(crate) used: usize,
    pub(crate) size: usize,
    pub(crate) free_empty: bool,
}

#[cfg(test)]
thread_local! {
    static TEST_TRACKER: std::cell::Cell<Option<TrackerCount>> = const { std::cell::Cell::new(None) };
}

fn tracker_count() -> Option<TrackerCount> {
    #[cfg(test)]
    if let Some(t) = TEST_TRACKER.get() { return Some(t); }
    #[cfg(windows)]
    { crate::own_models::script_tracker::count() }
    #[cfg(not(windows))]
    { None }
}

/// Room kept free in the title's side-record pool ([`crate::own_models::side_records`]) besides
/// three quarters of it: a burst's worth for the rest of the game.
const POOL_MARGIN: u32 = 16;
/// The gate's `pool` log line comes at most this often.
const POOL_LOG_EVERY: Duration = Duration::from_secs(2);

/// Creates the side-record pool has room for, at `used` of `cap` (`None`: unreadable), with
/// `in_flight` creates sent whose records may not show in `used` yet: `used + in_flight + 16`
/// stays under three quarters of the cap. Every object made for a script is registered with the
/// script-entity tracker (title 0xCB5900), which gives it one record that it keeps until the
/// title destroys it; when the pool has none left the title stops on its `int3`
/// (title+0xD3BBEF). Unreadable, or a cap of 0: no limit, as before the gate.
fn pool_room(sample: Option<(u32, u32)>, in_flight: usize) -> usize {
    match sample {
        Some((used, cap)) if cap != 0 => {
            let taken = (u64::from(used) + u64::from(POOL_MARGIN)).saturating_add(in_flight as u64);
            usize::try_from((u64::from(cap) * 3 / 4).saturating_sub(taken)).unwrap_or(usize::MAX)
        }
        _ => usize::MAX,
    }
}

/// One look at the title's side-record pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PoolReading {
    /// Not the title build whose pool this knows (its code doesn't match), no title, Linux, PS5.
    NotThisTitle,
    /// This build (its code matched), but the pool couldn't be read or looked wrong just now.
    Unreadable,
    /// (used, capacity).
    Counts(u32, u32),
}

/// The pool's capacity once read in this process. The pool lives as long as the title, so this
/// outlives placer clears (a disconnect and rejoin keeps it).
#[cfg(not(test))]
static POOL_CAP: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
#[cfg(test)]
thread_local! {
    static POOL_CAP: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn known_pool_cap() -> Option<u32> {
    #[cfg(not(test))]
    let cap = POOL_CAP.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(test)]
    let cap = POOL_CAP.get();
    (cap != 0).then_some(cap)
}

fn remember_pool_cap(cap: u32) {
    #[cfg(not(test))]
    POOL_CAP.store(cap, std::sync::atomic::Ordering::Relaxed);
    #[cfg(test)]
    POOL_CAP.set(cap);
}

/// What the gate goes by. Counts: themselves. This build but unreadable: full (fail closed, even
/// before the first good reading). Not this title: full when the pool was read before in this
/// process (it can't have stopped being this build), else `None`, no limit, as before the gate.
fn gate_sample(known_cap: Option<u32>, reading: PoolReading) -> Option<(u32, u32)> {
    match reading {
        PoolReading::Counts(used, cap) => Some((used, cap)),
        PoolReading::Unreadable => {
            let cap = known_cap.unwrap_or(1);
            Some((cap, cap))
        }
        PoolReading::NotThisTitle => known_cap.map(|cap| (cap, cap)),
    }
}

/// 0 under half full, 1 from half, 2 from three quarters: a change is logged.
fn pool_band(sample: Option<(u32, u32)>) -> u8 {
    match sample {
        Some((used, cap)) if cap != 0 => {
            let (used, cap) = (u64::from(used), u64::from(cap));
            u8::from(used * 2 >= cap) + u8::from(used * 4 >= cap * 3)
        }
        _ => 0,
    }
}

#[cfg(test)]
thread_local! {
    static TEST_RECORDS: std::cell::Cell<Option<PoolReading>> = const { std::cell::Cell::new(None) };
}

/// A look at the title's side-record pool.
fn side_records() -> PoolReading {
    #[cfg(test)]
    if let Some(r) = TEST_RECORDS.get() { return r; }
    #[cfg(windows)]
    { crate::own_models::side_records::reading() }
    #[cfg(not(windows))]
    { PoolReading::NotThisTitle }
}

/// Holds object creates back while the title's side-record pool is near full (a burst of map
/// creates filled it and stopped the game, live 2026-12-20: 307 -> 1850 in ~6 s with no model
/// request out). An object already made is never touched; a held one stays loading (wanted, not
/// refused, no time-out running) and is asked for again on a later frame, nearest first.
#[derive(Default)]
struct PoolGate {
    /// The last counts read from the pool, for the status line and the log.
    seen: Option<(u32, u32)>,
    /// Looks that paused creates because the pool couldn't be counted, all told.
    unreadable: u64,
    /// Creates held back, all told; and what the last `pool` line said.
    held: u64,
    logged_held: u64,
    logged_band: u8,
    logged_at: Option<Instant>,
}

impl PoolGate {
    /// The pool as the gate should see it ([`gate_sample`]): creates pause until a good reading
    /// shows room whenever this build's pool can't be counted.
    fn read(&mut self) -> Option<(u32, u32)> {
        let reading = side_records();
        match reading {
            PoolReading::Counts(used, cap) => {
                remember_pool_cap(cap);
                self.seen = Some((used, cap));
            }
            _ => self.seen = None,
        }
        let gate = gate_sample(known_pool_cap(), reading);
        if gate.is_some() && self.seen.is_none() {
            self.unreadable = self.unreadable.saturating_add(1);
        }
        gate
    }

    fn held(&mut self) {
        self.held = self.held.saturating_add(1);
    }

    fn log_due(&self, now: Instant) -> bool {
        (self.held != self.logged_held || pool_band(self.seen) != self.logged_band)
            && self.logged_at.is_none_or(|at| now.saturating_duration_since(at) >= POOL_LOG_EVERY)
    }

    /// A `pool` line when creates were held since the last one or the pool crossed half or three
    /// quarters, at most every [`POOL_LOG_EVERY`]: seen without a costs command.
    /// `counts`: live map objects and creates in flight, asked only when a line is due.
    fn log(&mut self, m: &Mod, now: Instant, counts: impl FnOnce() -> (usize, usize)) {
        if !self.log_due(now) { return; }
        let band = pool_band(self.seen);
        let used = self.seen.map_or_else(
            || if known_pool_cap().is_some() || self.unreadable != 0 { "unreadable".to_owned() } else { "unknown".to_owned() },
            |(used, cap)| format!("{used}/{cap}"));
        let (live, in_flight) = counts();
        m.log(&format!("map objects: pool used={used} creates-held={} (+{}) live-objects={live} creates-in-flight={in_flight} unreadable={}",
            self.held, self.held - self.logged_held, self.unreadable));
        self.logged_held = self.held;
        self.logged_band = band;
        self.logged_at = Some(now);
    }
}

fn tracker_room(t: TrackerCount) -> usize {
    if t.free_empty { return 0; }
    tracker_usable(t).saturating_sub(t.used)
}

/// The rows this may use at the most, with what everything else holds.
fn tracker_usable(t: TrackerCount) -> usize {
    t.size.saturating_sub(t.size.div_ceil(4).max(64))
}

fn released_admission(sample: Option<TrackerCount>, occupied: usize, pending: usize) -> usize {
    sample.map_or(0, tracker_room).saturating_sub(pending)
        .min(RELEASED_MAX.saturating_sub(occupied.saturating_add(pending)))
}

/// Why a far released object wasn't moved to a waiting entry, for the `recycle-miss=` counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Miss {
    /// No waiting entry of its model (and solidity).
    NoModelMatch,
    /// The nearest waiting one of its model isn't [`EVICT_MARGIN`] nearer.
    NotNearer,
    /// The look's or the second's budget, or the look's identity probes, ran out first.
    Budget,
    /// No script-entity row for the regrab.
    Rows,
    /// The regrabs' pool ceiling ([`regrab_room`]).
    Pool,
    /// Already gone from the game (or another entity now): its stale entry went back to wanted.
    Gone,
}

const MISSES: [(Miss, &str); 6] = [(Miss::NoModelMatch, "no-model-match"), (Miss::NotNearer, "not-nearer"),
    (Miss::Budget, "budget"), (Miss::Rows, "rows"), (Miss::Pool, "pool"), (Miss::Gone, "gone")];

impl StreamSample {
    fn missed(&mut self, why: Miss, n: usize) {
        let k = why as usize;
        self.recycle_miss[k] = self.recycle_miss[k].saturating_add(u32::try_from(n).unwrap_or(u32::MAX));
    }

    fn miss_status(&self) -> String {
        MISSES.iter().map(|&(why, name)| format!("{name}:{}", self.recycle_miss[why as usize])).collect::<Vec<_>>().join(",")
    }
}

/// Far released objects, farthest first; within [`EVICT_TIE`] the one behind the player's travel
/// direction first. `released` is (entry, distance, behind); nothing within
/// [`EVICT_NEVER_WITHIN`] is kept.
fn order_released(released: &mut Vec<(usize, f32, bool)>) {
    released.retain(|&(_, d, _)| d.is_finite() && d > EVICT_NEVER_WITHIN);
    let band = |d: f32| (d / EVICT_TIE).floor() as i64;
    released.sort_unstable_by(|a, b| band(b.1).cmp(&band(a.1)).then(b.2.cmp(&a.2))
        .then(b.1.total_cmp(&a.1)).then(a.0.cmp(&b.0)));
}

/// Which released objects to free for nearer waiting ones: at most `limit`, farthest first
/// ([`order_released`]). The farthest released object pairs with the nearest waiting one, and so
/// on, while the waiting one is at least [`EVICT_MARGIN`] nearer.
#[cfg(test)]
fn pick_evictions(mut released: Vec<(usize, f32, bool)>, mut waiting: Vec<f32>, limit: usize) -> Vec<(usize, f32)> {
    order_released(&mut released);
    waiting.retain(|d| d.is_finite());
    waiting.sort_unstable_by(f32::total_cmp);
    released.into_iter().zip(waiting)
        .take_while(|&((_, far, _), near)| far - near >= EVICT_MARGIN)
        .take(limit)
        .map(|((i, d, _), _)| (i, d))
        .collect()
}

/// Regrabs (a released object taken back to move or delete) in flight at once.
const REGRAB_IN_FLIGHT: usize = 16;

/// Regrabs the side-record pool has room for, at `used` of `cap`, with `in_flight` regrabs not
/// yet released again or deleted: while `used + in_flight + 16` stays under nine tenths of the
/// cap, and at most [`REGRAB_IN_FLIGHT`] at once. Above the creates' three quarters
/// ([`pool_room`]): a regrab holds its record only until the object is released again or
/// deleted, so it gives room back. Unreadable: as [`pool_room`] (shut once the cap is known).
fn regrab_room(records: Option<(u32, u32)>, in_flight: usize) -> usize {
    let left = REGRAB_IN_FLIGHT.saturating_sub(in_flight);
    match records {
        Some((used, cap)) if cap != 0 => {
            let taken = (u64::from(used) + u64::from(POOL_MARGIN)).saturating_add(in_flight as u64);
            usize::try_from((u64::from(cap) * 9 / 10).saturating_sub(taken)).unwrap_or(usize::MAX).min(left)
        }
        _ => left,
    }
}

/// What became of one recycle.
#[derive(Debug, PartialEq, Eq)]
enum Recycle {
    /// Moved and released again: no row or record held.
    Released,
    /// Moved, still ours (a write or the release to retry on later looks): holds a row.
    Held,
    /// The old object was gone or not ours: its entry went back to wanted, nothing moved.
    Gone,
    /// Couldn't tell or couldn't regrab it: left as it was.
    Left,
}

/// Moves released object `i`'s object to waiting entry `j` (same model) instead of deleting it
/// and making a new one: identity check, regrab, settle at `j`'s place as placement does, release
/// again. `i` goes back to wanted (`Away`); `j` takes the object and its identity receipt. A
/// loading `j` had asked the game for its model: that request is let go as `take_found` does.
fn recycle(m: &Mod, p: &mut Placer, look: &[usize], i: usize, j: usize, now: Instant, me: Vector3) -> Recycle {
    let (old, old_pos, spec) = (p.entries[i].spec, stands_at(&p.visual_offsets, &p.entries[i]), p.entries[j].spec);
    let Some(guid) = p.entries[i].state.guid() else { return Recycle::Left };
    match release_identity(m, guid, old.model, old_pos) {
        Identity::Match => {}
        Identity::Gone => { p.lose_object(i); return Recycle::Gone; }
        Identity::Other => {
            p.identity_rejects = p.identity_rejects.saturating_add(1);
            p.lose_object(i);
            return Recycle::Gone;
        }
        Identity::Unknown => return Recycle::Left,
    }
    match belongs(m, guid) {
        Some(true) => {}
        None => return Recycle::Left,
        Some(false) => {
            match m.call(n::IS_ENTITY_A_MISSION_ENTITY, &Args::new().guid(guid)).map(|r| r.bool()) {
                Some(false) => {}
                Some(true) => {
                    // Another script's now: never ours to move.
                    p.identity_rejects = p.identity_rejects.saturating_add(1);
                    p.lose_object(i);
                    return Recycle::Gone;
                }
                None => return Recycle::Left,
            }
            // The mission call may take a script row even when the read after it fails: the
            // regrab counts as in flight from before the call, and the entry is marked as maybe
            // holding a row (the per-look check releases it again or proves it free).
            let e = &mut p.entries[i];
            let State::Released { leaving, .. } = e.state else { return Recycle::Left };
            e.state = State::Released { guid, leaving, row_free: false };
            e.regrab_held = true;
            apply_mission(m, guid);
            match belongs(m, guid) {
                Some(true) => {}
                Some(false) => {
                    // Proof it wasn't taken: nothing held.
                    let e = &mut p.entries[i];
                    e.state = State::Released { guid, leaving, row_free: true };
                    e.regrab_held = false;
                    return Recycle::Left;
                }
                None => return Recycle::Left,
            }
        }
    }
    let solid_state = p.entries[i].solid_state;
    let was_loading = matches!(p.entries[j].state, State::Loading(_));
    p.lose_object(i);
    let drawn = p.is_drawn(j);
    p.streaming.acquired(Some(dist(spec.pos, me)), spec.distance, drawn);
    let (frozen, solid, dirty) = p.streaming.current.stages.time(PlacementStage::Settle, || settle(m, guid, &spec));
    let e = &mut p.entries[j];
    e.state = State::Shown { guid, frozen, solid };
    e.regrab_held = true;
    e.solid_state = solid_state;
    e.prepare_after = None;
    e.dirty = dirty;
    if dirty.any() {
        e.dirty_failures = 1;
        e.dirty_retry_at = Some(now + move_retry_delay(1));
        p.pending_moves = true;
    } else {
        e.dirty_retry_at = None;
        e.dirty_failures = 0;
        release_settled(m, e, guid, &mut p.streaming.current.stages);
    }
    // Loading had asked for the model: release it unless another entry still waits on it.
    if was_loading { maybe_unload_model(m, p, look, spec.model, j, now); }
    match p.entries[j].state {
        State::Released { row_free: true, .. } => { p.entries[j].regrab_held = false; Recycle::Released }
        _ => Recycle::Held,
    }
}

/// Whether waiting entry `e` (`d` m away) may take a moved object: the create queue's checks
/// (not leaving, not deferred, in reach, its model key not pending) and frozen, as every
/// released object is.
fn recycle_target(e: &Entry, leaving: &[(String, u64)], owners: &[String], d: f32) -> bool {
    #[cfg(windows)]
    if key_pending(&e.owner, e.spec.model) { return false; }
    e.spec.frozen && !e.map_leaving(leaving) && !deferred(e, owners) && in_reach(d, e.spec.distance, false)
}

/// Identity probes of far released objects in one look: a stale one (gone from the game) costs a
/// probe and frees nothing but its entry.
const EVICT_PROBES: usize = 96;

/// Far released objects make room for nearer waiting ones while a gate holds them: the released
/// cap (`cap`: [`RELEASED_MAX`]) or the side-record pool's create line ([`pool_room`]).
/// Farthest first ([`order_released`]), each is checked to be still there and ours, then:
/// - moved ([`recycle`]) to the nearest waiting entry of the same model (and solidity) at least
///   [`EVICT_MARGIN`] nearer: no create, no delete, so it needs no room under the cap and the pool
///   and the tracker stay level;
/// - else, while the cap or the pool still holds entries, sent back to wanted (`Away`) and to the
///   exact delete (regrab, identity check, confirmed delete), if a waiting one is [`EVICT_MARGIN`]
///   nearer; its room comes back once the delete is confirmed.
///
/// One gone from the game already (the game removes released objects, and our per-look check
/// only gets to a few) just goes back to wanted. Bounded per look ([`EVICT_A_LOOK`],
/// [`EVICT_PROBES`]) and per second, by the script-entity rows a regrab takes and the regrabs'
/// pool ceiling ([`regrab_room`]). Release mode only.
#[allow(clippy::too_many_arguments)]
fn evict_far_released(
    m: &Mod, p: &mut Placer, look: &[usize], me: Vector3, heading: Option<[f32; 2]>, now: Instant,
    sample: Option<TrackerCount>, records: Option<(u32, u32)>, cap: usize, owners: &[String],
) -> usize {
    let mut released = Vec::new();
    // Every waiting entry, not only this look's front (loading ones too), under the same
    // admission checks as the create queue.
    let mut targets: Vec<(usize, f32)> = p.due.iter().map(|&j| (j, dist(p.entries[j].spec.pos, me)))
        .filter(|&(j, d)| recycle_target(&p.entries[j], &p.leaving, owners, d)).collect();
    let (mut occupied, mut asked, mut held_moves) = (0usize, 0usize, 0usize);
    for &i in look {
        let e = &mut p.entries[i];
        // A moved object counts as a regrab in flight until it is confirmed released.
        if e.regrab_held {
            match e.state {
                State::Shown { .. } | State::Released { row_free: false, .. } => held_moves += 1,
                _ => e.regrab_held = false,
            }
        }
        let e = &p.entries[i];
        match e.state {
            State::Released { .. } => {
                occupied += 1;
                let d = dist(e.spec.pos, me);
                let behind = heading.is_some_and(|h| (e.spec.pos[0] - me.x) * h[0] + (e.spec.pos[1] - me.y) * h[1] <= 0.0);
                if !e.map_leaving(&p.leaving) && !e.dirty.any() { released.push((i, d, behind)); }
            }
            State::Shown { .. } => occupied += 1,
            State::Asked(_) => asked += 1,
            State::Loading(_) => {
                let d = dist(e.spec.pos, me);
                if recycle_target(e, &p.leaving, owners, d) { targets.push((i, d)); }
            }
            _ => {}
        }
    }
    p.far_released = released.iter().filter(|r| r.1 > EVICT_NEVER_WITHIN).count();
    if p.release_mode != Some(true) || released.is_empty() || targets.is_empty() { return 0; }
    targets.sort_unstable_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    // Room already on its way: released objects being taken back to delete.
    let coming = p.pending_deletes.iter().filter(|d| d.expected.is_some()).count();
    // Regrabs not yet confirmed released or deleted: deletes of released or moved objects, and
    // moved objects not released again. Kept across looks until confirmed.
    let mut regrabs = p.pending_deletes.iter().filter(|d| d.expected.is_some() || d.holds_regrab).count()
        .saturating_add(held_moves);
    let pending = asked.saturating_add(p.late.len());
    let world_room = cap.saturating_sub(occupied + p.pending_deletes.len() + pending);
    // Waiting entries a gate holds: all of them while the pool's create line is shut, else those
    // beyond the room under the cap.
    let pool_shut = pool_room(records, pending) == 0;
    let held = if pool_shut { targets.len() } else { targets.len().saturating_sub(world_room) };
    // Deletes free room under the cap and a record in the pool: only while one of them holds.
    let mut deletes = held.saturating_sub(coming);
    // Every regrab takes a script-entity row until it is released again or deleted.
    let mut rows = sample.map_or(0, tracker_room).saturating_sub(pending + regrabs);
    let (since, spent) = match p.evict_window {
        Some((at, n)) if now.saturating_duration_since(at) < STREAM_SAMPLE => (at, n),
        _ => (now, 0),
    };
    let mut budget = EVICT_A_LOOK.min(EVICT_A_SECOND.saturating_sub(spent)).min(held);
    if held == 0 { return 0; }
    order_released(&mut released);
    // Waiting entries a moved object could serve, nearest first, by (model, solid).
    let mut same: std::collections::HashMap<(u64, bool), std::collections::VecDeque<(usize, f32)>> = Default::default();
    for &(j, d) in &targets {
        let s = p.entries[j].spec;
        same.entry((s.model, s.solid)).or_default().push_back((j, d));
    }
    // The nearest waiting entry not yet served, for the delete's margin.
    let mut served = std::collections::HashSet::new();
    let mut nearest_from = 0;
    let (mut freed, mut probes) = (0, 0);
    let mut stop = None;
    let mut rest = released.iter().peekable();
    while let Some(&&(i, d, _)) = rest.peek() {
        if budget == 0 || probes >= EVICT_PROBES { stop = Some(Miss::Budget); break; }
        if rows == 0 { stop = Some(Miss::Rows); break; }
        if regrab_room(records, regrabs) == 0 { stop = Some(Miss::Pool); break; }
        rest.next();
        let key = (p.entries[i].spec.model, p.entries[i].spec.solid);
        let target = match same.get_mut(&key) {
            Some(q) => {
                while q.front().is_some_and(|t| served.contains(&t.0)) { q.pop_front(); }
                match q.front() {
                    Some(&(_, near)) if d - near >= EVICT_MARGIN => q.pop_front(),
                    Some(_) => { p.streaming.current.missed(Miss::NotNearer, 1); None }
                    None => { p.streaming.current.missed(Miss::NoModelMatch, 1); None }
                }
            }
            None => { p.streaming.current.missed(Miss::NoModelMatch, 1); None }
        };
        if let Some((j, near)) = target {
            probes += 1;
            match recycle(m, p, look, i, j, now, me) {
                Recycle::Released => {}
                Recycle::Held => { rows -= 1; regrabs += 1; }
                Recycle::Gone => {
                    p.streaming.current.missed(Miss::Gone, 1);
                    same.entry(key).or_default().push_front((j, near));
                    continue;
                }
                Recycle::Left => {
                    // A regrab that may have taken a row stays counted until confirmed.
                    if p.entries[i].regrab_held { rows = rows.saturating_sub(1); regrabs += 1; }
                    same.entry(key).or_default().push_front((j, near));
                    continue;
                }
            }
            served.insert(j);
            p.streaming.current.recycled = p.streaming.current.recycled.saturating_add(1);
        } else {
            while nearest_from < targets.len() && served.contains(&targets[nearest_from].0) { nearest_from += 1; }
            let nearer = targets.get(nearest_from).is_some_and(|&(_, near)| d - near >= EVICT_MARGIN);
            if deletes == 0 || !nearer { continue; }
            let e = &p.entries[i];
            let Some(guid) = e.state.guid() else { continue };
            let mut pd = entry_delete(e, guid, now);
            pd.expected = Some(stands_at(&p.visual_offsets, e));
            push_pending_delete(&mut p.pending_deletes, pd);
            p.lose_object(i);
            served.insert(targets[nearest_from].0);
            deletes -= 1;
            rows -= 1;
            regrabs += 1;
            p.streaming.current.evicted = p.streaming.current.evicted.saturating_add(1);
        }
        p.streaming.current.nearest_evicted = Some(p.streaming.current.nearest_evicted.map_or(d, |o| o.min(d)));
        freed += 1;
        budget -= 1;
    }
    if let Some(why) = stop {
        // Far ones left untried, as many as there were waiting entries still held.
        p.streaming.current.missed(why, rest.count().min(held.saturating_sub(freed)));
    }
    if !served.is_empty() { p.due.retain(|j| !served.contains(j)); }
    p.far_released = p.far_released.saturating_sub(freed);
    p.evict_window = Some((since, spent + freed));
    freed
}

fn release_supported(m: &Mod) -> bool {
    // Legacy hosts cannot defer DLL teardown for released-object receipts.
    crate::deferred_unload_supported() && tracker_count().is_some() && [
        n::SET_OBJECT_AS_NO_LONGER_NEEDED, n::SET_ENTITY_AS_MISSION_ENTITY,
        n::IS_ENTITY_A_MISSION_ENTITY, n::DOES_ENTITY_BELONG_TO_THIS_SCRIPT,
        n::DOES_ENTITY_EXIST, n::GET_ENTITY_TYPE, n::GET_ENTITY_MODEL, n::GET_ENTITY_COORDS,
    ].into_iter().all(|native| m.native_exists(native))
}

fn row_counts(p: &Placer) -> (usize, usize, usize) {
    let mut released = 0;
    let mut shown = 0;
    let mut inflight = p.late.len();
    for e in p.entries.iter().filter(|e| e.state != State::Away) {
        match e.state {
            State::Released { row_free: true, .. } => released += 1,
            State::Released { row_free: false, .. } | State::Shown { .. } => shown += 1,
            State::Asked(_) => inflight += 1,
            _ => {}
        }
    }
    for pd in &p.pending_deletes {
        if pd.expected.is_some() && !pd.regrabbed { released += 1; } else { inflight += 1; }
    }
    (released, shown, inflight)
}

/// Pending asks might not be present in the shared count yet. Double-counting
/// one that already appeared is conservative. We never credit a requested delete.
fn row_room(sample: Option<TrackerCount>, shown_or_leaving: usize, pending: usize) -> usize {
    let local = shown_or_leaving.saturating_add(pending);
    let headroom = match sample {
        Some(t) => tracker_room(t).saturating_sub(pending),
        None => FALLBACK_MAX.saturating_sub(local),
    };
    headroom.min(SHOWN_MAX.saturating_sub(local))
}

/// The table's use and the placer's counts, for `models status`.
#[cfg(windows)]
pub(crate) fn headroom_status() -> String {
    let tracker = tracker_count().map_or_else(
        || format!("unavailable (fallback {FALLBACK_MAX})"),
        |t| format!("{}/{} (reserve {})", t.used, t.size, t.size.div_ceil(4).max(64)),
    );
    let census = crate::own_models::script_tracker::census_status();
    let stream = streaming_status();
    with(|p| {
        let l = &p.lifecycle;
        let asked = p.entries.iter().filter(|e| matches!(e.state, State::Asked(_))).count();
        format!("; script-entity tracker {tracker}; map objects shown={} waiting for rows={} leaving={} asked={asked} late={}{census}; map lifecycle sent={} uncertain={} found={} height_found={} late_found={} late_expired={} disappeared={} lost={}",
            p.shown, p.waiting_rows, p.pending_deletes.len(), p.late.len(), l.sent, l.uncertain,
            l.found, l.height_found, l.late_found, l.late_expired, l.disappeared, l.lost) + "\n" + &stream
    })
}

/// An acquired handle is a placement proxy, not the first frame rendered by the title.
pub(crate) fn streaming_status() -> String {
    with(|p| {
        p.streaming.rotate(clock::now());
        let last = p.streaming.last;
        let nearest = last.nearest.map_or_else(|| "-".to_owned(), |d| format!("{d:.1} m"));
        let (released, shown, inflight) = row_counts(p);
        let nearest_cull = last.nearest_cull.map_or_else(|| "-".to_owned(), |d| format!("{d:.1} m"));
        let mode = if p.release_mode == Some(true) { "release" } else { "script" };
        format!("map streaming: mode={mode} cap={} world-released={released} script-shown={shown} rows-held={} waiting={} waiting-for-rows={} retiring={} identity-rejects={} | last 1s: acquired={} retired={} nearest-acquire={nearest} acquired-under-150m={} shown-late={}{} undrawn={} culled-near={} nearest-cull={nearest_cull} regrab-deletes={}",
            if p.release_mode == Some(true) { RELEASED_MAX } else { SHOWN_MAX }, shown + inflight,
            p.due.len() + p.loading_models, p.waiting_rows, p.pending_deletes.len(), p.identity_rejects,
            last.acquired, last.retired, last.under_150m, last.behind,
            last.worst_behind.map_or_else(String::new, |(at, of)| format!(" ({at:.0} of {of:.0} m)")), last.undrawn, last.culled_near, last.regrab_deletes)
            + &format!(" evicted={}/s recycled={}/s recycle-miss={} nearest-released-evicted={} far-released={}", last.evicted, last.recycled, last.miss_status(),
                last.nearest_evicted.map_or_else(|| "-".to_owned(), |d| format!("{d:.1} m")), p.far_released)
            + &format!(" | loading={} waiting-for-world-cap={} tracker-room={}", p.loading_models, p.waiting_world_cap,
                p.tracker_room_now.map_or_else(|| "unknown".into(), |n| n.to_string()))
            + &format!(" pool-used={} creates-held={}", p.pool_gate.seen.map_or_else(|| "unknown".to_owned(), |(u, c)| format!("{u}/{c}")),
                p.pool_gate.held)
            + "\n" + &p.streaming.stage_status() + &model_preparation_status(p, last.models_built, last.models_prepared)
    })
}

#[cfg(windows)]
fn model_preparation_status(p: &Placer, built: u64, prepared: u32) -> String {
    let ready = p.model_prep.values().filter(|&&(_, ready)| ready).count();
    let PrepSample { calls, scanned, tried, finished, stream, requested, full, fit, collision, key, cooldown, invalid, budget, expired, retired, yield_place, came, came_ms } =
        p.streaming.last.prep;
    format!("\nmap model prep: cached-ready={ready} pending={} built/s={built} prepared/s={prepared} | last 1s: calls={calls} scanned={scanned} tried={tried} finished={finished} stream={stream} requests={requested} in-flight={} full={full} fit={fit} collision={collision} key={key} cooldown={cooldown} invalid={invalid} budget={budget} expired={expired} retired={retired} yield-place={yield_place} loaded={came} after={}ms window={}",
        p.model_prep.len().saturating_sub(ready), p.warm.len(), came_ms / came.max(1), p.window.most)
}

#[cfg(not(windows))]
fn model_preparation_status(_: &Placer, _: u64, _: u32) -> String { String::new() }

/// Whether an object at `d` metres with this `distance` is wanted (`shown`:
/// it is in the game now, and stays a little farther).
/// Released objects are culled by the game beyond ~223 m (measured live on VODKA 12-20: nearest
/// cull 223-237 m over a whole tour). Shown further out, they are made, culled and made again every
/// second, so in release mode nothing is wanted past [`RELEASED_REACH`] (+ [`KEEP_BEYOND`] = 220 m).
const RELEASED_REACH: f32 = 195.0;

fn keep_inside_cull(p: &mut Placer) {
    let mut any = false;
    for e in p.entries.iter_mut().filter(|e| e.spec.distance > RELEASED_REACH && e.lod_of.is_none()) {
        e.spec.distance = RELEASED_REACH;
        any = true;
    }
    if any || p.reach > RELEASED_REACH + KEEP_BEYOND {
        p.reach = p.reach.min(RELEASED_REACH + KEEP_BEYOND);
    }
}

pub(crate) fn in_reach(d: f32, distance: f32, shown: bool) -> bool {
    d <= distance + if shown { KEEP_BEYOND } else { 0.0 }
}

fn dist(a: [f32; 3], b: Vector3) -> f32 {
    ((a[0] - b.x).powi(2) + (a[1] - b.y).powi(2) + (a[2] - b.z).powi(2)).sqrt()
}

fn v3(a: [f32; 3]) -> Vector3 {
    Vector3::new(a[0], a[1], a[2])
}

/// Slots as title+0x4C129C0 reads them (as `held` makes its objects); the
/// last is the id box's type. Returns whether `CREATE_OBJECT` ran (`Some`).
fn create_object(m: &Mod, s: &Spec) -> bool {
    let args = Args::new().u64(s.model).vector(v3(s.pos)).bool(false).bool(false).bool(false).bool(false).bool(false)
        .int(0).u64(0).u64(world::ID_BOX);
    m.call(n::CREATE_OBJECT, &args).is_some()
}

/// Ensures grown-model boxes and (when `s.solid`) solid collision boxes are prepared
/// before `CREATE_OBJECT`. Returns [`crate::own_models::SolidStatus::RefusedPlacement`]
/// if a keyed model has no verified keyed shape (never falling back to stock placement).
fn prepare_solid_default(m: &Mod, s: &Spec) -> crate::own_models::SolidStatus {
    prepare_model(m, s, false)
}

#[cfg(test)]
thread_local! {
    /// In a test: what [`prepare_model`] answers for (model, solid, install).
    static TEST_PREPARE: std::cell::Cell<Option<fn(u64, bool, bool) -> crate::own_models::SolidStatus>> = const { std::cell::Cell::new(None) };
    /// In a test: whether the game has no key for this model yet.
    static TEST_KEY_PENDING: std::cell::Cell<Option<fn(u64) -> bool>> = const { std::cell::Cell::new(None) };
}

/// Whether the key of `owner`'s own `model` is still to be made: nothing to place yet.
#[cfg(windows)]
fn key_pending(owner: &str, model: u64) -> bool {
    #[cfg(test)]
    if let Some(sim) = TEST_KEY_PENDING.get() { return sim(model); }
    crate::own_models::placement_key_pending(owner, model)
}

fn prepare_model(m: &Mod, s: &Spec, install: bool) -> crate::own_models::SolidStatus {
    #[cfg(test)]
    if let Some(sim) = TEST_PREPARE.get() { return sim(s.model, s.solid, install); }
    // A model its server sent `"solid": false` gets no collision, whatever its rows say.
    let solid = s.solid && crate::own_models::solid(s.model);
    // A grown shape's boxes first: an object keeps the box it was made with.
    let (grown, grown_solid) = crate::own_models::fit_model(m, s.model, solid, install);
    if crate::own_models::is_keyed(s.model) && !grown {
        if !install { m.log(&format!("map objects: {:016x} has no verified keyed shape; placement refused", s.model)); }
        return crate::own_models::SolidStatus::RefusedPlacement;
    }
    if !solid && grown_solid != crate::own_models::SolidStatus::FitPending {
        return crate::own_models::SolidStatus::Ready;
    }
    if grown {
        return grown_solid;
    }
    // A stock model placed solid: collision from its own boxes (placed objects have none).
    crate::low_fps::span("map_objects/model_stock", || crate::own_models::solid_stock(m, s.model, install))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AskOutcome {
    /// `CREATE_OBJECT` ran and the entry transitioned to `State::Asked`.
    Asked,
    /// `CREATE_OBJECT` gave no reply: it may still have made the object, so the entry is
    /// `State::Asked` too and is looked for, never asked for again (lost after [`LOST_AFTER`]).
    Uncertain,
    /// Collision installation is transiently pending: stay in `State::Loading`.
    Pending,
    /// Timed out waiting for collision, or refused unverified keyed model: moved to `State::Wait`.
    TimedOut,
}

/// Grows the model's boxes ([`crate::own_models::fit_model`], through `prepare_solid`) and
/// readies its collision: what the entry's object is made with. Before [`model_height`] is read,
/// as on main: a grown model is taller than its stock part, and its new object comes out raised
/// by part of that height. `Err` when it can't be asked for now.
fn prepare_entry(
    m: &Mod,
    entry: &mut Entry,
    now: Instant,
    load_since: Instant,
    prepare_solid: &mut impl FnMut(&Mod, &Spec) -> crate::own_models::SolidStatus,
) -> Result<SolidState, AskOutcome> {
    let spec = entry.spec;
    let prep = prepare_solid(m, &spec);
    if prep == crate::own_models::SolidStatus::RefusedPlacement {
        entry.solid_state = SolidState::Refused;
        entry.state = State::Wait(now + RETRY_AFTER);
        return Err(AskOutcome::TimedOut);
    }
    use crate::own_models::SolidStatus;
    if prep == SolidStatus::FitPending || (spec.solid && prep == SolidStatus::Pending) {
        entry.solid_state = SolidState::Pending;
        if now.saturating_duration_since(load_since) > LOAD_FOR {
            m.log(&format!("map objects: [{}] {:016x} model preparation not ready in {} s",
                entry.owner, spec.model, LOAD_FOR.as_secs()));
            entry.state = State::Wait(now + RETRY_AFTER);
            return Err(AskOutcome::TimedOut);
        }
        return Err(AskOutcome::Pending);
    }
    let solid_state = if !spec.solid {
        SolidState::NotRequested
    } else if prep == SolidStatus::Ready {
        SolidState::Ready
    } else {
        SolidState::Refused
    };
    Ok(solid_state)
}

/// `CREATE_OBJECT` for a prepared entry, matched afterwards in `height`'s column.
fn dispatch_entry(m: &Mod, entry: &mut Entry, now: Instant, height: f32, solid_state: SolidState) -> AskOutcome {
    // A create is never repeated: one without a reply may have made its object all the same,
    // and a second would leave the first holding a script-entity row for good.
    let dispatched = create_object(m, &entry.spec);
    entry.solid_state = solid_state;
    entry.state = State::Asked(Pending::new(now, height, entry.spec.pos));
    if dispatched { AskOutcome::Asked } else { AskOutcome::Uncertain }
}

fn closest(m: &Mod, model: u64, pos: Vector3, radius: f32) -> Option<Guid> {
    let args = Args::new().vector(pos).float(radius).u64(model).bool(false).bool(false).bool(false);
    Some(m.call(n::GET_CLOSEST_OBJECT_OF_TYPE, &args)?.guid())
}

/// Where the game has `g`, if it says.
fn at(m: &Mod, g: Guid) -> Option<Vector3> {
    game::coords(m, g)
}

fn height_from_bounds(min_z: f32, max_z: f32) -> Option<f32> {
    let height = max_z - min_z;
    (height.is_finite() && height >= 0.0 && height <= MAX_MATCH_HEIGHT)
        .then_some(height.max(FIND_WITHIN))
}

/// The model's height from `GET_MODEL_DIMENSIONS`: the column its new object is matched in.
fn model_height(m: &Mod, model: u64) -> Option<f32> {
    // Same out-array layout as the existing held-prop dimension probe.
    let mut min = [f32::NAN; 8];
    let mut max = [f32::NAN; 8];
    let args = Args::new().u64(model).ptr(min.as_mut_ptr()).ptr(max.as_mut_ptr());
    m.call(n::GET_MODEL_DIMENSIONS, &args)?;
    height_from_bounds(min[2], max[2])
}

/// The engine may lift the starting origin by part of the model's height.
fn in_column(s: &Spec, at: Vector3, height: f32) -> bool {
    let dz = at.z - s.pos[2];
    (at.x - s.pos[0]).hypot(at.y - s.pos[1]) <= FIND_WITHIN
        && (-FIND_WITHIN..=height).contains(&dz)
}

fn column_query(s: &Spec, height: f32) -> (Vector3, f32) {
    let half = (height + FIND_WITHIN) * 0.5;
    (Vector3::new(s.pos[0], s.pos[1], s.pos[2] + half - FIND_WITHIN), half.hypot(FIND_WITHIN))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Site {
    Empty,
    /// Only a recently deleted object of ours stands in the column: retry next look.
    Deleting,
    Occupied,
}

/// One search's answer: a shown neighbour of ours doesn't block a new object, one being
/// deleted does for now, anything else in the column (`inside`) does.
fn classify_site_in(
    closest_guid: Option<Guid>,
    closest_pos: impl FnOnce(Guid) -> Option<Vector3>,
    inside: impl FnOnce(Vector3) -> bool,
    shown: &[Guid],
    doomed: &[Guid],
) -> Site {
    match closest_guid {
        Some(g) if g == Guid::NONE || shown.contains(&g) => Site::Empty,
        Some(g) if doomed.contains(&g) => {
            if closest_pos(g).is_some_and(|v| !inside(v)) {
                Site::Empty
            } else {
                Site::Deleting
            }
        }
        Some(g) => {
            if closest_pos(g).is_some_and(|v| !inside(v)) {
                Site::Empty
            } else {
                Site::Occupied
            }
        }
        None => Site::Occupied,
    }
}

#[cfg(test)]
fn classify_site(
    closest_guid: Option<Guid>,
    closest_pos: impl FnOnce(Guid) -> Option<Vector3>,
    target_pos: [f32; 3],
    shown: &[Guid],
    doomed: &[Guid],
) -> Site {
    classify_site_in(closest_guid, closest_pos, |v| dist(target_pos, v) <= FIND_WITHIN, shown, doomed)
}

/// Nothing of `s`'s model in its column (around its place and up to `height` above), other
/// than the map's own objects (`shown`) of other entries: only then is an object asked for
/// there, so what turns up afterwards is the one asked for and never another feature's prop.
/// If the closest object is one of ours currently being deleted (`doomed`), wait one look
/// rather than taking a 5 s backoff.
fn site_status(m: &Mod, s: &Spec, shown: &[Guid], doomed: &[Guid], height: f32) -> Site {
    let (center, radius) = column_query(s, height);
    [(v3(s.pos), FIND_WITHIN), (center, radius)]
        .into_iter()
        .map(|(c, r)| classify_site_in(closest(m, s.model, c, r), |g| at(m, g), |v| in_column(s, v, height), shown, doomed))
        .max()
        .unwrap_or(Site::Empty)
}

/// The object made for `s`, once the game has it: ours, an object of its model, loose, in its
/// column, and none of `taken` (which includes both `Shown` and doomed/deleting guids). With
/// whether it was found above the old sphere (by its height).
fn made(m: &Mod, s: &Spec, taken: &[Guid], pending: &mut Pending) -> Option<(Guid, bool)> {
    let height = pending.height;
    let accepts = |g| {
        if g == Guid::NONE || taken.contains(&g) { return None; }
        let pos = at(m, g)?;
        if !in_column(s, pos, height) { return None; }
        let a = Args::new().guid(g);
        (world::model_of(m, g)? == s.model
            && m.call(n::GET_ENTITY_TYPE, &a)?.int() == 3
            && m.call(n::DOES_ENTITY_BELONG_TO_THIS_SCRIPT, &Args::new().guid(g).bool(false))?.bool()
            && m.call(n::GET_ENTITY_ATTACHED_TO, &a)?.guid() == Guid::NONE)
            .then_some((g, dist(s.pos, pos) > FIND_WITHIN))
    };
    probe_column(s, pending, |at, radius| closest(m, s.model, at, radius), accepts)
}

/// A request given up on (`since`): looked for with its model's height when the game says it.
fn made_late(m: &Mod, s: &Spec, taken: &[Guid], since: Instant) -> Option<(Guid, bool)> {
    let mut pending = Pending::new(since, model_height(m, s.model).unwrap_or(FIND_WITHIN), s.pos);
    made(m, s, taken, &mut pending)
}

/// Do not keep asking the same two centres after the nearest object was
/// rejected. Sample above/below the blocker and across the column on later
/// looks. The original model, ownership and cylinder checks still decide.
fn probe_column(
    s: &Spec, pending: &mut Pending,
    mut query: impl FnMut(Vector3, f32) -> Option<Guid>,
    mut accept: impl FnMut(Guid) -> Option<(Guid, bool)>,
) -> Option<(Guid, bool)> {
    let origin = v3(s.pos);
    if let Some(hit) = query(origin, FIND_WITHIN).and_then(&mut accept) {
        return Some(hit);
    }
    let (center, radius) = column_query(s, pending.height);
    let hit = query(center, radius)?;
    if hit == Guid::NONE {
        // This sphere encloses the whole accepted column.
        return None;
    }
    if let Some(found) = accept(hit) { return Some(found); }

    // Alternate low/high anchors and cardinal XY offsets. The probe radius
    // is unchanged; the shifted centre changes which candidate ranks first.
    // This is a bounded best effort, not a pool scan or proof of absence.
    const LEVELS: [f32; 5] = [1.0, 0.5, 0.75, 0.25, 0.0];
    const OFFSETS: [(f32, f32); 5] = [(0.0, 0.0), (1.5, 0.0), (0.0, 1.5), (-1.5, 0.0), (0.0, -1.5)];
    for _ in 0..OFFSET_PROBES {
        let i = usize::from(pending.offset);
        pending.offset = (pending.offset + 1) % ((LEVELS.len() * OFFSETS.len()) as u8);
        let fraction = LEVELS[i % LEVELS.len()];
        let (dx, dy) = OFFSETS[i / LEVELS.len()];
        let z = origin.z - FIND_WITHIN + (pending.height + FIND_WITHIN) * fraction;
        if let Some(found) = query(Vector3::new(origin.x + dx, origin.y + dy, z), radius)
            .filter(|&g| g != hit).and_then(&mut accept)
        {
            return Some(found);
        }
    }
    None
}

/// An object model, not a person's or a car's. `None`: the game didn't say.
fn object_model(m: &Mod, model: u64) -> Option<bool> {
    let one = Args::new().u64(model);
    Some(!m.call(n::IS_MODEL_A_PED, &one)?.bool() && !m.call(n::IS_MODEL_A_VEHICLE, &one)?.bool())
}

/// An already dispatched request nearby (asked, or given up on but maybe still coming) can
/// find the same entity: two unidentified creates whose same-model columns overlap never run
/// together. Loading alone does not block: nearest-first dispatch makes the first ask win.
fn crowded(p: &Placer, look: &[usize], me: usize, height: f32) -> bool {
    crowded_in(&p.entries, look, &p.late, me, height)
}

/// `look`: the entries to compare with; every open request is among them. A request given up
/// on is taken at the old sphere's height ([`FIND_WITHIN`]).
fn crowded_in(entries: &[Entry], look: &[usize], late: &[(Spec, Instant)], me: usize, height: f32) -> bool {
    let s = &entries[me].spec;
    let overlaps = |o: &Spec, other: f32| o.model == s.model
        && (o.pos[0] - s.pos[0]).hypot(o.pos[1] - s.pos[1]) <= 2.0 * FIND_WITHIN
        && o.pos[2] - FIND_WITHIN <= s.pos[2] + height
        && s.pos[2] - FIND_WITHIN <= o.pos[2] + other;
    look.iter().any(|&i| {
        let e = &entries[i];
        i != me && matches!(e.state, State::Asked(r) if overlaps(&Spec { pos: r.pos, ..e.spec }, r.height))
    }) || late.iter().any(|(o, _)| overlaps(o, FIND_WITHIN))
}

fn unload_model(m: &Mod, model: u64) -> bool {
    m.call(n::SET_MODEL_AS_NO_LONGER_NEEDED, &Args::new().u64(model)).is_some()
}

fn apply_mission(m: &Mod, g: Guid) -> bool {
    m.call(n::SET_ENTITY_AS_MISSION_ENTITY, &Args::new().guid(g).bool(true).bool(true)).is_some()
}

/// Moves an existing object with exact native slot counts (`SET_ENTITY_COORDS_NO_OFFSET`: 8 slots `v v i i i f`).
fn apply_coords(m: &Mod, g: Guid, pos: [f32; 3]) -> bool {
    m.call(
        n::SET_ENTITY_COORDS_NO_OFFSET,
        &Args::new()
            .guid(g)
            .vector(v3(pos))
            .bool(false)
            .bool(false)
            .int(0)
            .float(0.0),
    )
    .is_some()
}

fn apply_rotation(m: &Mod, g: Guid, rot: [f32; 3]) -> bool {
    world::try_set_rotation(m, g, v3(rot))
}

fn apply_frozen(m: &Mod, g: Guid, frozen: bool) -> bool {
    m.call(n::FREEZE_ENTITY_POSITION, &Args::new().guid(g).bool(frozen)).is_some()
}

/// `SET_ENTITY_COLLISION(Entity, bool, bool, bool)` (5 slots `v i i i`).
/// `model`: an object of a model its server sent `"solid": false` is walk-through whatever its row
/// says ([`crate::own_models::solid`]).
fn apply_solid(m: &Mod, g: Guid, model: u64, solid: bool) -> bool {
    m.call(
        n::SET_ENTITY_COLLISION,
        &Args::new().guid(g).bool(solid && crate::own_models::solid(model)).bool(false).bool(false),
    )
    .is_some()
}

/// `SET_ENTITY_VISIBLE(Entity, bool, bool)`: off.
fn apply_hidden(m: &Mod, g: Guid) -> bool {
    m.call(n::SET_ENTITY_VISIBLE, &Args::new().guid(g).bool(false).bool(false)).is_some()
}

/// Puts a new object exactly where and how its entry says, and keeps the
/// game from tidying it away. Returns `(confirmed_frozen, confirmed_solid, failed_components)`.
fn settle(m: &Mod, g: Guid, s: &Spec) -> (Option<bool>, Option<bool>, DirtyProps) {
    let mission_ok = apply_mission(m, g);
    let coords_ok = apply_coords(m, g, s.pos);
    let rot_ok = apply_rotation(m, g, s.rotation);
    let frozen_ok = apply_frozen(m, g, s.frozen);
    let solid_ok = apply_solid(m, g, s.model, s.solid);
    // A collision-only model: nothing to draw, so no drawing at all. Still solid and frozen.
    // Best effort: missed, its shape still draws nothing.
    if crate::own_models::draws_nothing(s.model) {
        apply_hidden(m, g);
    }
    let dirty = DirtyProps {
        mission: !mission_ok,
        coords: !coords_ok,
        rotation: !rot_ok,
        frozen: !frozen_ok,
        solid: !solid_ok,
    };
    (frozen_ok.then_some(s.frozen), solid_ok.then_some(s.solid), dirty)
}

fn move_retry_delay(failures: u8) -> Duration {
    let shift = u32::from(failures.saturating_sub(1).min(4));
    let factor = 1u32 << shift;
    MOVE_RETRY_BASE.saturating_mul(factor).min(MOVE_RETRY_MAX)
}

/// The models map files, client scripts, and server props place, each once.
pub(crate) fn models() -> Option<std::sync::Arc<[u64]>> {
    Some(PLACER.try_lock().ok()?.as_ref()?.model_keys.clone())
}

/// Asked may already exist; a lost create may still exist. Deletions remain
/// live until confirmed, even after the entry or resource is gone.
pub(crate) fn models_in_play() -> Option<std::collections::HashSet<u64>> {
    let lock = PLACER.try_lock().ok()?;
    Some(in_play_model_keys(lock.as_ref()?))
}

fn in_play_model_keys(p: &Placer) -> std::collections::HashSet<u64> {
    p.entries.iter()
        .filter(|e| matches!(e.state, State::Asked(_) | State::Shown { .. } | State::Released { .. } | State::Lost))
        .map(|e| e.spec.model)
        .chain(p.late.iter().map(|(spec, _)| spec.model))
        .chain(p.pending_deletes.iter().map(|d| d.model))
        .collect()
}

/// An uncertain native answer is not proof the model is absent.
pub(crate) fn object_anywhere(m: &Mod, model: u64) -> Option<bool> {
    let me = game::player_ped(m).and_then(|ped| game::coords(m, ped))?;
    crate::low_fps::span("map_objects/model_world_probe", || {
        Some(closest(m, model, me, 100_000.0)? != Guid::NONE)
    })
}

/// Drains queued removals/unhides/unloads and retries failed `settle()` writes
/// each frame, and looks at all entries every [`LOOK_EVERY`]: makes, finds,
/// keeps and removes.
/// Server-placed props whose owning resource is listed in `defer_server_owners`
/// (its resource bundle is still downloading) stay in `Away` until it arrives or times out.
pub fn tick(m: &Mod, now: Instant, defer_server_owners: &[String]) {
    let held = crate::world_map::holding().then(crate::world_map::heading_to).flatten();
    with(|p| {
        p.held_at = held;
        tick_placer(m, p, now, defer_server_owners);
    });
}

/// The place objects are made around: the player's, or where they are held on the way into a map
/// ([`Placer::held_at`]).
fn around(m: &Mod, p: &Placer) -> Option<Vector3> {
    p.held_at.map(v3).or_else(|| game::player_ped(m).and_then(|ped| game::coords(m, ped)))
}

fn tick_placer(m: &Mod, p: &mut Placer, now: Instant, defer_server_owners: &[String]) {
    p.streaming.rotate(now);
    #[cfg(windows)]
    expire_warm(p, now);
    if p.release_mode.is_none() && !p.entries.is_empty() {
        let release = release_supported(m);
        p.release_mode = Some(release);
        // A server prop can have been indexed incrementally before mode was known.
        if release { p.grid_dirty = true; }
    }
    if p.release_mode == Some(true) && p.grid_dirty { keep_inside_cull(p); }
    let mut budget = PrepareBudget::live();
    crate::low_fps::span("map_objects/cleanup", || flush_pending(m, p, now));
    let every = if crate::low_fps::rush() { LOOK_EVERY_RUSH } else { LOOK_EVERY };
    if p.looked.is_some_and(|at| now.saturating_duration_since(at) < every) {
        catch_early(m, p, now, &mut budget);
        #[cfg(windows)]
        let prep_due = crate::low_fps::model_prepare_frame() && !p.ranks.is_empty();
        #[cfg(not(windows))]
        let prep_due = false;
        if !p.grid_dirty && !p.live_dirty && (prep_due || !p.due.is_empty() ||
            p.live.iter().any(|&i| matches!(p.entries[i].state, State::Loading(_))))
        {
            if let Some(me) = around(m, p) {
                advance(m, p, now, me, defer_server_owners, &mut budget, &mut prepare_solid_default);
            }
        }
        return;
    }
    if p.entries.is_empty()
        && p.hides.is_empty()
        && p.leaving.is_empty()
        && p.late.is_empty()
        && p.pending_deletes.is_empty()
        && p.pending_unhides.is_empty()
        && p.pending_unloads.is_empty()
    {
        return;
    }
    p.looked = Some(now);
    crate::low_fps::span("map_objects/look", || look_inner(m, p, now, defer_server_owners, budget, prepare_solid_default));
}

/// What blocks a new object's site: shown objects of other entries (never theirs to find)
/// and our objects being deleted.
fn taken(p: &Placer, look: &[usize]) -> Vec<Guid> {
    look.iter()
        .filter_map(|&j| p.entries[j].state.guid())
        .chain(p.pending_deletes.iter().map(|d| d.guid))
        .collect()
}

/// The objects we placed that are in the game now, those waiting to be deleted too. One we let
/// go of ([`release_row`]) is no mission entity any more: only this tells it from scenery.
fn ours(p: &mut Placer) -> Vec<Guid> {
    if p.live_dirty {
        rebuild_live(p);
    }
    taken(p, &p.live)
}

#[derive(PartialEq, Eq)]
enum Identity { Gone, Other, Unknown, Match }

fn release_identity(m: &Mod, guid: Guid, model: u64, pos: [f32; 3]) -> Identity {
    match world::existence(m, guid) {
        Some(false) => return Identity::Gone,
        None => return Identity::Unknown,
        Some(true) => {}
    }
    let args = Args::new().guid(guid);
    match (world::model_of(m, guid), m.call(n::GET_ENTITY_TYPE, &args)) {
        (Some(actual), Some(kind)) if actual == model && kind.int() == 3 => {}
        (Some(_), Some(_)) => return Identity::Other,
        _ => return Identity::Unknown,
    }
    match at(m, guid) {
        Some(actual) if [actual.x, actual.y, actual.z].into_iter().all(f32::is_finite) => {
            if dist(pos, actual) <= RELEASE_MATCH { Identity::Match } else { Identity::Other }
        }
        _ => Identity::Unknown,
    }
}

fn belongs(m: &Mod, guid: Guid) -> Option<bool> {
    m.call(n::DOES_ENTITY_BELONG_TO_THIS_SCRIPT, &Args::new().guid(guid).bool(false)).map(|r| r.bool())
}

fn release_row(m: &Mod, guid: Guid) -> bool {
    let mut copy = guid;
    m.call(n::SET_OBJECT_AS_NO_LONGER_NEEDED, &Args::new().ptr(&raw mut copy)).is_some()
}

fn release_settled(m: &Mod, entry: &mut Entry, guid: Guid, costs: &mut PlacementCosts) {
    // A far placement stays ours: the game culls released objects well inside its distance.
    if !entry.spec.frozen || entry.dirty.any() || entry.lod_of.is_some() { return; }
    let valid = costs.time(PlacementStage::Identity, || {
        release_identity(m, guid, entry.spec.model, entry.spec.pos) == Identity::Match && belongs(m, guid) == Some(true)
    });
    if !valid { return; }
    // Keep the position receipt even if the native's result or immediate owner read is uncertain.
    // The caller's GUID is often cleared by the native, so pass a copy.
    let row_free = costs.time(PlacementStage::Release, || {
        release_row(m, guid);
        belongs(m, guid) == Some(false)
    });
    entry.state = State::Released { guid, leaving: None, row_free };
}

/// The object found for entry `i` (asked for with `r`): put in place and shown.
fn take_found(
    m: &Mod, p: &mut Placer, look: &[usize], i: usize, g: Guid, used_height: bool,
    now: Instant, me: Option<Vector3>,
) {
    let spec = p.entries[i].spec;
    let drawn = p.is_drawn(i);
    p.streaming.acquired(me.map(|me| dist(spec.pos, me)), spec.distance, drawn);
    p.shown += 1;
    let (frozen, solid, dirty) = p.streaming.current.stages
        .time(PlacementStage::Settle, || settle(m, g, &spec));
    let e = &mut p.entries[i];
    e.state = State::Shown { guid: g, frozen, solid };
    e.dirty = dirty;
    if dirty.any() {
        e.dirty_failures = 1;
        e.dirty_retry_at = Some(now + move_retry_delay(1));
        p.pending_moves = true;
    } else {
        e.dirty_retry_at = None;
        e.dirty_failures = 0;
    }
    if p.release_mode == Some(true) && !e.map_leaving(&p.leaving) {
        release_settled(m, e, g, &mut p.streaming.current.stages);
    }
    p.lifecycle.found = p.lifecycle.found.saturating_add(1);
    if used_height { p.lifecycle.height_found = p.lifecycle.height_found.saturating_add(1); }
    maybe_unload_model(m, p, look, spec.model, i, now);
}

impl Placer {
    /// `model` is let go: that it was prepared says nothing any more. A player who turns round
    /// needs it again at once, not when that note runs out.
    fn unprepared(&mut self, model: u64) {
        #[cfg(windows)]
        for solid in [false, true] { self.model_prep.remove(&(model, solid)); }
        #[cfg(not(windows))]
        let _ = model;
    }
}

/// Recent requests only: settle before the next 200 ms placement pass. The
/// normal look owns all new requests, retirements and grid rebuilds.
fn catch_early(m: &Mod, p: &mut Placer, now: Instant, budget: &mut PrepareBudget<impl FnMut() -> bool>) {
    if p.grid_dirty || p.live_dirty || p.live.is_empty() { return; }
    let is_recent = |r: Pending| now.saturating_duration_since(r.since) < EARLY_FOR;
    if !p.live.iter().any(|&i| matches!(p.entries[i].state, State::Asked(r) if is_recent(r))) { return; }
    let live = p.live.clone();
    let len = live.len();
    let mut occupied = taken(p, &live);
    let me = around(m, p);
    let mut checked = 0;
    for k in 0..len {
        let at = (p.early_from + k) % len;
        let i = live[at];
        let e = &p.entries[i];
        let State::Asked(mut r) = e.state else { continue };
        if !is_recent(r) || e.map_leaving(&p.leaving) { continue; }
        if checked != 0 && budget.timed_out() { p.early_from = at; break; }
        checked += 1;
        let spec = e.spec;
        let asked_spec = Spec { pos: r.pos, ..spec };
        let found = p.streaming.current.stages.time(PlacementStage::Find, || made(m, &asked_spec, &occupied, &mut r));
        if let Some((g, used_height)) = found {
            take_found(m, p, &live, i, g, used_height, now, me);
            occupied.push(g);
        } else {
            p.entries[i].state = State::Asked(r);
        }
        if checked == EARLY_A_FRAME {
            p.early_from = (at + 1) % len;
            break;
        }
    }
}

/// What became of a loaded entry's turn to be asked for.
enum LoadedStep {
    /// `CREATE_OBJECT` ran.
    Asked,
    /// Not yet (collision, site, a neighbour's create, the native): stays loading.
    Busy,
    /// Given up for a while: waits [`RETRY_AFTER`].
    Wait,
}

/// Stable for one advance: only the list of outstanding creates changes.
struct Admission {
    shown: Vec<Guid>,
    doomed: Vec<Guid>,
    asked: Vec<usize>,
    loading: Vec<usize>,
    pending_fit: std::collections::HashMap<(u64, bool), crate::own_models::SolidStatus>,
    shown_count: usize,
}

impl Admission {
    fn new(entries: &[Entry], pending: &[PendingDelete], live: &[usize]) -> Self {
        let mut admission = Self {
            shown: Vec::new(),
            doomed: pending.iter().map(|d| d.guid).collect(),
            asked: Vec::new(),
            loading: Vec::new(),
            pending_fit: std::collections::HashMap::new(),
            shown_count: 0,
        };
        for &i in live {
            let state = entries[i].state;
            match state {
                State::Asked(_) => admission.asked.push(i),
                State::Loading(_) => admission.loading.push(i),
                State::Shown { .. } => admission.shown_count += 1,
                _ => {}
            }
            admission.shown.extend(state.guid());
        }
        admission
    }
}

/// A loading entry whose model is in: its column's height, then its neighbours and its site,
/// then the ask.
fn ask_loaded(
    m: &Mod,
    p: &mut Placer,
    admission: &mut Admission,
    i: usize,
    now: Instant,
    since: Instant,
    keep: usize,
    prepare_solid: &mut impl FnMut(&Mod, &Spec) -> crate::own_models::SolidStatus,
) -> LoadedStep {
    let spec = p.entries[i].spec;
    p.entries[i].prepare_after = Some(now + PREPARE_RETRY);
    let late = now.saturating_duration_since(since) > LOAD_FOR;
    // Main's order (#800): prepare_model, then model_height, then crowding and the site, then
    // the admission check right before the create.
    let prep_start = clock::now();
    let prep = crate::low_fps::span("map_objects/prepare", || {
        prepare_entry(m, &mut p.entries[i], now, since, &mut |m, spec| {
            use crate::own_models::SolidStatus;
            let key = (spec.model, spec.solid);
            if let Some(&pending) = admission.pending_fit.get(&key) { return pending; }
            let status = prepare_solid(m, spec);
            // A not-ready result can safely defer siblings this slice; never
            // cache a positive collision or keyed-shape proof across creates.
            if status == SolidStatus::FitPending || (spec.solid && status == SolidStatus::Pending) {
                admission.pending_fit.insert(key, status);
            }
            status
        })
    });
    p.streaming.current.stages.add(PlacementStage::Prepare, clock::since(prep_start));
    let solid_state = match prep {
        Ok(s) => s,
        Err(AskOutcome::Pending) => {
            #[cfg(windows)]
            if p.model_prep.get(&(spec.model, spec.solid)).is_some_and(|&(_, ready)| ready) {
                p.model_prep.remove(&(spec.model, spec.solid));
            }
            return LoadedStep::Busy;
        }
        Err(_) => return LoadedStep::Wait,
    };
    let Some(height) = p.streaming.current.stages.time(PlacementStage::Dimensions, || model_height(m, spec.model)) else {
        // Do not publish an object without a meaningful match envelope.
        if late {
            m.log(&format!("map objects: [{}] {:016x} has no dimensions in {} s", p.entries[i].owner, spec.model, LOAD_FOR.as_secs()));
            p.entries[i].state = State::Wait(now + RETRY_AFTER);
            return LoadedStep::Wait;
        }
        return LoadedStep::Busy;
    };
    if crowded(p, &admission.asked, i, height) {
        // Its turn comes at a later look.
        return LoadedStep::Busy;
    }
    let site = p.streaming.current.stages.time(PlacementStage::Site, || crate::low_fps::span(
        "map_objects/site", || site_status(m, &spec, &admission.shown, &admission.doomed, height)));
    match site {
        Site::Empty => {}
        Site::Deleting if !late => return LoadedStep::Busy,
        Site::Deleting | Site::Occupied => {
            p.entries[i].state = State::Wait(now + RETRY_AFTER);
            return LoadedStep::Wait;
        }
    }
    // Admission right before the create, as main's `ask(.., admit)`: shown and being deleted
    // hold rows; dispatched creates (asked, and given up on but maybe coming) may soon.
    let sample = p.streaming.current.stages.time(PlacementStage::Safety, tracker_count);
    let records = p.pool_gate.read();
    let (room, pool_shut) = create_room(p, admission, sample, records);
    if room == 0 {
        // Held for the pool: it stays loading and is asked for on a later frame.
        if pool_shut { p.pool_gate.held(); }
        return LoadedStep::Busy;
    }
    if room <= keep { return LoadedStep::Busy; }
    let start = clock::now();
    let outcome = dispatch_entry(m, &mut p.entries[i], now, height, solid_state);
    p.streaming.current.stages.add(PlacementStage::Create, clock::since(start));
    admission.asked.push(i);
    match outcome {
        AskOutcome::Uncertain => {
            p.lifecycle.uncertain = p.lifecycle.uncertain.saturating_add(1);
            LoadedStep::Asked
        }
        _ => {
            p.lifecycle.sent = p.lifecycle.sent.saturating_add(1);
            LoadedStep::Asked
        }
    }
}

#[cfg(test)]
fn look_with(
    m: &Mod,
    p: &mut Placer,
    now: Instant,
    defer_server_owners: &[String],
    prepare_solid: impl FnMut(&Mod, &Spec) -> crate::own_models::SolidStatus,
) {
    look_inner(m, p, now, defer_server_owners, PrepareBudget::new(|| false), prepare_solid);
}

fn look_inner(
    m: &Mod,
    p: &mut Placer,
    now: Instant,
    defer_server_owners: &[String],
    mut budget: PrepareBudget<impl FnMut() -> bool>,
    mut prepare_solid: impl FnMut(&Mod, &Spec) -> crate::own_models::SolidStatus,
) {
    // Hides: the leaving ones taken back (unless an active hide still owns the same spec),
    // then the rest kept near the player.
    let me = around(m, p);
    let mut hide_budget = HIDE_A_LOOK;
    let leaving = p.leaving.clone();
    let active_specs: Vec<HideSpec> = p
        .hides
        .iter()
        .filter(|h| is_active_hide(h, &leaving))
        .map(|h| h.spec)
        .collect();
    let mut adopted_specs = Vec::new();
    let mut failed_leaving_unhides = Vec::new();
    p.hides.retain(|h| {
        if is_active_hide(h, &leaving) {
            return true;
        }
        if h.made.is_some() {
            if active_specs.contains(&h.spec) {
                adopted_specs.push(h.spec);
                return false;
            }
            if hide_budget == 0 {
                return true;
            }
            hide_budget -= 1;
            if !unhide(m, &h.spec) {
                failed_leaving_unhides.push(h.spec);
            }
        }
        false
    });
    for spec in adopted_specs {
        let _ = adopt_active_hide(&mut p.hides, &leaving, spec, now);
    }
    for spec in failed_leaving_unhides {
        if !adopt_active_hide(&mut p.hides, &leaving, spec, now) {
            push_pending_unhide(&mut p.pending_unhides, PendingUnhide::failed_once(spec, now));
        }
    }
    let count = p.hides.len();
    let mut looked = 0;
    // Listed once, and only when an entity hide is due.
    let mut own = None;
    while looked < count && hide_budget > 0 {
        let i = (p.hide_from + looked) % count;
        looked += 1;
        let spec = p.hides[i].spec;
        let made = p.hides[i].made;
        let near = me.is_some_and(|me| dist(spec.pos, me) <= spec.radius + HIDE_RANGE);
        match hide_step(made, near, now) {
            HideStep::Nothing => continue,
            HideStep::Apply | HideStep::Refresh if spec.entity => {
                hide_budget -= 1;
                let own = own.get_or_insert_with(|| ours(p));
                p.scenery.apply(m, spec, own);
                p.hides[i].made = Some(now);
            }
            HideStep::Apply => {
                hide_budget -= 1;
                if hide(m, &spec) {
                    p.hides[i].made = Some(now);
                }
            }
            HideStep::Refresh => {
                hide_budget -= 1;
                if unhide(m, &spec) {
                    if hide(m, &spec) {
                        p.hides[i].made = Some(now);
                    } else {
                        p.hides[i].made = None;
                    }
                }
            }
            HideStep::Withdraw => {
                let shared_live = p.hides.iter().enumerate().any(|(j, other)| {
                    j != i && other.spec == spec && other.made.is_some() && is_active_hide(other, &leaving)
                });
                if shared_live {
                    p.hides[i].made = None;
                } else {
                    hide_budget -= 1;
                    if unhide(m, &spec) {
                        p.hides[i].made = None;
                    }
                }
            }
        }
    }
    p.hide_from = if count == 0 { 0 } else { (p.hide_from + looked) % count };
    p.scenery.restore_unused(m, &p.hides);
    // Leaving entries: their objects go, a few a look.
    if !p.leaving.is_empty() {
        let leaving = std::mem::take(&mut p.leaving);
        let mut gone = 0;
        let mut late = Vec::new();
        let mut deleting = Vec::new();
        let mut models = Vec::new();
        p.entries.retain(|e| {
            if !e.map_leaving(&leaving) {
                return true;
            }
            match e.state {
                State::Shown { guid, .. } | State::Released { guid, .. } => {
                    if gone >= ASK_A_LOOK * 8 { return true; }
                    gone += 1;
                    deleting.push(entry_delete(e, guid, now));
                }
                // An object may still turn up for it: it's deleted then.
                State::Asked(r) => {
                    late.push((Spec { pos: r.pos, ..e.spec }, r.since));
                    models.push(e.spec.model);
                }
                State::Loading(_) => models.push(e.spec.model),
                _ => {}
            }
            false
        });
        for pd in deleting {
            push_pending_delete(&mut p.pending_deletes, pd);
        }
        p.grid_dirty = true;
        p.live_dirty = true;
        p.client_prop_dirty = true;
        p.server_dirty = true;
        for model in models {
            queue_unload(&mut p.pending_unloads, model, now);
        }
        for (spec, since) in late {
            push_late(&mut p.late, spec, since);
        }
        p.leaving = leaving
            .into_iter()
            .filter(|l| {
                let l = std::slice::from_ref(l);
                p.entries.iter().any(|e| e.map_leaving(l))
                    || p.hides.iter().any(|h| h.script_key.is_none() && leaves(l, &h.owner, h.generation))
            })
            .collect();
    }
    // Objects that turned up for requests given up on: bounded probe sweep per look.
    if !p.late.is_empty() {
        let before = p.late.len();
        p.late.retain(|(spec, since)| {
            let keep = now.saturating_duration_since(*since) < LATE_FOR;
            if !keep && crate::own_models::is_keyed(spec.model) { crate::own_models::object_made(spec.model); }
            keep
        });
        let expired = (before - p.late.len()) as u64;
        p.lifecycle.lost = p.lifecycle.lost.saturating_add(expired);
        p.lifecycle.late_expired = p.lifecycle.late_expired.saturating_add(expired);
        let len = p.late.len();
        if len > 0 {
            if p.live_dirty {
                rebuild_live(p);
            }
            let mut taken: Vec<Guid> = p
                .live
                .iter()
                .filter_map(|&i| p.entries[i].state.guid())
                .chain(p.pending_deletes.iter().map(|d| d.guid))
                .collect();
            let start = p.late_from % len;
            let probes = len.min(LATE_A_LOOK);
            let mut remove = Vec::new();
            for k in 0..probes {
                let idx = (start + k) % len;
                let (spec, since) = p.late[idx];
                if let Some((g, used_height)) = made_late(m, &spec, &taken, since) {
                    queue_delete(&mut p.pending_deletes, g, spec.model, now);
                    taken.push(g);
                    remove.push(idx);
                    p.lifecycle.late_found = p.lifecycle.late_found.saturating_add(1);
                    if used_height { p.lifecycle.height_found = p.lifecycle.height_found.saturating_add(1); }
                }
            }
            if !remove.is_empty() {
                remove.sort_unstable();
                for idx in remove.into_iter().rev() {
                    p.late.swap_remove(idx);
                }
            }
            p.late_from = if p.late.is_empty() {
                0
            } else {
                (start + probes) % p.late.len()
            };
        }
    }
    p.due.clear();
    let Some(me) = me else {
        #[cfg(windows)]
        crate::own_models::priority_fits(&[]);
        if p.live_dirty {
            rebuild_live(p);
        }
        p.shown = p.live.iter().filter(|&&i| matches!(p.entries[i].state, State::Shown { .. })).count();
        p.waiting_rows = 0;
        p.loading_models = 0;
        p.tracker_room_now = None;
        p.waiting_world_cap = 0;
        p.far_released = 0;
        return;
    };
    if p.grid_dirty || p.live_dirty {
        index(p);
    }
    let motion = world::player_motion(m);
    let speed = motion.map_or(0.0, |v| v.x.hypot(v.y).hypot(v.z));
    static VIEW_FIRST: std::sync::LazyLock<bool> = std::sync::LazyLock::new(||
        std::env::var("SIXM_FAR_VIEW").as_deref() != Ok("0"));
    if *VIEW_FIRST && !p.lods.is_empty() {
        let view = world::camera(m).filter(|c| c.heading.is_finite() && c.pitch.abs() < 1.3)
            .map(|c| [-c.heading.sin(), c.heading.cos()]);
        // Small camera movements should not turn over a ring of buildings.
        if !matches!((p.far_view, view), (Some(a), Some(b)) if a[0]*b[0] + a[1]*b[1] > 0.98) {
            p.far_view = view;
        }
    }
    far_room(p, me, tracker_count());
    let look = near(p, me);
    mark_far(p, me, speed);
    veil(m, p);
    let len = look.len();
    // Shown: still there (a few a look), still wanted.
    let (mut checked, mut returned) = (0, 0);
    for k in 0..len {
        let i = look[(p.check_from + k) % len.max(1)];
        let e = &mut p.entries[i];
        let d = dist(e.spec.pos, me);
        let wanted = in_reach(d, e.seen_from(), true) && !e.lod_hidden;
        if let State::Released { guid, leaving, mut row_free } = e.state {
            let sid = e.server_id();
            let exp_pos = stands_at(&p.visual_offsets, e);
            // Out of reach at the last look and wanted again: the game may have taken it meanwhile.
            let returns = wanted && leaving.is_some();
            let next = if wanted { None } else { Some(leaving.unwrap_or(now)) };
            let look_now = if returns { returned < RETURNED_A_LOOK } else { checked < CHECK_A_LOOK };
            if returns && !look_now { continue; }
            if look_now {
                if returns { returned += 1; } else { checked += 1; }
                match release_identity(m, guid, e.spec.model, exp_pos) {
                    Identity::Gone => {
                        if in_reach(d, e.spec.distance, false) { p.streaming.culled(d); }
                        if e.is_client_prop() { p.rank_at = None; }
                        e.reset_away();
                        // A `prop.offset` belongs to this instance: the next one starts at the base.
                        if let Some(id) = sid { p.visual_offsets.remove(&id); }
                        continue;
                    }
                    Identity::Other => {
                        p.identity_rejects = p.identity_rejects.saturating_add(1);
                        if e.is_client_prop() { p.rank_at = None; }
                        e.reset_away();
                        if let Some(id) = sid { p.visual_offsets.remove(&id); }
                        continue;
                    }
                    Identity::Unknown => {}
                    Identity::Match if next.is_some_and(|t| now.saturating_duration_since(t) >= CULL_GRACE) => {
                        // Delete where the prop is now: an offset prop is not at its base spot.
                        let mut pd = entry_delete(e, guid, now);
                        pd.expected = Some(exp_pos);
                        push_pending_delete(&mut p.pending_deletes, pd);
                        e.reset_away();
                        if let Some(id) = sid { p.visual_offsets.remove(&id); }
                        continue;
                    }
                    Identity::Match if !row_free => match belongs(m, guid) {
                        Some(true) => {
                            release_row(m, guid);
                            row_free = belongs(m, guid) == Some(false);
                        }
                        Some(false) => row_free = true,
                        None => {}
                    },
                    Identity::Match => {}
                }
            }
            e.state = State::Released { guid, leaving: next, row_free };
            continue;
        }
        let State::Shown { guid, .. } = e.state else { continue };
        if !wanted {
            push_pending_delete(&mut p.pending_deletes, entry_delete(e, guid, now));
            if let Some(id) = e.server_id() { p.visual_offsets.remove(&id); }
            e.reset_away();
        } else if checked < CHECK_A_LOOK {
            checked += 1;
            match world::existence(m, guid) {
                Some(false) => {
                    if let Some(id) = e.server_id() { p.visual_offsets.remove(&id); }
                    if e.is_client_prop() { p.rank_at = None; }
                    e.reset_away();
                    p.lifecycle.disappeared = p.lifecycle.disappeared.saturating_add(1);
                }
                Some(true) if p.release_mode == Some(true) => release_settled(m, e, guid, &mut p.streaming.current.stages),
                _ => {}
            }
        }
    }
    p.check_from = (p.check_from + CHECK_A_LOOK) % len.max(1);
    // Assemble the exclusion list once per pass and add each handle as soon
    // as it is claimed (shown or queued to delete).
    let mut occupied = None;
    let mut searched = 0;
    let start = p.find_from % len.max(1);
    for k in 0..len {
        let slot = (start + k) % len;
        let i = look[slot];
        let spec = p.entries[i].spec;
        match p.entries[i].state {
            State::Asked(mut r) => {
                // Make progress on old requests even under heavy cleanup, but
                // don't spend an unbounded frame probing the remaining columns.
                if searched >= EARLY_A_FRAME || (searched != 0 && budget.timed_out()) { break; }
                searched += 1;
                p.find_from = (slot + 1) % len;
                let taken = occupied.get_or_insert_with(|| taken(p, &look));
                let asked_spec = Spec { pos: r.pos, ..spec };
                let found = p.streaming.current.stages.time(PlacementStage::Find, || made(m, &asked_spec, taken, &mut r));
                if let Some((g, used_height)) = found {
                    taken.push(g);
                    if !in_reach(dist(spec.pos, me), p.entries[i].seen_from(), true) {
                        // Out of reach before it was found: still the original object, deleted.
                        queue_delete(&mut p.pending_deletes, g, spec.model, now);
                        p.entries[i].reset_away();
                        p.lifecycle.late_found = p.lifecycle.late_found.saturating_add(1);
                        if used_height { p.lifecycle.height_found = p.lifecycle.height_found.saturating_add(1); }
                        maybe_unload_model(m, p, &look, spec.model, i, now);
                    } else {
                        take_found(m, p, &look, i, g, used_height, now, Some(me));
                    }
                } else if r.expired(now) {
                    // Never asked for a second time: a second create would leave the first
                    // holding a script-entity row for good if it turns up. It goes to the late
                    // list instead: looked for (with its model's height now) and deleted if it
                    // turns up, which gives its row back; counted lost when that runs out.
                    m.log(&format!("map objects: [{}] {:016x} at {:?} not found {} s after asking; lost", p.entries[i].owner, spec.model, r.pos, LOST_AFTER.as_secs()));
                    if crate::own_models::is_keyed(spec.model) { crate::own_models::object_made(spec.model); }
                    p.entries[i].state = State::Lost;
                    push_late(&mut p.late, asked_spec, now);
                    maybe_unload_model(m, p, &look, spec.model, i, now);
                } else {
                    p.entries[i].state = State::Asked(r);
                }
            }
            State::Wait(until) if now >= until => p.entries[i].reset_away(),
            _ => {}
        }
    }
    let heading = motion.and_then(|v| {
        let speed = v.x.hypot(v.y);
        (speed >= 4.0).then_some([v.x / speed, v.y / speed])
    });
    p.going = heading;
    crate::low_fps::note_speed(speed);
    let started = clock::now();
    refresh_rank(p, &look, me, heading, speed);
    refill_due(p, me, defer_server_owners);
    p.streaming.current.stages.add(PlacementStage::Rank, clock::since(started));
    // Released cap full with nearer objects waiting: the farthest released make room.
    if p.release_mode == Some(true) {
        let records = gate_sample(known_pool_cap(), side_records());
        evict_far_released(m, p, &look, me, heading, now, tracker_count(), records, RELEASED_MAX, defer_server_owners);
    }
    // In play from now on: only entries this look went through can have come into play.
    p.live = look.iter().copied().filter(|&i| in_play(p.entries[i].state)).collect();
    advance(m, p, now, me, defer_server_owners, &mut budget, &mut prepare_solid);
    #[cfg(windows)]
    publish_fit_priority(m, p, me, &look, defer_server_owners);
}

/// The most far placements one stands in for that are themselves far placements, followed down.
const FAR_DEPTH: u8 = 4;
/// The most positions one pass of [`mark_far`] looks up: past it, a far placement is not taken
/// for covered (it stays drawn), so no map, however its far placements name each other, costs a
/// look more than this.
const FAR_WORK: u32 = 1 << 16;

/// What one pass of [`mark_far`] knows: each position's answer at each depth, the work done, and
/// the far placements on a cycle of links.
#[derive(Default)]
struct FarPass {
    known: std::collections::HashMap<([u32; 3], u8), bool>,
    work: u32,
    /// Where the player is, and how far they get until the next look has run.
    at: Option<(Vector3, f32)>,
    /// How far past the end of its reach the farthest of each position's is (m, under 0: inside).
    past: std::collections::HashMap<[u32; 3], f32>,
}

impl FarPass {
    /// Whether `e`, in the game now, is still there at the next look: past what the game keeps, one
    /// may go at any moment, and what stands in for it must be drawn before it does.
    fn stays(&self, e: &Entry) -> bool {
        self.at.is_none_or(|(me, moves)| in_reach(dist(e.spec.pos, me) + moves, e.seen_from(), true))
    }
}

/// Whether every placement at `pos` is in the game (none there: no). One the game doesn't have
/// or that was lost counts as in, so it never keeps a far placement up beside the near ones; a
/// far placement counts while it is in the game or every one it stands in for is ([`FAR_DEPTH`]).
/// A far placement on a cycle of links ([`Placer::lod_cycles`]) never counts as covered.
/// Each position's answer is kept per depth for the pass, and the pass does at most [`FAR_WORK`]
/// lookups: a map whose far placements name each other many times over still costs little.
fn placed_at(p: &Placer, pos: &[f32; 3], depth: u8, pass: &mut FarPass) -> bool {
    let key = pos.map(f32::to_bits);
    if let Some(&known) = pass.known.get(&(key, depth)) {
        return known;
    }
    if pass.work >= FAR_WORK {
        return false;
    }
    pass.work += 1;
    let Some(list) = p.by_pos.get(&key) else { return false };
    let covered = list.iter().all(|&j| {
        let e = &p.entries[j as usize];
        match e.state {
            State::Shown { .. } | State::Released { .. } if !e.veiled && pass.stays(e) => true,
            State::Refused | State::Lost => e.lod_of.is_none(),
            _ => {
                let Some(of) = e.lod_of.as_deref() else { return false };
                depth < FAR_DEPTH && !p.lod_cycles.contains(&j) && of.iter().all(|q| placed_at(p, q, depth + 1, pass))
            }
        }
    });
    pass.known.insert((key, depth), covered);
    covered
}

/// The far placements whose links lead back to themselves (through any number of far
/// placements, of any resource): each is never hidden for being covered, so a cycle can't hide
/// and bring back its members by turns.
fn lod_cycles(p: &Placer) -> std::collections::HashSet<u32> {
    // Links between far placements only: a far one -> the far ones at the positions it names.
    let next = |i: u32| -> Vec<u32> {
        let Some(of) = p.entries[i as usize].lod_of.as_deref() else { return Vec::new() };
        let mut out: Vec<u32> = of.iter()
            .filter_map(|q| p.by_pos.get(&q.map(f32::to_bits)))
            .flatten()
            .copied()
            .filter(|&j| p.entries[j as usize].lod_of.is_some())
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    };
    // Iterative depth-first search: 0 not seen, 1 on the path, 2 done.
    let mut mark: std::collections::HashMap<u32, u8> = std::collections::HashMap::new();
    let mut on_cycle = std::collections::HashSet::new();
    for &start in &p.lods {
        let start = start as u32;
        if mark.contains_key(&start) { continue; }
        let mut stack: Vec<(u32, Vec<u32>, usize)> = vec![(start, next(start), 0)];
        let mut path: Vec<u32> = vec![start];
        mark.insert(start, 1);
        while let Some((_, links, at)) = stack.last_mut() {
            if let Some(&j) = links.get(*at) {
                *at += 1;
                match mark.get(&j).copied() {
                    None => {
                        mark.insert(j, 1);
                        path.push(j);
                        let n = next(j);
                        stack.push((j, n, 0));
                    }
                    Some(1) => {
                        // A link back to the path: every one from there on is on a cycle.
                        let from = path.iter().rposition(|&x| x == j).unwrap_or(0);
                        on_cycle.extend(path[from..].iter().copied());
                    }
                    _ => {}
                }
            } else {
                let (i, _, _) = stack.pop().expect("not empty");
                mark.insert(i, 2);
                path.pop();
            }
        }
    }
    on_cycle
}

/// Each far placement's layer: one more than the highest it stands in for.
fn layers(p: &mut Placer) {
    // From the lowest up, once per layer; a cycle's never settle and stay at the most.
    for i in p.lods.clone() {
        p.entries[i].layer = 1;
        p.entries[i].backed = false;
    }
    for _ in 0..FAR_DEPTH {
        let mut changed = false;
        for k in 0..p.lods.len() {
            let i = p.lods[k];
            let over = p.entries[i].lod_of.iter().flat_map(|of| of.iter())
                .filter_map(|q| p.by_pos.get(&q.map(f32::to_bits))).flatten()
                .map(|&j| p.entries[j as usize].layer).max().unwrap_or(0);
            let layer = (over + 1).min(FAR_DEPTH + 1);
            changed |= p.entries[i].layer != layer;
            p.entries[i].layer = layer;
        }
        if !changed { break; }
    }
    for k in 0..p.lods.len() {
        let i = p.lods[k];
        let Some(of) = p.entries[i].lod_of.clone() else { continue };
        for q in of.iter() {
            for &j in p.by_pos.get(&q.map(f32::to_bits)).into_iter().flatten() {
                p.entries[j as usize].backed |= j as usize != i;
            }
        }
    }
}

/// In what order far placements get rows ([`far_room`]): those with nothing plainer behind them,
/// then the upper layers, then the near ones' own.
const FAR_GROUPS: usize = 3;
fn far_group(e: &Entry) -> usize {
    if !e.backed { 0 } else if e.layer > 1 { 1 } else { 2 }
}

/// Rows of the script-entity table kept free of far placements, which hold theirs for as long as
/// they are shown: a near placement takes one only until it is found, but none is made without.
const ROWS_FOR_NEAR: usize = 40;
/// The last of those are for the solid ground on the player's way: nothing else takes them.
const ROWS_FOR_GROUND: usize = 12;
/// How much farther [`far_room`] lets them be shown at one look (m), so that one more row free
/// doesn't make a ring of them come and go.
const FAR_HELD_STEP: f32 = 10.0;

/// Keep a full circle beyond the near objects' handoff. When rows run short,
/// scenery to the sides and behind the player gives way first outside that circle.
const FAR_CIRCLE: f32 = 245.0;

fn side_cost(view: Option<[f32; 2]>, me: Vector3, pos: [f32; 3]) -> f32 {
    let Some([fx, fy]) = view else { return 0. };
    let (x, y) = (pos[0] - me.x, pos[1] - me.y);
    let length = (x*x + y*y).sqrt();
    if length < 1.0 { return 0. }
    let dot = (x * fx + y * fy) / length;
    ((0.6 - dot) * 2.6).clamp(0., 2.25)
}

fn far_rank(d: f32, cost: f32) -> f32 {
    d + (d - FAR_CIRCLE).max(0.) * cost
}

/// Undo the ranking before applying hysteresis, which is measured in real metres.
fn far_limit(limit: f32, cost: f32) -> f32 {
    if cost == 0. || !limit.is_finite() || limit + KEEP_BEYOND <= FAR_CIRCLE { return limit; }
    FAR_CIRCLE + (limit + KEEP_BEYOND - FAR_CIRCLE) / (1. + cost) - KEEP_BEYOND
}

/// Rows that must be left free for `e` to be asked for.
fn rows_kept(e: &Entry, ground: bool) -> usize {
    if e.lod_of.is_some() { ROWS_FOR_NEAR } else if ground { 0 } else { ROWS_FOR_GROUND }
}

/// How far the far placements are shown from, so that the nearest of them have rows and
/// [`ROWS_FOR_NEAR`] stay free: by [`far_group`], so that where rows run out there is still a plainer
/// version, not nothing (with the mid tiles and the skyline in one group the skyline went first, being
/// farthest, and with it whole districts). There is no least:
/// a dense city has several hundred of them within the near ones' reach, and while they held every
/// row the road under the player was never made (seen in the game, 2026-12-23).
fn far_room(p: &mut Placer, me: Vector3, sample: Option<TrackerCount>) {
    if p.lods.is_empty() { return; }
    let Some(sample) = sample else { return };
    let holds = |e: &Entry| matches!(e.state, State::Shown { .. } | State::Asked(_));
    // Rows they hold now, and how far those wanted are.
    let (mut mine, mut wanted) = (0usize, [const { Vec::new() }; FAR_GROUPS]);
    for &i in &p.lods {
        let e = &p.entries[i];
        let d = dist(e.spec.pos, me);
        mine += usize::from(holds(e));
        if in_reach(d, e.spec.distance, true) && !e.lod_hidden && !matches!(e.state, State::Refused | State::Lost) {
            wanted[far_group(e)].push(far_rank(d, side_cost(p.far_view, me, e.spec.pos)));
        }
    }
    let further = |d: f32| d + FAR_HELD_STEP.max(d * 0.05);
    let mut rows = (tracker_usable(sample) + mine).saturating_sub(sample.used + ROWS_FOR_NEAR);
    for (far, of) in wanted.iter_mut().enumerate() {
        let to = (of.len() > rows).then(|| {
            of.sort_unstable_by(f32::total_cmp);
            (of[rows] - KEEP_BEYOND).max(0.0)
        });
        rows -= rows.min(of.len());
        // Back at once, out again in steps.
        let was = &mut p.far_held_to[far];
        *was = match (*was, to) {
            (Some(was), Some(to)) => Some(to.min(further(was))),
            (Some(was), None) => Some(further(was)).filter(|&d| d < sixm_script::content::DISTANCE_MOST as f32),
            (None, to) => to,
        };
    }
    let to = p.far_held_to.map(|to| to.unwrap_or(f32::INFINITY));
    for k in 0..p.lods.len() {
        let i = p.lods[k];
        let e = &mut p.entries[i];
        let before = e.seen_from();
        e.held_to = far_limit(to[far_group(e)], side_cost(p.far_view, me, e.spec.pos));
        // A stationary player can turn, or rows can become available. The cached
        // ranking may not include a placement newly in reach in either case.
        if e.seen_from() > before {
            let d = dist(e.spec.pos, me);
            if d > before && d <= e.seen_from() { p.rank_at = None; }
        }
    }
}

/// A skyline piece: seen from farther than any near thing may be, and with nothing plainer behind it. It
/// stays made while it is in reach, only not drawn while all it stands for is there: what is in
/// front of it can lose its row from one look to the next, and one made only then left whole districts
/// out for a second. A map has some tens of them ([`far_room`] counts their rows first).
fn always_made(e: &Entry) -> bool {
    e.lod_of.is_some() && !e.backed && e.spec.distance > sixm_script::content::DISTANCE_MOST as f32
}

/// How long before the first of what it stands in for goes a far placement is made again (at
/// least [`FAR_AHEAD_LEAST`] m of way): its model streams in and its object is found by then.
const FAR_AHEAD: Duration = Duration::from_millis(1500);
const FAR_AHEAD_LEAST: f32 = 45.0;

/// Decides each far placement within reach: not wanted while everything it stands in for is in
/// the game and stays; made but not drawn ([`Entry::veiled`]) while all of it is there and the
/// player is about to leave some of it behind, so that it is there the moment the first goes, or
/// it is a skyline piece ([`always_made`]); drawn otherwise. `speed`: the player's, m/s.
fn mark_far(p: &mut Placer, me: Vector3, speed: f32) {
    let mut pass = FarPass { at: Some((me, speed * LOOK_EVERY.as_secs_f32())), ..FarPass::default() };
    let ahead = (speed * FAR_AHEAD.as_secs_f32()).max(FAR_AHEAD_LEAST);
    // The highest layer last: a veiled one below doesn't count as there for those above it.
    p.far_marks.clear();
    for k in 0..p.lods.len() {
        let i = p.lods[k];
        let e = &p.entries[i];
        let of = e.lod_of.as_deref().unwrap_or_default();
        let covered = in_reach(dist(e.spec.pos, me), e.seen_from(), true)
            && !p.lod_cycles.contains(&(i as u32))
            && !of.is_empty() && of.iter().all(|q| placed_at(p, q, 0, &mut pass));
        // Of those it names itself: one of a lower layer that isn't drawn has its own to say so.
        let leaving = covered && of.iter().any(|q| {
            let key = q.map(f32::to_bits);
            *pass.past.entry(key).or_insert_with(|| p.by_pos.get(&key).into_iter().flatten()
                .map(|&j| &p.entries[j as usize])
                .filter(|c| !matches!(c.state, State::Refused | State::Lost))
                .map(|c| dist(c.spec.pos, me) - c.seen_from())
                .fold(f32::NEG_INFINITY, f32::max)) > -ahead
        });
        p.far_marks.push((i, covered, leaving));
    }
    for k in 0..p.far_marks.len() {
        let (i, covered, leaving) = p.far_marks[k];
        p.entries[i].lod_hidden = covered && !leaving && !always_made(&p.entries[i]);
        p.entries[i].lod_covered = covered;
    }
}

/// Draws or stops drawing the far placements in the game as [`mark_far`] decided. One the game
/// doesn't answer for stays as it was and is tried again at the next look.
fn veil(m: &Mod, p: &mut Placer) {
    for k in 0..p.lods.len() {
        let i = p.lods[k];
        let e = &mut p.entries[i];
        let State::Shown { guid, .. } = e.state else { continue };
        if e.lod_covered == e.veiled { continue; }
        // Undrawn, one that goes is the same as one that stays: only what stays is worth a call.
        if e.lod_covered && e.lod_hidden { continue; }
        if m.call(n::SET_ENTITY_VISIBLE, &Args::new().guid(guid).bool(!e.lod_covered).bool(false)).is_some() {
            e.veiled = e.lod_covered;
        }
    }
}

/// Cache geometry, never a mutable admission decision. Keep a margin so a player
/// moving within the cache tolerance cannot miss a newly eligible placement.
fn refresh_rank(p: &mut Placer, look: &[usize], me: Vector3, heading: Option<[f32; 2]>, speed: f32) -> bool {
    let same_heading = |old: Option<[f32; 2]>| match (old, heading) {
        (None, None) => true,
        (Some([ax, ay]), Some([bx, by])) => ax * bx + ay * by >= 0.99,
        _ => false,
    };
    if p.rank_at.is_some_and(|(at, old)| {
        dist([at.x, at.y, at.z], me) <= RANK_DRIFT && same_heading(old)
    }) {
        return false;
    }
    let way = heading.map_or([0.0; 2], |h| h.map(|v| v * speed * DUE_AHEAD));
    let mut grounds = 0;
    let mut wanted = look.iter().filter_map(|&i| {
        let e = &p.entries[i];
        let d = dist(e.spec.pos, me);
        let early = if heading.is_some() && e.lod_of.is_none() { EARLY } else { 0.0 };
        (d <= e.seen_from() + early + RANK_DRIFT).then(|| {
            let (off, on) = from_way(e.spec.pos, me, way);
            let ground = e.spec.solid && off <= GROUND_WITHIN;
            // Of two as near to the way, the one the player comes to first.
            let along = off + 0.5 * on;
            grounds += usize::from(ground);
            (i, along, if ground { 0 } else if e.layer >= 2 { 1 } else { 2 })
        })
    }).collect::<Vec<_>>();
    order_due(&mut wanted);
    p.ranks.clear();
    p.ranks.extend(wanted.into_iter().map(|(i, _, _)| i));
    p.rank_ground = grounds;
    p.rank_at = Some((me, heading));
    true
}

fn refill_due(p: &mut Placer, me: Vector3, owners: &[String]) {
    let mut due = std::mem::take(&mut p.due);
    due.clear();
    due.extend(p.ranks.iter().copied().filter(|&i| {
        let e = &p.entries[i];
        e.state == State::Away && !e.map_leaving(&p.leaving) && !deferred(e, owners)
            && p.due_at(e, me)
    }));
    p.due = due;
}

impl Placer {
    /// Whether placement `i` has a picture: a solid of a map with far shapes that none of them stands
    /// for is collision alone.
    fn is_drawn(&self, i: usize) -> bool {
        let e = &self.entries[i];
        self.lods.is_empty() || !e.spec.solid || !e.is_map_file() || e.backed || e.lod_of.is_some()
    }

    /// Whether `e` may be made for a player at `me`: within its distance, or a near one ahead of them
    /// within [`EARLY`] more, well inside what the game keeps. At 40 m/s that is half a second for a
    /// piece that must stand before it is 150 m away.
    fn due_at(&self, e: &Entry, me: Vector3) -> bool {
        let d = dist(e.spec.pos, me);
        in_reach(d, e.seen_from(), false) || e.lod_of.is_none() && d <= e.seen_from() + EARLY && self.going.is_some_and(|h|
            (e.spec.pos[0] - me.x) * h[0] + (e.spec.pos[1] - me.y) * h[1] >= 0.7 * d)
    }

    /// The most entries that aren't ground whose models load at once.
    fn rest_most(&self) -> usize {
        #[cfg(windows)]
        { LOADING_REST_MOST + self.window.most - COLD_MOST }
        #[cfg(not(windows))]
        { LOADING_REST_MOST }
    }

    fn streaming_survey(&mut self, live: &[usize]) -> Admission {
        self.streaming.current.stages.time(PlacementStage::Survey, || Admission::new(&self.entries, &self.pending_deletes, live))
    }
}

/// The next seconds of the player's way that placements are ordered by.
const DUE_AHEAD: f32 = 2.0;
/// How much farther than its distance a near thing ahead is made (m): it stays from there on, as it
/// comes nearer ([`KEEP_BEYOND`] is more).
const EARLY: f32 = 20.0;
/// Solid things within this of the first half of it come before everything (m): the ground.
const GROUND_WITHIN: f32 = 90.0;

/// How far `pos` is from the way from `me` along `way`, and how far on that is (m).
fn from_way(pos: [f32; 3], me: Vector3, way: [f32; 2]) -> (f32, f32) {
    let (x, y) = (pos[0] - me.x, pos[1] - me.y);
    let long = way[0] * way[0] + way[1] * way[1];
    let t = if long > 0.0 { ((x * way[0] + y * way[1]) / long).clamp(0.0, 1.0) } else { 0.0 };
    (((x - way[0] * t).powi(2) + (y - way[1] * t).powi(2) + (pos[2] - me.z).powi(2)).sqrt(), t * long.sqrt())
}

/// What is made first: the solid ground on the player's way, then the farthest layers of far
/// placements (few, and all there is to see where nothing nearer is in yet), then the rest by how
/// close the player comes to it in the next seconds. (index, metres from the way, class.)
fn order_due(wanted: &mut [(usize, f32, u8)]) {
    wanted.sort_unstable_by(|a, b| a.2.cmp(&b.2).then(a.1.total_cmp(&b.1)).then(a.0.cmp(&b.0)));
}

fn deferred(e: &Entry, owners: &[String]) -> bool {
    e.lod_hidden || (e.is_server_prop() && owners.iter().any(|o| o == &e.owner))
}

/// Limits attempts even with a coarse timer. An indivisible game call can run long:
/// we don't interrupt it, but no further work is admitted after it crosses the deadline.
struct PrepareBudget<F> {
    spent: F,
    attempts: usize,
    limit: usize,
    reserve_first: bool,
    #[cfg(windows)]
    model_frame: bool,
}

impl<F: FnMut() -> bool> PrepareBudget<F> {
    fn new(spent: F) -> Self { Self { spent, attempts: 0, limit: ASK_A_LOOK, reserve_first: false, #[cfg(windows)] model_frame: false } }

    fn take(&mut self) -> bool {
        if !self.can_start() { return false; }
        self.attempts += 1;
        true
    }

    fn timed_out(&mut self) -> bool { (self.spent)() }

    fn can_start(&mut self) -> bool {
        self.attempts < self.limit && (self.reserve_first && self.attempts == 0 || !self.timed_out())
    }
}

impl PrepareBudget<Box<dyn FnMut() -> bool>> {
    fn live() -> Self {
        let begin = clock::now();
        let held = crate::low_fps::held();
        let left = crate::low_fps::map_work_left(begin).min(if held { crate::low_fps::MAP_SHARE_HELD } else { STREAM_SLICE });
        let mut budget = Self::new(Box::new(move || clock::since(begin) >= left));
        budget.limit = if held { STREAM_ATTEMPTS * 4 } else { STREAM_ATTEMPTS };
        budget.reserve_first = true;
        #[cfg(windows)]
        { budget.model_frame = crate::low_fps::model_prepare_frame(); }
        budget
    }
}

/// An admission slice runs on intervening frames too. An index survives only while
/// the placer says its grid/live indices are valid; all mutable verdicts are checked again.
fn advance(
    m: &Mod, p: &mut Placer, now: Instant, me: Vector3, owners: &[String],
    budget: &mut PrepareBudget<impl FnMut() -> bool>,
    prepare_solid: &mut impl FnMut(&Mod, &Spec) -> crate::own_models::SolidStatus,
) {
    // Take out the index, not the entries. Native calls can change their current states,
    // but every state change (including a new Loading entry) is reflected before returning it.
    if !world::screen_faded_in(m) { return; }
    #[cfg(windows)]
    if budget.model_frame {
        prepare_ahead(m, p, now, me, owners, budget);
        if !can_reclaim_prep_frame(crate::low_fps::model_fit_started(), budget.timed_out()) { return; }
        p.streaming.current.prep.yield_place += 1;
    }
    let mut live = std::mem::take(&mut p.live);
    let mut probes = 0;
    let mut admission = p.streaming_survey(&live);
    p.shown = admission.shown_count;
    let mut loading = std::mem::take(&mut admission.loading);
    let len = loading.len();
    // Three turns of four for the ground, so that one that can't be made yet stops neither the
    // rest of it nor the others; each lot takes turns.
    let ground: std::collections::HashSet<usize> = p.ranks[..p.rank_ground.min(p.ranks.len())].iter().copied().collect();
    loading.sort_by_key(|i| !ground.contains(i));
    let grounds = loading.iter().take_while(|i| ground.contains(i)).count();
    let mut loading_count = len;
    let loading_turns = if p.due.is_empty() { budget.limit } else { budget.limit.div_ceil(2) };
    for _ in 0..len.min(PREPARE_PROBES / 2) {
        if budget.attempts >= loading_turns || !budget.can_start() { break; }
        p.load_turn = p.load_turn.wrapping_add(1);
        let on_ground = grounds == len || grounds != 0 && p.load_turn % 4 != 3;
        let pos = if on_ground {
            let k = p.ground_from % grounds;
            p.ground_from = k + 1;
            k
        } else {
            let k = p.load_from % (len - grounds);
            p.load_from = k + 1;
            grounds + k
        };
        let i = loading[pos];
        let State::Loading(since) = p.entries[i].state else { continue; };
        let e = &p.entries[i];
        let spec = e.spec;
        if e.map_leaving(&p.leaving) || deferred(e, owners) || !p.due_at(e, me) {
            p.entries[i].reset_away();
            loading_count = loading_count.saturating_sub(1);
            maybe_unload_model(m, p, &live, spec.model, i, now);
            continue;
        }
        if e.prepare_after.is_some_and(|at| now < at) || crowded(p, &admission.asked, i, FIND_WITHIN) { continue; }
        if !budget.take() { if on_ground { p.ground_from = pos; } else { p.load_from = pos - grounds; } break; }
        p.entries[i].prepare_after = Some(now + PREPARE_RETRY);
        if p.streaming.current.stages.time(PlacementStage::Load, || world::load_model(m, spec.model)) {
            let keep = rows_kept(&p.entries[i], on_ground);
            match ask_loaded(m, p, &mut admission, i, now, since, keep, prepare_solid) {
                LoadedStep::Wait => {
                    loading_count = loading_count.saturating_sub(1);
                    maybe_unload_model(m, p, &live, spec.model, i, now);
                }
                LoadedStep::Asked => loading_count = loading_count.saturating_sub(1),
                LoadedStep::Busy => {}
            }
        } else if now.saturating_duration_since(since) > LOAD_FOR {
            m.log(&format!("map objects: [{}] {:016x} not loaded in {} s", p.entries[i].owner, spec.model, LOAD_FOR.as_secs()));
            p.entries[i].state = State::Wait(now + RETRY_AFTER);
            loading_count = loading_count.saturating_sub(1);
            maybe_unload_model(m, p, &live, spec.model, i, now);
        }
    }
    let sample = tracker_count();
    let records = p.pool_gate.read();
    let (room, pool_shut) = create_room(p, &admission, sample, records);
    let can_admit = room != 0;
    if pool_shut && !p.due.is_empty() { p.pool_gate.held(); }
    // Ground whose model isn't ready is looked at again in the next frame, not after the next look
    // ([`LOOK_EVERY`]: 20 m at 100 m/s), and the rest after what still waits for its first turn.
    let (mut again, mut later) = (Vec::new(), Vec::new());
    while can_admit && probes < PREPARE_PROBES && budget.can_start() {
        let Some(i) = p.due.pop_front() else { break; };
        probes += 1;
        let e = &p.entries[i];
        let spec = e.spec;
        if e.state != State::Away || e.map_leaving(&p.leaving) || deferred(e, owners) ||
            !p.due_at(e, me) || crowded(p, &admission.asked, i, FIND_WITHIN)
        { continue; }
        let keep = rows_kept(e, ground.contains(&i));
        if room <= keep { continue; }
        #[cfg(windows)]
        if key_pending(&e.owner, spec.model) {
            if ground.contains(&i) { again.push(i); } else { later.push(i); }
            continue;
        }
        // A full cold load queue must not block a model already prepared and
        // loaded. A speculative candidate in this lane cannot issue a load.
        let capped = loading_count >= if ground.contains(&i) { LOAD_AHEAD_MAX } else { p.rest_most() };
        // Solid candidates stream and fit in the model lane, not in the
        // placement's 128 cold-entry slots. A ready hint only schedules a
        // probe; ask_loaded still revalidates the current full receipt.
        #[cfg(windows)]
        let prepared_only = budget.reserve_first && spec.solid;
        #[cfg(not(windows))]
        let prepared_only = false;
        if capped || prepared_only {
            #[cfg(windows)]
            if spec.solid && !p.model_prep.get(&(spec.model, true)).is_some_and(|&(_, ready)| ready) {
                if ground.contains(&i) { again.push(i); } else { later.push(i); }
                continue;
            }
            if !model_loaded(m, spec.model) {
                // Still run validation for known-invalid models, so errors
                // are visible rather than forever waiting for a stream.
                if !prepared_only || capped { later.push(i); continue; }
            }
        }
        if !budget.take() { p.due.push_front(i); break; }
        let valid = p.streaming.current.stages.time(PlacementStage::Validate, ||
            (world::model_validity(m, spec.model), object_model(m, spec.model)));
        match valid {
            (Some(true), Some(true)) => {
                loading_count += 1;
                p.entries[i].state = State::Loading(now);
                if !live.contains(&i) { live.push(i); }
                p.entries[i].prepare_after = Some(now + PREPARE_RETRY);
                let loaded = if prepared_only { model_loaded(m, spec.model) }
                    else { capped || p.streaming.current.stages.time(PlacementStage::Load, || world::load_model(m, spec.model)) };
                if loaded {
                    match ask_loaded(m, p, &mut admission, i, now, now, keep, prepare_solid) {
                        LoadedStep::Wait => {
                            loading_count -= 1;
                            maybe_unload_model(m, p, &live, spec.model, i, now);
                        }
                        LoadedStep::Asked => loading_count -= 1,
                        LoadedStep::Busy if capped || prepared_only => {
                            p.entries[i].reset_away();
                            loading_count -= 1;
                            if let Some(last) = live.iter().rposition(|&j| j == i) { live.swap_remove(last); }
                        }
                        LoadedStep::Busy => {}
                    }
                } else if prepared_only {
                    p.entries[i].reset_away();
                    loading_count -= 1;
                    if let Some(last) = live.iter().rposition(|&j| j == i) { live.swap_remove(last); }
                }
            }
            (Some(false), _) => {
                m.log(&format!("map objects: [{}] the game has no model {:016x}", p.entries[i].owner, spec.model));
                p.entries[i].state = State::Refused;
            }
            (_, Some(false)) => {
                m.log(&format!("map objects: [{}] {:016x} is a person's or a car's model, not an object's", p.entries[i].owner, spec.model));
                p.entries[i].state = State::Refused;
            }
            _ => {
                p.entries[i].state = State::Wait(now + RETRY_AFTER);
                if !live.contains(&i) { live.push(i); }
            }
        }
    }
    for i in again.into_iter().rev() { p.due.push_front(i); }
    p.due.extend(later);
    // The release lane recycles a row; 1,000 candidates with 300 free rows do
    // not mean 700 are blocked. Only a shut gate blocks entries right now.
    let sample = if admission.asked.is_empty() { sample } else { tracker_count() };
    p.tracker_room_now = sample.map(tracker_room);
    p.loading_models = loading_count;
    let waiting = p.due.len().saturating_add(loading_count);
    let (rows, world) = admission_gates(p, &admission, sample);
    p.waiting_rows = if rows == 0 { waiting } else { 0 };
    p.waiting_world_cap = if world == 0 { waiting } else { 0 };
    if budget.timed_out() && waiting != 0 {
        crate::low_fps::prepare_budget_hit();
    }
    crate::low_fps::note_map_over_budget(m);
    let in_flight = creates_in_flight(p, &admission);
    let (released, shown, _) = (p.pool_gate.log_due(now)).then(|| row_counts(p)).unwrap_or_default();
    p.pool_gate.log(m, now, || (released + shown, in_flight));
    p.live = live;
}

/// Creates sent whose objects (and side records) may not show yet: asked, and given up on but
/// maybe still coming.
fn creates_in_flight(p: &Placer, admission: &Admission) -> usize {
    admission.asked.len().saturating_add(p.late.len())
}

/// [`admission_room`], also within the side-record pool's room (`records`); and whether the pool
/// alone is what shut it. With every live object holding a record, this is the map's effective
/// cap: never more live objects than the pool has headroom for, whatever [`RELEASED_MAX`] says.
fn create_room(p: &Placer, admission: &Admission, sample: Option<TrackerCount>, records: Option<(u32, u32)>) -> (usize, bool) {
    let room = admission_room(p, admission, sample);
    let pool = pool_room(records, creates_in_flight(p, admission));
    (room.min(pool), room != 0 && pool == 0)
}

fn admission_room(p: &Placer, admission: &Admission, sample: Option<TrackerCount>) -> usize {
    // Keep the same conservative admission (including deletes and in-flight creates).
    let pending = admission.asked.len().saturating_add(p.late.len());
    let occupied = admission.shown.len().saturating_add(admission.doomed.len());
    if p.release_mode == Some(true) {
        released_admission(sample, occupied, pending)
    } else {
        row_room(sample, occupied, pending)
    }
}

fn admission_gates(p: &Placer, admission: &Admission, sample: Option<TrackerCount>) -> (usize, usize) {
    let pending = admission.asked.len().saturating_add(p.late.len());
    let occupied = admission.shown.len().saturating_add(admission.doomed.len()).saturating_add(pending);
    let release = p.release_mode == Some(true);
    let rows = match sample {
        Some(t) => tracker_room(t).saturating_sub(pending),
        None if !release => FALLBACK_MAX.saturating_sub(occupied),
        None => 0,
    };
    (rows, (if release { RELEASED_MAX } else { SHOWN_MAX }).saturating_sub(occupied))
}

fn model_loaded(m: &Mod, model: u64) -> bool {
    m.call(n::HAS_MODEL_LOADED, &Args::new().u64(model)).is_some_and(|r| r.bool())
}

#[cfg(windows)]
fn can_reclaim_prep_frame(fitted_or_installed: bool, frame_spent: bool) -> bool {
    !fitted_or_installed && !frame_spent
}

#[cfg(windows)]
fn prep_budget_allows(tried: u32, elapsed: Duration, frame_spent: bool, slice: Duration) -> bool {
    // The first model of a model frame is the frame's own, as placement's first attempt is
    // (`reserve_first`): the 4 ms runs from the start of sixm's whole tick, and with a large
    // world the parts before this one spend it every frame. Without the floor no model was ever
    // asked for again or fitted, so no solid model got collision (the ground stayed open).
    tried < 24 && elapsed < slice && (!frame_spent || tried == 0)
}

#[cfg(all(windows, test))]
#[test]
fn prep_batch_uses_spare_time_and_keeps_one_model_for_a_spent_frame() {
    assert!((0..24).all(|n| prep_budget_allows(n, Duration::from_micros(42 * u64::from(n)), false, AHEAD_SLICE)));
    assert!(!prep_budget_allows(24, Duration::ZERO, false, AHEAD_SLICE_FAST));
    assert!(!prep_budget_allows(0, Duration::from_millis(1), false, AHEAD_SLICE));
    // A spent frame still takes its one reserved model, within the slice, and no second.
    assert!(prep_budget_allows(0, Duration::ZERO, true, AHEAD_SLICE));
    assert!(!prep_budget_allows(1, Duration::ZERO, true, AHEAD_SLICE_FAST));
    assert!(!prep_budget_allows(0, AHEAD_SLICE, true, AHEAD_SLICE));
}

#[cfg(all(windows, test))]
#[test]
fn more_models_are_asked_for_at_once_while_they_come_quickly() {
    let run = |w: &mut Window, from: Instant, took: u64, n: u32| {
        for k in 0..n { w.came(Duration::from_millis(took), from + Duration::from_millis(20) * k); }
        from + Duration::from_millis(20) * n
    };
    let mut w = Window::new();
    let t = run(&mut w, clock::now(), 500, 200);
    assert_eq!(w.most, COLD_MOST, "neither quick nor slow: as it was");
    let t = run(&mut w, t, 200, 60);
    assert!((COLD_MOST + 16..COLD_MOST_FAST).contains(&w.most), "{}", w.most);
    let t = run(&mut w, t, 200, 2000);
    assert_eq!(w.most, COLD_MOST_FAST);
    run(&mut w, t, 900, 200);
    assert_eq!(w.most, COLD_MOST, "a long queue makes the ground wait: back to the least");
}

/// A tick whose 4 ms the rest of sixm always spends first (a full-detail city) still moves its
/// models on: one per model frame, so a model asked for is fitted on a later frame.
#[cfg(all(windows, test))]
#[test]
fn model_prep_moves_on_when_every_frame_starts_spent() {
    let mut tried_over_frames = 0;
    for _frame in 0..100 {
        let mut tried = 0;
        while prep_budget_allows(tried, Duration::ZERO, true, AHEAD_SLICE) { tried += 1; }
        tried_over_frames += tried;
    }
    assert_eq!(tried_over_frames, 100);
}

/// Dedicated game-thread model frame. The bounded windows rotate past slow keys,
/// and every other probe is a forward cell candidate when one is available.
/// Warm requests are owned by the existing bounded unload/expiry path.
#[cfg(windows)]
fn prepare_ahead(
    m: &Mod, p: &mut Placer, now: Instant, me: Vector3, owners: &[String],
    budget: &mut PrepareBudget<impl FnMut() -> bool>,
) {
    use crate::own_models::SolidStatus;
    let started = clock::now();
    let mut sample = PrepSample { calls: 1, ..PrepSample::default() };
    let built_before = crate::own_models::collision_builds();
    // What isn't in the game yet, the ground first ([`refresh_rank`]).
    let open: Vec<(usize, bool)> = p.ranks.iter().enumerate()
        .filter(|&(_, &i)| matches!(p.entries[i].state, State::Away | State::Loading(_)))
        // The farthest shapes are few, and all there is to see of what nothing nearer shows yet.
        .map(|(n, &i)| (i, n < p.rank_ground || p.entries[i].layer >= 2)).collect();
    let rank_n = open.len();
    // What has come in is no longer on its way, though nothing here may look at it again (the player
    // turned round): it must not hold the others up until its time is over.
    let mut polls = 0;
    for (&model, t) in p.warm.iter_mut().filter(|(_, t)| !t.ready && !t.arrived) {
        if polls >= WARM_POLLS { break; }
        if now.saturating_duration_since(t.asked_at) < WARM_POLL_EVERY { continue; }
        polls += 1;
        t.asked_at = now;
        t.arrived = model_loaded(m, model);
        if t.arrived { sample.came(&mut p.window, now, t.begun); }
    }
    let mut cold = p.warm.values().filter(|t| !t.ready && !t.arrived).count();
    let mut ahead = Vec::with_capacity(PREFETCH_MOST);
    let mut speed = 0.0;
    if let Some(v) = world::player_motion(m) {
        speed = v.x.hypot(v.y);
        ahead.extend(coming(p, me, v));
    }
    let mut seen = std::collections::HashSet::new();
    let mut near_walked = 0;
    let prefix = open.iter().take_while(|o| o.1).count().clamp(12, 48).min(rank_n);
    // Revisit the head as soon as a model streams in, then advance a bounded
    // cursor through the rest. One in four probes looks ahead, one in two at speed, where what
    // isn't ready by the time it comes in reach is late.
    let (every, slice) = if crate::low_fps::held() { (4, AHEAD_SLICE_HELD) } else if speed >= crate::area_reach::FAST { (2, AHEAD_SLICE_FAST) } else { (4, AHEAD_SLICE) };
    for probe in 0..192 {
        if !prep_budget_allows(sample.tried, clock::since(started), budget.timed_out(), slice) {
            sample.budget += 1;
            break;
        }
        let tail = rank_n - prefix;
        let early = probe % every == every - 1 && probe / every < ahead.len();
        let (i, ground) = if early {
            // Within the limit for what isn't ground yet: the game loads in the order asked, and a long
            // queue makes what is ground by then wait (simulator: 101 models deep, more ground late).
            (ahead[probe / every].0, false)
        } else {
            if near_walked >= rank_n { continue; }
            let n = near_walked;
            near_walked += 1;
            if n < prefix { open[n] }
            else { open[prefix + p.prep_from.wrapping_add(n - prefix) % tail] }
        };
        sample.scanned += 1;
        let e = &p.entries[i];
        if !matches!(e.state, State::Away | State::Loading(_)) || e.map_leaving(&p.leaving) || deferred(e, owners) { continue; }
        let spec = e.spec;
        let key = (spec.model, spec.solid);
        if !seen.insert(key) { continue; }
        if p.model_prep.get(&key).is_some_and(|&(retry, _)| retry > now) { sample.cooldown += 1; continue; }
        if key_pending(&e.owner, spec.model) { sample.key += 1; continue; }
        let warm = p.warm.contains_key(&spec.model);
        let loaded = crate::low_fps::span("map_objects/model_stream_poll", || model_loaded(m, spec.model));
        if !loaded && !warm && (p.warm.len() >= WARM_MAX || !ground && cold >= p.window.most) {
            // A full request window cannot hide an already-loaded model.
            sample.full += 1;
            continue;
        }
        sample.tried += 1;
        if p.model_prep.len() >= 8192 && !p.model_prep.contains_key(&key) { p.model_prep.clear(); }
        if !loaded {
            // Do not repeatedly submit a request that's already in flight.
            if !warm {
                // Don't re-pin this model ahead of its pending release.
                if p.pending_unloads.iter().any(|u| u.model == spec.model) { continue; }
                let valid = crate::low_fps::span("map_objects/model_stream_validate", ||
                    (world::model_validity(m, spec.model), object_model(m, spec.model)));
                if valid.0 == Some(false) || valid.1 == Some(false) {
                    sample.invalid += 1;
                    // Preserve the placement lane's existing validation and
                    // report the refusal there, without a model load.
                    p.model_prep.insert(key, (now + WARM_FOR, true));
                    continue;
                }
                if valid != (Some(true), Some(true)) {
                    sample.invalid += 1;
                    p.model_prep.insert(key, (now + PREPARE_RETRY, false));
                    continue;
                }
                // Even an uncertain native may have submitted the request.
                if !admit_warm(&mut p.warm, spec.model, WarmTicket::new(e, now)) { continue; }
                crate::low_fps::span("map_objects/model_stream_request", ||
                    m.call(n::REQUEST_MODEL, &Args::new().u64(spec.model)));
                sample.requested += 1;
                cold += 1;
            }
            sample.stream += 1;
            p.model_prep.insert(key, (now + PREPARE_RETRY, false));
            continue;
        }
        if let Some(t) = p.warm.get_mut(&spec.model).filter(|t| !t.arrived) {
            t.arrived = true;
            cold = cold.saturating_sub(1);
            sample.came(&mut p.window, now, t.begun);
        }
        crate::low_fps::note_model_fit_started();
        let outcome = crate::low_fps::span("map_objects/model_prepare_ahead", || prepare_model(m, &spec, true));
        let ready = match outcome {
            SolidStatus::FitPending => { sample.fit += 1; false }
            SolidStatus::Pending => { sample.collision += 1; false }
            SolidStatus::RefusedPlacement => { sample.key += 1; false }
            _ => true,
        };
        let previous = p.model_prep.get(&key).is_some_and(|&(_, r)| r);
        if ready {
            sample.finished += 1;
            if !previous {
                p.streaming.current.models_prepared = p.streaming.current.models_prepared.saturating_add(1);
                // Held until its turn to be made, or until it comes in reach: let go before, the
                // game would load it a second time. The table is large enough for as many as the
                // game loads in that time ([`WARM_MAX`]).
                if let Some(ticket) = p.warm.get_mut(&spec.model) {
                    ticket.ready = true;
                    ticket.until = now + WARM_FOR;
                }
            }
        }
        p.model_prep.insert(key, (now + if ready { WARM_FOR } else { PREPARE_RETRY }, ready));
    }
    p.prep_from = p.prep_from.wrapping_add(near_walked.saturating_sub(prefix).max(1));
    let built = crate::own_models::collision_builds().saturating_sub(built_before);
    p.streaming.current.models_built = p.streaming.current.models_built.saturating_add(built);
    p.streaming.current.prep.merge(sample);
}

/// How long before a near placement comes in reach its model is asked for and fitted, and the most
/// of them at once.
#[cfg(windows)]
const PREFETCH_AHEAD: f32 = 3.0;
#[cfg(windows)]
const PREFETCH_MOST: usize = 96;

/// The placements out of reach now that a player moving at `v` comes in reach of within
/// [`PREFETCH_AHEAD`], the first of them first; before them all the solids it passes within
/// [`GROUND_WITHIN`] (told by the flag). The game loads in the order asked, some 60 models a second: at
/// 100 m/s over a dense city solids beside the road waited behind scenery 250 m to the side.
#[cfg(windows)]
fn coming(p: &Placer, me: Vector3, v: Vector3) -> Vec<(usize, bool)> {
    let speed = v.x.hypot(v.y);
    if !(4.0..1000.0).contains(&speed) { return Vec::new(); }
    let (dx, dy) = (v.x / speed, v.y / speed);
    let far = speed * PREFETCH_AHEAD;
    let reach = p.reach - KEEP_BEYOND;
    let (ex, ey) = (me.x + dx * far, me.y + dy * far);
    let low = cell_of([me.x.min(ex) - reach, me.y.min(ey) - reach, 0.0]);
    let high = cell_of([me.x.max(ex) + reach, me.y.max(ey) + reach, 0.0]);
    let mut out: Vec<(bool, f32, usize)> = Vec::new();
    for x in low.0..=high.0 {
        for y in low.1..=high.1 {
            for &i in p.grid.get(&(x, y)).into_iter().flatten() {
                let e = &p.entries[i as usize];
                let (rx, ry, rz) = (e.spec.pos[0] - me.x, e.spec.pos[1] - me.y, e.spec.pos[2] - me.z);
                // They are made from there on ([`Placer::due_at`]).
                let r = e.spec.distance + EARLY;
                // Where the way enters the ball of its reach, metres on.
                let along = rx * dx + ry * dy;
                let aside = rx * rx + ry * ry + rz * rz - along * along;
                let half = r * r - aside;
                if half <= 0.0 { continue; }
                let enters = along - half.sqrt();
                // Collision takes longer to make than a drawn shape: a solid has a second's start.
                if enters > 0.0 && enters <= far {
                    let ground = e.spec.solid && aside <= GROUND_WITHIN * GROUND_WITHIN;
                    out.push((ground, enters - if e.spec.solid { speed } else { 0.0 }, i as usize));
                }
            }
        }
    }
    out.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
    out.truncate(PREFETCH_MOST);
    out.into_iter().map(|(ground, _, i)| (i, ground)).collect()
}

#[cfg(windows)]
fn publish_fit_priority(
    m: &Mod, p: &mut Placer, me: Vector3, look: &[usize], owners: &[String],
) {
    let Some(v) = world::player_motion(m) else { return; };
    let speed = v.x.hypot(v.y);
    let score = |pos: [f32; 3]| {
        let ahead = if speed.is_finite() && speed >= 4.0 {
            ((pos[0] - me.x) * (v.x / speed) + (pos[1] - me.y) * (v.y / speed)).max(0.0).min(CELL)
        } else { 0.0 };
        dist(pos, me) - 0.25 * ahead
    };
    let mut due = look.iter().copied().filter(|&i| matches!(p.entries[i].state, State::Loading(_)))
        .take(FIT_NEAR / 2).chain(p.due.iter().copied()).take(FIT_NEAR)
        .filter(|&i| {
            let e = &p.entries[i];
            !e.map_leaving(&p.leaving) && !deferred(e, owners) && p.due_at(e, me)
        })
        .map(|i| (p.entries[i].spec.model, score(p.entries[i].spec.pos)))
        .collect::<Vec<_>>();
    let mut ahead: Vec<(u64, f32)> = coming(p, me, v).into_iter().map(|(i, _)| &p.entries[i])
        .filter(|e| !e.map_leaving(&p.leaving) && !deferred(e, owners) && e.state == State::Away)
        .map(|e| (e.spec.model, score(e.spec.pos))).collect();
    let keys = fit_priority(&mut due, &mut ahead);
    crate::own_models::priority_fits(&keys);

}

#[cfg(windows)]
struct WarmTicket {
    // A source placement, not a mutable entry index.
    source: Option<(String, u64)>,
    pos: [f32; 3],
    reach: f32,
    until: Instant,
    ready: bool,
    /// The game has loaded it: no longer on its way, whether or not anything still wants it.
    arrived: bool,
    asked_at: Instant,
    begun: Instant,
    obsolete: bool,
}

#[cfg(windows)]
impl WarmTicket {
    fn new(e: &Entry, now: Instant) -> Self {
        Self {
            source: e.map_generation().map(|generation| (e.owner.clone(), generation)),
            pos: e.spec.pos,
            // Account for forward-cell prefetch and boundary hysteresis.
            reach: e.spec.distance + CELL * 3.0 + KEEP_BEYOND,
            until: now + WARM_FOR,
            ready: false,
            arrived: false,
            asked_at: now,
            begun: now,
            obsolete: false,
        }
    }

    #[cfg(test)]
    fn test(until: Instant) -> Self {
        Self { source: None, pos: [0.0; 3], reach: CELL, until, ready: false, arrived: false, asked_at: until - WARM_FOR, begun: until - WARM_FOR, obsolete: false }
    }
}

#[cfg(windows)]
fn admit_warm(warm: &mut std::collections::HashMap<u64, WarmTicket>, key: u64, ticket: WarmTicket) -> bool {
    if warm.len() >= WARM_MAX || warm.contains_key(&key) { return false; }
    warm.insert(key, ticket);
    true
}

#[cfg(windows)]
fn expire_warm(p: &mut Placer, now: Instant) {
    // Independent of prep/placement eligibility and the title's stream status.
    // The table is capped; at most WARM_RETIRE_A_FRAME releases are queued.
    let me = p.rank_at.map(|(at, _)| at);
    let mut dropped = 0;
    p.warm.retain(|&key, ticket| {
        ticket.obsolete |= ticket.source.as_ref().is_some_and(|(owner, generation)| leaves(&p.leaving, owner, *generation))
            || me.is_some_and(|me| dist(ticket.pos, me) > ticket.reach);
        if dropped >= WARM_RETIRE_A_FRAME || (now < ticket.until && !ticket.obsolete) { return true; }
        dropped += 1;
        let timed_out = !ticket.ready && !ticket.obsolete;
        if timed_out { p.streaming.current.prep.expired += 1; }
        else { p.streaming.current.prep.retired += 1; }
        for solid in [false, true] {
            if let Some((retry, _)) = p.model_prep.get_mut(&(key, solid)) {
                *retry = if timed_out { now + WARM_RETRY } else { now };
            }
        }
        queue_unload(&mut p.pending_unloads, key, now);
        false
    });
}

#[cfg(windows)]
fn fit_priority(due: &mut [(u64, f32)], ahead: &mut [(u64, f32)]) -> Vec<u64> {
    let mut seen = std::collections::HashSet::new();
    for list in [&mut *due, &mut *ahead] {
        list.sort_unstable_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    }
    // Give the nearby queue first choice and three out of four probes without
    // allowing a dense current cell to indefinitely starve the forward corridor.
    let mut keys = Vec::new();
    let mut ahead = ahead.iter().filter(|&&(key, _)| !due.iter().any(|&(k, _)| k == key));
    for chunk in due[..due.len().min(FIT_NEAR)].chunks(3) {
        keys.extend(chunk.iter().filter_map(|&(key, _)| seen.insert(key).then_some(key)));
        if let Some(key) = ahead.find_map(|&(key, _)| seen.insert(key).then_some(key)) { keys.push(key); }
    }
    keys.extend(ahead.filter_map(|&(key, _)| seen.insert(key).then_some(key)));
    keys
}

#[cfg(test)]
mod schedule_tests {
    use super::*;

    #[test]
    fn a_burst_of_300_never_starts_more_work_after_the_time_slice() {
        let elapsed = std::cell::Cell::new(Duration::ZERO);
        let mut waiting = 300;
        let mut ticks = 0;
        while waiting > 0 {
            ticks += 1;
            assert!(ticks <= 150);
            elapsed.set(Duration::ZERO);
            let mut budget = PrepareBudget::new(|| elapsed.get() >= STREAM_SLICE);
            while waiting > 0 && budget.take() {
                elapsed.set(elapsed.get() + STREAM_SLICE / 4);
                waiting -= 1;
            }
            assert_eq!(elapsed.get(), STREAM_SLICE);
            assert_eq!(budget.attempts, 4);
        }
        assert_eq!(ticks, 75);
    }

    #[cfg(windows)]
    #[test]
    fn nearer_fits_first_and_forward_cells_stay_bounded() {
        let mut due = [(4, 60.0), (2, 20.0), (1, 10.0), (3, 30.0)];
        let mut ahead = [(2, 0.0), (5, 19.0), (6, 50.0)];
        assert_eq!(fit_priority(&mut due, &mut ahead), [1, 2, 3, 5, 4, 6]);
        let me = v3([0.0, 0.0, 0.0]);
        let mut p = Placer::default();
        for (x, y) in [(100.0, 0.0), (250.0, 0.0), (400.0, 100.0), (320.0, 190.0), (700.0, 0.0), (-250.0, 0.0)] {
            p.entries.push(Entry::new("m".into(), Origin::MapFile { generation: 1 },
                Spec { model: 1, pos: [x, y, 0.0], rotation: [0.0; 3], solid: true, frozen: true, distance: 195.0 }));
        }
        index(&mut p);
        assert!(coming(&p, me, v3([0.0; 3])).is_empty());
        assert!(coming(&p, me, v3([f32::NAN, 0.0, 0.0])).is_empty() && coming(&p, me, v3([10_000.0, 0.0, 0.0])).is_empty());
        // At 100 m/s: what comes in reach in 3 s, in that order; not what is in reach, behind or later.
        assert_eq!(coming(&p, me, v3([100.0, 0.0, 0.0])), [(1, true), (2, false), (3, false)]);
        assert_eq!(coming(&p, me, v3([20.0, 0.0, 0.0])), [(1, true)]);
        // Scenery that comes in reach first is asked for after the solids beside the way.
        p.entries[1].spec.solid = false;
        p.entries[2].spec.pos[1] = 80.0;
        assert_eq!(coming(&p, me, v3([100.0, 0.0, 0.0])), [(2, true), (1, false), (3, false)]);
    }

    #[cfg(windows)]
    #[test]
    fn warm_models_have_a_release_even_if_a_stop_has_no_next_tick() {
        let now = Instant::now();
        let mut p = Placer::default();
        assert!(admit_warm(&mut p.warm, 7, WarmTicket::test(now)));
        assert!(admit_warm(&mut p.warm, 8, WarmTicket::test(now + WARM_FOR)));
        assert!(model_in_use(&p, 8, None));
        expire_warm(&mut p, now);
        assert_eq!(p.warm.len(), 1);
        assert_eq!(p.pending_unloads[0].model, 7);
        let cleanup = take_all_for_cleanup(&mut p, now);
        assert!(p.warm.is_empty());
        assert_eq!(cleanup.unloads.iter().map(|u| u.model).collect::<Vec<_>>(), [7, 8]);
        assert!(cleanup.deletes.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn never_completing_tickets_recover_across_multiple_saturated_windows() {
        let start = Instant::now();
        let mut p = Placer::default();
        for wave in 0..3 {
            let now = start + WARM_FOR * wave * 2;
            let first = u64::from(wave) * WARM_MAX as u64;
            for key in first..first + WARM_MAX as u64 {
                assert!(admit_warm(&mut p.warm, key, WarmTicket::test(now + WARM_FOR)));
                p.model_prep.insert((key, true), (now, false));
            }
            assert!(!admit_warm(&mut p.warm, u64::MAX, WarmTicket::test(now + WARM_FOR)));
            expire_warm(&mut p, now + WARM_FOR - Duration::from_millis(1));
            assert_eq!(p.warm.len(), WARM_MAX);
            assert!(can_reclaim_prep_frame(false, false), "full with no fit leaves placement available");
            assert!(!can_reclaim_prep_frame(true, false));
            assert!(!can_reclaim_prep_frame(false, true));
            let expired = now + WARM_FOR;
            for _ in 0..WARM_MAX.div_ceil(WARM_RETIRE_A_FRAME) {
                let before = p.warm.len();
                expire_warm(&mut p, expired);
                assert_eq!(p.warm.len(), before.saturating_sub(WARM_RETIRE_A_FRAME));
            }
            assert!(p.warm.is_empty());
            assert_eq!(p.pending_unloads.len(), WARM_MAX);
            assert_eq!(p.model_prep[&(first, true)], (expired + WARM_RETRY, false));
            p.pending_unloads.clear(); // the mock title acknowledged releases
        }
        assert_eq!(p.streaming.current.prep.expired, 3 * WARM_MAX as u32);
    }

    #[cfg(windows)]
    #[test]
    fn obsolete_tickets_retire_before_the_deadline() {
        let now = Instant::now();
        let mut p = Placer::default();
        for (key, source, pos) in [
            (1, Some(("pack".into(), 1)), [0.0; 3]),
            (2, Some(("pack".into(), 2)), [0.0; 3]),
            (3, None, [CELL * 2.0, 0.0, 0.0]),
        ] {
            let ticket = WarmTicket { source, pos, ..WarmTicket::test(now + WARM_FOR) };
            assert!(admit_warm(&mut p.warm, key, ticket));
        }
        p.leaving.push(("pack".into(), 1));
        p.rank_at = Some((v3([0.0; 3]), None));
        expire_warm(&mut p, now);
        assert_eq!(p.warm.keys().copied().collect::<Vec<_>>(), [2]);
        assert_eq!(p.streaming.current.prep.retired, 2);
        assert_eq!(p.streaming.current.prep.expired, 0);
    }

}

fn format_status(p: &Placer) -> String {
    // entries, shown, loading, asked, waiting, refused, hides, solid_pending, solid_refused, lost
    let mut by: std::collections::BTreeMap<&str, [usize; 10]> = Default::default();
    for h in &p.hides {
        by.entry(h.owner.as_str()).or_default()[6] += usize::from(h.made.is_some());
    }
    for e in &p.entries {
        let c = by.entry(e.owner.as_str()).or_default();
        c[0] += 1;
        match e.solid_state {
            SolidState::Pending => c[7] += 1,
            SolidState::Refused => c[8] += 1,
            SolidState::NotRequested | SolidState::Ready => {}
        }
        c[match e.state {
            State::Shown { .. } | State::Released { .. } => 1,
            State::Loading(_) => 2,
            State::Asked(_) => 3,
            State::Wait(_) => 4,
            State::Refused => 5,
            State::Lost => 9,
            State::Away => continue,
        }] += 1;
    }
    if by.is_empty() {
        return "map objects: none".to_owned();
    }
    by.iter()
        .map(|(o, c)| {
            let solid_note = if c[7] > 0 || c[8] > 0 {
                format!(" ({} solid pending, {} solid refused)", c[7], c[8])
            } else {
                String::new()
            };
            format!(
                "map objects: [{o}] {} entries, {} in the game, {} loading, {} asked for, {} waiting, {} refused{solid_note}, {} lost; {} hides in the game",
                c[0], c[1], c[2], c[3], c[4], c[5], c[9], c[6]
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// How many solid things within `near` m of `at`, close enough to be made for a player there, are
/// not standing in the game yet. Not those it can't make: nobody waits for them.
pub(crate) fn to_come(at: [f32; 3], near: f32) -> usize {
    let at = Vector3::new(at[0], at[1], at[2]);
    with(|p| p.entries.iter().filter(|e| {
        let d = dist(e.spec.pos, at);
        e.spec.solid && d <= near && d <= e.spec.distance && match e.state {
            State::Away | State::Wait(_) | State::Loading(_) | State::Asked(_) => true,
            State::Shown { solid, .. } => solid != Some(true),
            State::Released { .. } | State::Lost | State::Refused => false,
        }
    }).count())
}

/// The solids [`to_come`] counts over, by where they are, for the log of the way in.
pub(crate) fn solids_near(at: [f32; 3], near: f32) -> String {
    let at = Vector3::new(at[0], at[1], at[2]);
    let mut n = [0usize; 6];
    with(|p| for e in &p.entries {
        let d = dist(e.spec.pos, at);
        if !e.spec.solid || d > near || d > e.spec.distance { continue; }
        n[match e.state {
            State::Shown { solid: Some(true), .. } | State::Released { .. } => 0,
            State::Shown { .. } => 1,
            State::Asked(_) => 2,
            State::Loading(_) => 3,
            State::Away | State::Wait(_) => 4,
            State::Lost | State::Refused => 5,
        }] += 1;
    });
    let names = ["in", "not solid yet", "asked", "loading", "away", "refused"];
    n.iter().zip(names).filter(|(n, _)| **n > 0).map(|(n, name)| format!("{n} {name}")).collect::<Vec<_>>().join(", ")
}

/// The highest placement of a solid thing within `near` m of `at`, seen from above.
pub(crate) fn height_near(at: [f32; 3], near: f32) -> Option<f32> {
    with(|p| p.entries.iter()
        .filter(|e| e.spec.solid && (e.spec.pos[0] - at[0]).hypot(e.spec.pos[1] - at[1]) <= near)
        .map(|e| e.spec.pos[2])
        .max_by(f32::total_cmp))
}

/// What `mod sixm maps` shows: entries and objects in the game, by resource.
pub fn status() -> String {
    with(|p| format_status(p))
}

#[derive(Clone, Copy, Debug)]
struct PendingDelete {
    guid: Guid,
    model: u64,
    queued_at: Instant,
    last_ask: Option<Instant>,
    cooldown_until: Option<Instant>,
    next_try: Instant,
    ask_attempts: u8,
    fail_attempts: u8,
    logged_stuck: bool,
    /// Position guard for a formerly released entity, even after successful regrab.
    expected: Option<[f32; 3]>,
    regrabbed: bool,
    identity_rejected: bool,
    /// The object was regrabbed to move it ([`Entry::regrab_held`]): a regrab in flight until
    /// the delete is confirmed.
    holds_regrab: bool,
}

impl PendingDelete {
    fn new(guid: Guid, model: u64, now: Instant) -> Self {
        Self { guid, model, queued_at: now, last_ask: None, cooldown_until: None, next_try: now, ask_attempts: 0, fail_attempts: 0, logged_stuck: false,
            expected: None, regrabbed: false, identity_rejected: false, holds_regrab: false }
    }
    fn total_attempts(&self) -> u8 { self.ask_attempts.saturating_add(self.fail_attempts) }
}

fn entry_delete(e: &Entry, guid: Guid, now: Instant) -> PendingDelete {
    let mut pd = delete_for_state(e.state, e.spec, guid, now);
    if matches!(e.state, State::Released { .. })
        && let Some(pos) = e.released_pos
    {
        pd.expected = Some(pos);
    }
    pd.holds_regrab = e.regrab_held;
    pd
}

/// Where `e`'s released object stands: where it was last moved, else its place and what
/// `prop.offset` moved a server prop by. It is known again by that place.
fn stands_at(offsets: &std::collections::HashMap<u64, VisualOffset>, e: &Entry) -> [f32; 3] {
    let at = e.spec.pos;
    e.released_pos.unwrap_or_else(|| e.server_id().and_then(|id| offsets.get(&id))
        .map_or(at, |off| [at[0] + off.pos[0], at[1] + off.pos[1], at[2] + off.pos[2]]))
}

fn delete_for_state(state: State, spec: Spec, guid: Guid, now: Instant) -> PendingDelete {
    let mut pd = PendingDelete::new(guid, spec.model, now);
    if matches!(state, State::Released { .. }) {
        pd.expected = Some(spec.pos);
    }
    pd
}

fn delete_cooldown_rem(pd: &PendingDelete, now: Instant) -> Duration {
    match (pd.cooldown_until, pd.last_ask) {
        (Some(until), _) => until.saturating_duration_since(now),
        (None, Some(t)) => world::DeleteLedger::AGAIN_AFTER.saturating_sub(now.saturating_duration_since(t)),
        (None, None) => Duration::ZERO,
    }
}

fn cleanup_retry_delay(attempts: u8) -> Duration {
    CLEANUP_RETRY_AFTER.saturating_mul(1u32 << u32::from(attempts.saturating_sub(1).min(3))).min(DELETE_FAIL_RETRY_MAX)
}

#[derive(Clone, Copy, Debug)]
struct PendingUnhide { spec: HideSpec, queued_at: Instant, next_try: Instant, attempts: u8, logged_stuck: bool }

impl PendingUnhide {
    fn new(spec: HideSpec, now: Instant) -> Self { Self { spec, queued_at: now, next_try: now, attempts: 0, logged_stuck: false } }
    fn failed_once(spec: HideSpec, now: Instant) -> Self { Self { spec, queued_at: now, next_try: now + CLEANUP_RETRY_AFTER, attempts: 1, logged_stuck: false } }
}

#[derive(Clone, Copy, Debug)]
struct PendingUnload { model: u64, queued_at: Instant, next_try: Instant, attempts: u8, logged_stuck: bool }

impl PendingUnload {
    fn new(model: u64, now: Instant) -> Self { Self { model, queued_at: now, next_try: now, attempts: 0, logged_stuck: false } }
    fn failed_once(model: u64, now: Instant) -> Self { Self { model, queued_at: now, next_try: now + CLEANUP_RETRY_AFTER, attempts: 1, logged_stuck: false } }
}

fn maybe_unload_model(m: &Mod, p: &mut Placer, look: &[usize], model: u64, skip: usize, now: Instant) {
    #[cfg(windows)]
    if p.warm.contains_key(&model) { return; }
    if model_in_use_in(&p.entries, look, model, Some(skip)) { return; }
    p.unprepared(model);
    if !unload_model(m, model) {
        push_pending_unload(&mut p.pending_unloads, PendingUnload::failed_once(model, now));
    }
}

/// Process-instance identity (PID + OS process creation stamp) so a ledger from an
/// earlier process cannot match after PID reuse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ProcessInstance {
    pid: u32,
    created: u64,
}

#[cfg(any(target_os = "linux", test))]
fn parse_linux_proc_stat_starttime(stat: &str) -> Option<u64> {
    let after_comm = stat.rsplit_once(')')?.1;
    after_comm
        .split_whitespace()
        .nth(19)?
        .parse::<u64>()
        .ok()
        .filter(|&t| t != 0)
}

#[cfg(windows)]
fn current_process_created() -> Option<u64> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let mut created = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let mut exit = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let mut kernel = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let mut user = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let ok = unsafe {
        GetProcessTimes(GetCurrentProcess(), &mut created, &mut exit, &mut kernel, &mut user)
    };
    if ok == 0 {
        return None;
    }
    let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    (ticks != 0).then_some(ticks)
}

#[cfg(target_os = "linux")]
fn current_process_created() -> Option<u64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    parse_linux_proc_stat_starttime(&stat)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn current_process_created() -> Option<u64> {
    None
}

fn current_process_instance() -> Option<ProcessInstance> {
    let pid = std::process::id();
    if pid == 0 {
        return None;
    }
    let created = current_process_created()?;
    (created != 0).then_some(ProcessInstance { pid, created })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LedgerJobKind {
    Read,
    Write,
    Unlink,
}

enum LedgerOp {
    Read {
        path: std::path::PathBuf,
        proc_id: ProcessInstance,
        unlink_on_load: bool,
    },
    Write {
        path: std::path::PathBuf,
        proc_id: ProcessInstance,
        ledger: CleanupLedger,
        revision: u64,
    },
    Unlink {
        path: std::path::PathBuf,
    },
}

enum BgLedgerOutcome {
    /// File read & parsed for `proc_id`; `unlinked` is false if deferred or canceled before unlink.
    Loaded { ledger: CleanupLedger, unlinked: bool },
    NotFound,
    /// Oversized or invalid UTF-8; unlinked on the background worker.
    Corrupt(&'static str),
    /// Atomic write + `sync_all` + replace committed on disk for `revision`.
    Written { revision: u64 },
    /// Ledger file removed (or already absent).
    Unlinked,
    /// Recoverable filesystem I/O error; file / receipts preserved for retry.
    Io(String),
    /// Canceled before reading/unlinking; file remains untouched on disk.
    Canceled,
}

struct BgLedgerReply {
    generation: u64,
    kind: LedgerJobKind,
    path: std::path::PathBuf,
    outcome: BgLedgerOutcome,
}

struct LedgerJob {
    generation: u64,
    kind: LedgerJobKind,
    path: std::path::PathBuf,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: std::sync::mpsc::Receiver<BgLedgerReply>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl LedgerJob {
    fn cancel(&self) {
        if self.kind == LedgerJobKind::Read {
            self.cancel.store(true, std::sync::atomic::Ordering::Release);
        }
    }

    /// Non-blocking poll: returns `Some(reply)` only after the worker thread has finished
    /// and been joined, so the game frame never waits and the DLL never unloads while
    /// a background thread is still executing.
    fn poll_finished(&mut self) -> Option<BgLedgerReply> {
        if self.thread.as_ref().is_some_and(|t| !t.is_finished()) {
            return None;
        }
        Some(self.join_reply())
    }

    /// Blocking join used only when unloading under a legacy loader without
    /// `larp_host_deferred_unload_v1`.
    fn wait_finished(&mut self) -> BgLedgerReply {
        self.join_reply()
    }

    fn join_reply(&mut self) -> BgLedgerReply {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        match self.rx.try_recv() {
            Ok(reply) => reply,
            Err(_) => BgLedgerReply {
                generation: self.generation,
                kind: self.kind,
                path: self.path.clone(),
                outcome: BgLedgerOutcome::Io("ledger background request ended without result".into()),
            },
        }
    }
}

struct PendingLedgerLoad {
    generation: u64,
    path: std::path::PathBuf,
    proc_id: ProcessInstance,
    next_try: Instant,
    attempts: u8,
    logged_io_err: bool,
}

struct UnloadHandoff {
    m: Mod,
    path: Option<std::path::PathBuf>,
    proc_id: Option<ProcessInstance>,
    pending_load: Option<PendingLedgerLoad>,
    /// Prior ledger loaded with deferred unlink; replaced by `Write` on the same path or
    /// unlinked asynchronously on the worker once cleanup settles.
    deferred_unlink: Option<std::path::PathBuf>,
    next_write_try: Instant,
    write_attempts: u8,
    unlink_attempts: u8,
    logged_write_err: bool,
    logged_unlink_err: bool,
    logged_pending_read_defer: bool,
    write_gen: Option<u64>,
    unlink_gen: Option<u64>,
}

impl UnloadHandoff {
    fn new(
        m: Mod,
        path: Option<std::path::PathBuf>,
        proc_id: Option<ProcessInstance>,
        pending_load: Option<PendingLedgerLoad>,
        now: Instant,
    ) -> Self {
        Self {
            m,
            path,
            proc_id,
            pending_load,
            deferred_unlink: None,
            next_write_try: now,
            write_attempts: 0,
            unlink_attempts: 0,
            logged_write_err: false,
            logged_unlink_err: false,
            logged_pending_read_defer: false,
            write_gen: None,
            unlink_gen: None,
        }
    }
}

fn ensure_client_prop_idx(p: &mut Placer) {
    if !p.client_prop_dirty {
        return;
    }
    p.client_prop_idx.clear();
    for (i, e) in p.entries.iter().enumerate() {
        if e.is_client_prop() {
            p.client_prop_idx.push(i);
        }
    }
    p.client_prop_dirty = false;
}

fn ensure_model_key(keys: &mut std::sync::Arc<[u64]>, model: u64) {
    if keys.binary_search(&model).is_err() {
        let mut next = keys.to_vec();
        next.push(model);
        next.sort_unstable();
        next.dedup();
        *keys = next.into();
    }
}

fn ensure_server_idx(p: &mut Placer) {
    if !p.server_dirty {
        return;
    }
    p.server_idx.clear();
    for (i, e) in p.entries.iter().enumerate() {
        if e.is_server_prop() {
            p.server_idx.push(i);
        }
    }
    p.server_dirty = false;
}

fn push_pending_delete(pending: &mut Vec<PendingDelete>, item: PendingDelete) {
    if !pending.iter().any(|d| d.guid == item.guid) {
        pending.push(item);
    }
}

fn queue_delete(pending: &mut Vec<PendingDelete>, guid: Guid, model: u64, now: Instant) {
    push_pending_delete(pending, PendingDelete::new(guid, model, now));
}

fn push_pending_unhide(pending: &mut Vec<PendingUnhide>, item: PendingUnhide) {
    if !pending.iter().any(|h| h.spec == item.spec) {
        pending.push(item);
    }
}

fn queue_unhide(pending: &mut Vec<PendingUnhide>, spec: HideSpec, now: Instant) {
    push_pending_unhide(pending, PendingUnhide::new(spec, now));
}

fn push_pending_unload(pending: &mut Vec<PendingUnload>, item: PendingUnload) {
    if !pending.iter().any(|u| u.model == item.model) {
        pending.push(item);
    }
}

fn queue_unload(pending: &mut Vec<PendingUnload>, model: u64, now: Instant) {
    push_pending_unload(pending, PendingUnload::new(model, now));
}

/// Whether `h` is an active (non-leaving) hide.
fn is_active_hide(h: &Hide, leaving: &[(String, u64)]) -> bool {
    h.script_key.is_some() || (h.key != Some(0) && !leaves(leaving, &h.owner, h.generation))
}

/// Checks whether any active (non-leaving) hide still owns `spec`. If so, ensures at least one
/// matching active hide has `made = Some(now)` (transferring engine ownership of an already-applied
/// hide) and returns `true`, so callers skip `REMOVE_MODEL_HIDE` without leaking or flickering.
fn adopt_active_hide(
    hides: &mut [Hide],
    leaving: &[(String, u64)],
    spec: HideSpec,
    now: Instant,
) -> bool {
    let mut first_match = None;
    let mut any_made = false;
    for (idx, h) in hides.iter().enumerate() {
        if h.spec == spec && is_active_hide(h, leaving) {
            if first_match.is_none() {
                first_match = Some(idx);
            }
            if h.made.is_some() {
                any_made = true;
                break;
            }
        }
    }
    if let Some(idx) = first_match {
        if !any_made {
            hides[idx].made = Some(now);
        }
        true
    } else {
        false
    }
}

fn model_in_use_in(entries: &[Entry], indices: &[usize], model: u64, skip: Option<usize>) -> bool {
    indices.iter().any(|&j| {
        Some(j) != skip && {
            let e = &entries[j];
            e.spec.model == model && matches!(e.state, State::Loading(_) | State::Asked(_))
        }
    })
}

fn model_in_use(p: &Placer, model: u64, skip: Option<usize>) -> bool {
    #[cfg(windows)]
    if p.warm.contains_key(&model) { return true; }
    if !p.live_dirty {
        model_in_use_in(&p.entries, &p.live, model, skip)
    } else {
        p.entries.iter().enumerate().any(|(j, e)| {
            Some(j) != skip
                && e.spec.model == model
                && matches!(e.state, State::Loading(_) | State::Asked(_))
        })
    }
}

fn retire_entry_state(p: &mut Placer, state: State, spec: Spec, now: Instant) {
    retire_entry_state_with(p, state, spec, false, now);
}

fn retire_entry_state_with(p: &mut Placer, state: State, spec: Spec, holds_regrab: bool, now: Instant) {
    match state {
        State::Shown { guid, .. } | State::Released { guid, .. } => {
            let mut pd = delete_for_state(state, spec, guid, now);
            pd.holds_regrab = holds_regrab;
            push_pending_delete(&mut p.pending_deletes, pd);
        }
        State::Asked(r) => {
            push_late(&mut p.late, Spec { pos: r.pos, ..spec }, r.since.min(now));
            queue_unload(&mut p.pending_unloads, spec.model, now);
        }
        State::Loading(_) => queue_unload(&mut p.pending_unloads, spec.model, now),
        State::Away | State::Wait(_) | State::Lost | State::Refused => {}
    }
    p.survivors_rev = p.survivors_rev.wrapping_add(1);
}

impl Placer {
    fn clear_if_empty(&mut self) {
        if self.entries.is_empty() {
            index(self);
            self.due.clear();
            self.ranks.clear();
        }
    }

    fn update_entry_in_place(&mut self, idx: usize, mut spec: Spec, now: Instant) {
        if self.release_mode == Some(true) {
            spec.distance = spec.distance.min(RELEASED_REACH);
        }
        let old_spec = self.entries[idx].spec;
        if old_spec == spec {
            return;
        }
        let needs_solid_recreate = spec.solid
            && self.entries[idx].solid_state != SolidState::Ready
            && (!old_spec.solid || self.entries[idx].solid_state == SolidState::Pending)
            && matches!(
                self.entries[idx].state,
                State::Shown { .. } | State::Released { .. } | State::Asked(_)
            );
        if old_spec.model != spec.model || needs_solid_recreate {
            let old_state = self.entries[idx].state;
            let old_regrab_held = self.entries[idx].regrab_held;
            let old_delete_spec = Spec {
                pos: self.entries[idx].expected_pos(),
                ..old_spec
            };
            self.entries[idx].spec = spec;
            self.entries[idx].reset_away();
            if !self.live_dirty && in_play(old_state) {
                self.live.retain(|&i| i != idx);
            }
            retire_entry_state_with(self, old_state, old_delete_spec, old_regrab_held, now);
            self.rank_at = None;
            if old_spec.model != spec.model {
                ensure_model_key(&mut self.model_keys, spec.model);
                self.grid_dirty = true;
            } else if cell_of(old_spec.pos) != cell_of(spec.pos) || old_spec.distance != spec.distance {
                self.grid_dirty = true;
            }
            return;
        }
        // Same model: update in place without deleting/respawning a live object.
        if matches!(self.entries[idx].state, State::Released { .. })
            && self.entries[idx].released_pos.is_none()
            && old_spec.pos != spec.pos
        {
            self.entries[idx].released_pos = Some(old_spec.pos);
        }
        self.entries[idx].spec = spec;
        let cell_or_reach_changed =
            cell_of(old_spec.pos) != cell_of(spec.pos) || old_spec.distance != spec.distance;
        if cell_or_reach_changed {
            self.grid_dirty = true;
            self.rank_at = None;
        } else if old_spec.pos != spec.pos
            && !matches!(self.entries[idx].state, State::Shown { .. } | State::Released { .. })
        {
            self.rank_at = None;
        }
        match self.entries[idx].state {
            State::Shown { frozen, solid, .. } => {
                let mut changed = false;
                if old_spec.pos != spec.pos {
                    self.entries[idx].dirty.coords = true;
                    changed = true;
                }
                if old_spec.rotation != spec.rotation {
                    self.entries[idx].dirty.rotation = true;
                    changed = true;
                }
                if old_spec.frozen != spec.frozen {
                    self.entries[idx].dirty.frozen = frozen != Some(spec.frozen);
                    if !spec.frozen {
                        self.entries[idx].regrab_held = false;
                    }
                    changed = true;
                }
                if old_spec.solid != spec.solid {
                    self.entries[idx].dirty.solid = solid != Some(spec.solid);
                    changed = true;
                }
                if !spec.solid && self.entries[idx].solid_state == SolidState::Refused {
                    self.entries[idx].solid_state = SolidState::NotRequested;
                }
                if changed && self.entries[idx].dirty.any() {
                    self.entries[idx].dirty_retry_at = None;
                    self.entries[idx].dirty_failures = 0;
                    self.pending_moves = true;
                }
            }
            State::Released { .. } => {
                let mut changed = false;
                if old_spec.pos != spec.pos {
                    self.entries[idx].dirty.coords = true;
                    changed = true;
                }
                if old_spec.rotation != spec.rotation {
                    self.entries[idx].dirty.rotation = true;
                    changed = true;
                }
                if old_spec.frozen != spec.frozen {
                    self.entries[idx].dirty.frozen = !spec.frozen;
                    self.entries[idx].dirty.mission = !spec.frozen;
                    changed = true;
                }
                if old_spec.solid != spec.solid {
                    self.entries[idx].dirty.solid = true;
                    changed = true;
                }
                if !spec.solid && self.entries[idx].solid_state == SolidState::Refused {
                    self.entries[idx].solid_state = SolidState::NotRequested;
                }
                if changed && self.entries[idx].dirty.any() {
                    self.entries[idx].dirty_retry_at = None;
                    self.entries[idx].dirty_failures = 0;
                    self.pending_moves = true;
                }
            }
            State::Loading(_) | State::Asked(_)
                if !spec.solid
                    && matches!(
                        self.entries[idx].solid_state,
                        SolidState::Pending | SolidState::Refused
                    ) =>
            {
                self.entries[idx].solid_state = SolidState::NotRequested;
            }
            State::Wait(_) if dist(old_spec.pos, v3(spec.pos)) > FIND_WITHIN => {
                self.entries[idx].state = State::Away;
                self.entries[idx].solid_state = SolidState::NotRequested;
                if !self.live_dirty {
                    self.live.retain(|&i| i != idx);
                }
            }
            State::Wait(_)
                if !spec.solid
                    && matches!(
                        self.entries[idx].solid_state,
                        SolidState::Pending | SolidState::Refused
                    ) =>
            {
                let was_pending = self.entries[idx].solid_state == SolidState::Pending;
                self.entries[idx].solid_state = SolidState::NotRequested;
                if was_pending {
                    self.entries[idx].state = State::Away;
                    if !self.live_dirty {
                        self.live.retain(|&i| i != idx);
                    }
                }
            }
            // `Asked` keeps its original `Pending.pos` so `made()` still finds the object
            // being created and `settle()` immediately moves it to the latest `spec`.
            // `Lost` and `Refused` stay until the model changes (an unmatched create is
            // never dispatched a second time for the same entry).
            _ => {}
        }
    }

    /// Takes out the `world.place` objects `gone` picks (their objects go over the next looks).
    fn drop_scripted(&mut self, gone: impl Fn(&Entry) -> bool, now: Instant) -> bool {
        let mut to_retire = Vec::new();
        self.entries.retain(|e| {
            if e.script_id().is_some() && gone(e) {
                to_retire.push((e.state, e.spec, e.regrab_held));
                false
            } else {
                true
            }
        });
        if to_retire.is_empty() {
            return false;
        }
        for (state, spec, regrab_held) in to_retire {
            retire_entry_state_with(self, state, spec, regrab_held, now);
        }
        self.rank_at = None;
        self.grid_dirty = true;
        self.live_dirty = true;
        self.client_prop_dirty = true;
        self.server_dirty = true;
        self.clear_if_empty();
        true
    }

    fn place_scripted(&mut self, owner: &str, spec: Spec) -> Result<u64, &'static str> {
        if owner.is_empty() || owner.len() > MAX_SERVER_OWNER_BYTES {
            return Err("world.place: invalid resource");
        }
        let owned = self.entries.iter().filter(|e| e.script_id().is_some() && e.owner == owner).count();
        if owned >= SCRIPT_PER_RESOURCE {
            return Err("world.place: at most 2048 objects per resource");
        }
        let id = SCRIPT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let mut spec = spec;
        if self.release_mode == Some(true) {
            spec.distance = spec.distance.min(RELEASED_REACH);
        }
        let idx = self.entries.len();
        self.rank_at = None;
        self.entries.push(Entry::new(owner.to_owned(), Origin::Script { id }, spec));
        if !self.grid_dirty {
            self.grid.entry(cell_of(spec.pos)).or_default().push(idx as u32);
            self.reach = self.reach.max(spec.distance + KEEP_BEYOND);
        }
        Ok(id)
    }

    /// Removes `entries[idx]` via `swap_remove`, keeping `client_prop_idx`, `server_idx`
    /// and `live` consistent without rescanning `entries`. The caller must already
    /// have removed `idx` from its own origin index (`client_prop_idx` or `server_idx`).
    fn remove_entry_at(&mut self, idx: usize, now: Instant) {
        let removed = self.entries.swap_remove(idx);
        let last = self.entries.len();
        if idx != last {
            match self.entries[idx].origin {
                Origin::MapFile { .. } | Origin::Script { .. } => {}
                Origin::ClientProp { .. } if !self.client_prop_dirty => {
                    if let Some(slot) = self.client_prop_idx.iter_mut().find(|slot| **slot == last) {
                        *slot = idx;
                    }
                }
                Origin::ServerProp { .. } if !self.server_dirty => {
                    if let Some(slot) = self.server_idx.iter_mut().find(|slot| **slot == last) {
                        *slot = idx;
                    }
                }
                _ => {}
            }
            if !self.live_dirty {
                self.live.retain(|&i| i != idx);
                if let Some(slot) = self.live.iter_mut().find(|slot| **slot == last) {
                    *slot = idx;
                }
            }
        } else if !self.live_dirty {
            self.live.retain(|&i| i != idx);
        }
        let retire_spec = Spec {
            pos: removed.expected_pos(),
            ..removed.spec
        };
        retire_entry_state_with(self, removed.state, retire_spec, removed.regrab_held, now);
        self.rank_at = None;
        self.grid_dirty = true;
        self.clear_if_empty();
    }

    fn set_script_prop(
        &mut self,
        owner: &str,
        id: IdRef<'_>,
        mut spec: Spec,
        now: Instant,
    ) -> Result<(), &'static str> {
        ensure_client_prop_idx(self);
        let mut owned = 0usize;
        let mut existing = None;
        for &idx in &self.client_prop_idx {
            let e = &self.entries[idx];
            if e.owner == owner {
                owned += 1;
                if e.client_key().is_some_and(|k| id.is(k)) {
                    existing = Some(idx);
                }
            }
        }
        if let Some(idx) = existing {
            self.update_entry_in_place(idx, spec, now);
            return Ok(());
        }
        if owned >= CLIENT_PROP_PER_RESOURCE {
            return Err("prop.set: at most 512 props per resource");
        }
        if self.client_prop_idx.len() >= CLIENT_PROP_ALL {
            return Err("prop.set: at most 2048 props in all");
        }
        if self.release_mode == Some(true) {
            spec.distance = spec.distance.min(RELEASED_REACH);
        }
        let idx = self.entries.len();
        self.rank_at = None;
        self.entries.push(Entry::new(
            owner.to_owned(),
            Origin::ClientProp { key: id.own() },
            spec,
        ));
        self.client_prop_idx.push(idx);
        ensure_model_key(&mut self.model_keys, spec.model);
        if !self.grid_dirty {
            self.grid.entry(cell_of(spec.pos)).or_default().push(idx as u32);
            self.reach = self.reach.max(spec.distance + KEEP_BEYOND);
        }
        Ok(())
    }

    fn clear_script_prop(&mut self, owner: &str, id: IdRef<'_>, now: Instant) -> bool {
        ensure_client_prop_idx(self);
        let Some(pos) = self.client_prop_idx.iter().position(|&idx| {
            let e = &self.entries[idx];
            e.owner == owner && e.client_key().is_some_and(|k| id.is(k))
        }) else {
            return false;
        };
        let idx = self.client_prop_idx.swap_remove(pos);
        self.remove_entry_at(idx, now);
        true
    }

    fn clear_all_script_props(&mut self, owner: &str, now: Instant) -> bool {
        ensure_client_prop_idx(self);
        if !self.client_prop_idx.iter().any(|&idx| self.entries[idx].owner == owner) {
            return false;
        }
        let mut to_retire = Vec::new();
        self.entries.retain(|e| {
            if e.owner == owner && e.is_client_prop() {
                to_retire.push((e.state, Spec { pos: e.expected_pos(), ..e.spec }, e.regrab_held));
                false
            } else {
                true
            }
        });
        for (state, spec, regrab_held) in to_retire {
            retire_entry_state_with(self, state, spec, regrab_held, now);
        }
        self.rank_at = None;
        self.grid_dirty = true;
        self.live_dirty = true;
        self.client_prop_dirty = true;
        self.server_dirty = true;
        self.clear_if_empty();
        true
    }

    fn set_script_hide(
        &mut self,
        owner: &str,
        id: IdRef<'_>,
        spec: HideSpec,
        now: Instant,
    ) -> Result<(), &'static str> {
        let mut owned = 0usize;
        let mut active_all = 0usize;
        let mut existing = None;
        for (i, h) in self.hides.iter().enumerate() {
            if !is_active_hide(h, &self.leaving) {
                continue;
            }
            active_all += 1;
            if h.owner == owner && h.script_key.is_some() {
                owned += 1;
                if h.script_key.as_ref().is_some_and(|k| id.is(k)) {
                    existing = Some(i);
                }
            }
        }
        if let Some(i) = existing {
            let adopted = self.pending_unhides.iter().any(|q| q.spec == spec);
            if adopted {
                self.pending_unhides.retain(|q| q.spec != spec);
                self.survivors_rev = self.survivors_rev.wrapping_add(1);
            }
            if self.hides[i].spec == spec {
                if adopted && self.hides[i].made.is_none() {
                    self.hides[i].made = Some(now);
                }
                return Ok(());
            }
            let old = self.hides[i].spec;
            let old_was_made = self.hides[i].made.is_some();
            self.hides[i].spec = spec;
            self.hides[i].made = adopted.then_some(now);
            if old_was_made && !adopt_active_hide(&mut self.hides, &self.leaving, old, now) {
                queue_unhide(&mut self.pending_unhides, old, now);
                self.survivors_rev = self.survivors_rev.wrapping_add(1);
            }
            return Ok(());
        }
        if owned >= SCRIPT_HIDES_PER_RESOURCE {
            return Err("prop.hide: at most 64 hides per resource");
        }
        if active_all >= HIDES_MAX {
            return Err("prop.hide: at most 1024 hides in all");
        }
        let adopted = self.pending_unhides.iter().any(|q| q.spec == spec);
        if adopted {
            self.pending_unhides.retain(|q| q.spec != spec);
            self.survivors_rev = self.survivors_rev.wrapping_add(1);
        }
        self.hides.push(Hide {
            key: None,
            script_key: Some(id.own()),
            owner: owner.to_owned(),
            generation: 0,
            spec,
            made: adopted.then_some(now),
        });
        Ok(())
    }

    fn clear_script_hide(&mut self, owner: &str, id: IdRef<'_>, now: Instant) -> bool {
        let Some(i) = self
            .hides
            .iter()
            .position(|h| h.owner == owner && h.script_key.as_ref().is_some_and(|k| id.is(k)))
        else {
            return false;
        };
        let removed = self.hides.swap_remove(i);
        if removed.made.is_some()
            && !adopt_active_hide(&mut self.hides, &self.leaving, removed.spec, now)
        {
            queue_unhide(&mut self.pending_unhides, removed.spec, now);
            self.survivors_rev = self.survivors_rev.wrapping_add(1);
        }
        true
    }

    fn clear_all_script_hides(&mut self, owner: &str, now: Instant) -> bool {
        let mut removed = false;
        let mut unhide_old = Vec::new();
        self.hides.retain(|h| {
            if h.owner == owner && h.script_key.is_some() {
                removed = true;
                if h.made.is_some() {
                    unhide_old.push(h.spec);
                }
                false
            } else {
                true
            }
        });
        let mut queued = false;
        for spec in unhide_old {
            if !adopt_active_hide(&mut self.hides, &self.leaving, spec, now) {
                queue_unhide(&mut self.pending_unhides, spec, now);
                queued = true;
            }
        }
        if queued {
            self.survivors_rev = self.survivors_rev.wrapping_add(1);
        }
        removed
    }

    fn release_script(&mut self, owner: &str, now: Instant) {
        self.clear_all_script_props(owner, now);
        self.clear_all_script_hides(owner, now);
    }

    fn set_server_prop(
        &mut self,
        owner: &str,
        id: u64,
        spec: Spec,
        now: Instant,
    ) -> Result<(), &'static str> {
        if id == 0 || owner.is_empty() || owner.len() > MAX_SERVER_OWNER_BYTES {
            return Err("server prop: invalid id or owner");
        }
        ensure_server_idx(self);
        let mut owned = 0usize;
        let mut existing = None;
        for &idx in &self.server_idx {
            let e = &self.entries[idx];
            if e.server_id() == Some(id) {
                existing = Some(idx);
            }
            if e.owner == owner {
                owned += 1;
            }
        }
        if let Some(idx) = existing {
            if self.entries[idx].owner != owner {
                if owned >= SERVER_PER_RESOURCE {
                    return Err("server prop: at most 512 props per resource");
                }
                self.entries[idx].owner = owner.to_owned();
            }
            // NextM: a prop a script moves is moved, not taken away and made again.
            let had = self.entries[idx].spec;
            if (had.model, had.solid, had.frozen) == (spec.model, spec.solid, spec.frozen) && !self.visual_offsets.contains_key(&id) {
                self.update_entry_in_place(idx, spec, now);
                return Ok(());
            }
            let old_spec = self.entries[idx].spec;
            // In release mode stored distances are kept inside the game's cull (keep_inside_cull).
            let mut spec = spec;
            if self.release_mode == Some(true) { spec.distance = spec.distance.min(RELEASED_REACH); }
            if old_spec == spec {
                return Ok(());
            }
            let old_state = self.entries[idx].state;
            let old_spec = Spec { pos: stands_at(&self.visual_offsets, &self.entries[idx]), ..old_spec };
            self.entries[idx].spec = spec;
            self.lose_object(idx);
            retire_entry_state(self, old_state, old_spec, now);
            self.grid_dirty = true;
            self.live_dirty = true;
            return Ok(());
        }
        if owned >= SERVER_PER_RESOURCE {
            return Err("server prop: at most 512 props per resource");
        }
        if self.server_idx.len() >= SERVER_ALL {
            return Err("server prop: at most 2048 props in all");
        }
        let idx = self.entries.len();
        self.rank_at = None;
        let mut spec = spec;
        if self.release_mode == Some(true) { spec.distance = spec.distance.min(RELEASED_REACH); }
        self.entries.push(Entry::new(owner.to_owned(), Origin::ServerProp { id }, spec));
        self.server_idx.push(idx);
        if !self.grid_dirty {
            self.grid.entry(cell_of(spec.pos)).or_default().push(idx as u32);
            self.reach = self.reach.max(spec.distance + KEEP_BEYOND);
        }
        Ok(())
    }

    /// Entry `i` has no object any more: it is wanted again, at its own place. A `prop.offset`
    /// belonged to that object.
    fn lose_object(&mut self, i: usize) {
        self.entries[i].reset_away();
        if let Some(id) = self.entries[i].server_id() {
            self.visual_offsets.remove(&id);
        }
    }

    fn remove_server_prop(&mut self, id: u64, now: Instant) -> bool {
        ensure_server_idx(self);
        let Some(pos) = self
            .server_idx
            .iter()
            .position(|&idx| self.entries[idx].server_id() == Some(id))
        else {
            return false;
        };
        let idx = self.server_idx.swap_remove(pos);
        if let Some(off) = self.visual_offsets.remove(&id) {
            let p0 = self.entries[idx].spec.pos;
            self.entries[idx].spec.pos = [p0[0] + off.pos[0], p0[1] + off.pos[1], p0[2] + off.pos[2]];
        }
        self.remove_entry_at(idx, now);
        true
    }

    fn remove_server_props_batch(
        &mut self,
        ids: &std::collections::HashSet<u64>,
        now: Instant,
    ) -> bool {
        if ids.is_empty() {
            return false;
        }
        if ids.len() <= 32 {
            let mut any = false;
            for &id in ids {
                any |= self.remove_server_prop(id, now);
            }
            return any;
        }
        ensure_server_idx(self);
        let any_drop = self.server_idx.iter().any(|&idx| {
            self.entries[idx]
                .server_id()
                .is_some_and(|id| ids.contains(&id))
        });
        if !any_drop {
            return false;
        }
        let mut to_retire = Vec::new();
        self.entries.retain(|e| {
            if let Some(id) = e.server_id()
                && ids.contains(&id)
            {
                let mut sp = e.spec;
                if let Some(off) = self.visual_offsets.get(&id) {
                    sp.pos = [sp.pos[0] + off.pos[0], sp.pos[1] + off.pos[1], sp.pos[2] + off.pos[2]];
                }
                to_retire.push((e.state, sp));
                false
            } else {
                true
            }
        });
        for (state, spec) in to_retire {
            retire_entry_state(self, state, spec, now);
        }
        self.visual_offsets.retain(|id, _| !ids.contains(id));
        self.grid_dirty = true;
        self.live_dirty = true;
        self.client_prop_dirty = true;
        self.server_dirty = true;
        true
    }

    fn retain_server_props(&mut self, keep: &std::collections::HashSet<u64>, now: Instant) -> bool {
        ensure_server_idx(self);
        let any_drop = self.server_idx.iter().any(|&idx| {
            self.entries[idx]
                .server_id()
                .is_some_and(|id| !keep.contains(&id))
        });
        if !any_drop {
            return false;
        }
        let mut to_retire = Vec::new();
        self.entries.retain(|e| {
            if let Some(id) = e.server_id()
                && !keep.contains(&id)
            {
                let mut sp = e.spec;
                if let Some(off) = self.visual_offsets.get(&id) {
                    sp.pos = [sp.pos[0] + off.pos[0], sp.pos[1] + off.pos[1], sp.pos[2] + off.pos[2]];
                }
                to_retire.push((e.state, sp));
                false
            } else {
                true
            }
        });
        for (state, spec) in to_retire {
            retire_entry_state(self, state, spec, now);
        }
        self.visual_offsets.retain(|id, _| keep.contains(id));
        self.grid_dirty = true;
        self.live_dirty = true;
        self.client_prop_dirty = true;
        self.server_dirty = true;
        true
    }
}

/// Local visual offset applied in place to a live server prop (`prop.offset`).
/// Never deletes or recreates the entity and sends no network traffic.
#[derive(Clone, Debug, PartialEq)]
struct VisualOffset {
    owner: String,
    pos: [f32; 3],
    rot: [f32; 3],
    solid: Option<bool>,
}

const MAX_VISUAL_OFFSETS: usize = 256;
const MAX_OFFSET_METRES: f32 = 200.0;
const MAX_OFFSET_DEG: f32 = 3600.0;

fn valid_offset_pos(p: [f32; 3]) -> bool {
    p.iter().all(|v| v.is_finite() && v.abs() <= MAX_OFFSET_METRES)
}

fn valid_offset_rot(r: [f32; 3]) -> bool {
    r.iter().all(|v| v.is_finite() && v.abs() <= MAX_OFFSET_DEG)
}

/// Sets (or clears when `offset` is `None`) a client-local visual offset on a live server prop.
/// Supports both `State::Shown` and `State::Released` (the default in release mode).
/// Returns `Ok(true)` when applied (or unchanged on a live prop), `Ok(false)` when not live yet
/// or another resource's offset is on it.
pub(crate) fn set_prop_offset(
    m: &Mod,
    owner: &str,
    id: u64,
    offset: Option<([f32; 3], [f32; 3], Option<bool>)>,
) -> Result<bool, &'static str> {
    if id == 0 {
        return Err("prop.offset: id must be a positive whole number");
    }
    enum Action {
        Noop(bool),
        Apply {
            guid: Guid,
            model: u64,
            released: bool,
            prev_pos: [f32; 3],
            pos: [f32; 3],
            rot: [f32; 3],
            solid: Option<bool>,
        },
    }
    let action = with(|p| -> Result<Action, &'static str> {
        ensure_server_idx(p);
        let entry = p
            .server_idx
            .iter()
            .find_map(|&idx| {
                let e = &p.entries[idx];
                (e.server_id() == Some(id)).then_some((e.spec, e.state))
            });
        let prev_off = p.visual_offsets.get(&id).cloned();
        let prev_off_pos = prev_off.as_ref().map_or([0.0f32; 3], |v| v.pos);
        let Some(off) = offset else {
            let Some(old) = prev_off else {
                return Ok(Action::Noop(false));
            };
            if old.owner != owner {
                return Ok(Action::Noop(false));
            }
            if let Some((spec, state)) = entry {
                let (guid, released) = match state {
                    State::Shown { guid, .. } => (guid, false),
                    State::Released { guid, .. } => (guid, true),
                    _ => {
                        p.visual_offsets.remove(&id);
                        return Ok(Action::Noop(true));
                    }
                };
                let prev_pos = [
                    spec.pos[0] + prev_off_pos[0],
                    spec.pos[1] + prev_off_pos[1],
                    spec.pos[2] + prev_off_pos[2],
                ];
                p.visual_offsets.remove(&id);
                return Ok(Action::Apply {
                    guid,
                    model: spec.model,
                    released,
                    prev_pos,
                    pos: spec.pos,
                    rot: spec.rotation,
                    solid: Some(spec.solid),
                });
            }
            p.visual_offsets.remove(&id);
            return Ok(Action::Noop(true));
        };
        if !valid_offset_pos(off.0) || !valid_offset_rot(off.1) {
            return Err("prop.offset: position offset must be within +/-200 m and rotation within +/-3600 deg");
        }
        // Another resource's offset stays its own until it clears it or stops.
        if prev_off.as_ref().is_some_and(|v| v.owner != owner) {
            return Ok(Action::Noop(false));
        }
        let next = VisualOffset {
            owner: owner.to_owned(),
            pos: off.0,
            rot: off.1,
            solid: off.2,
        };
        let same = prev_off.as_ref() == Some(&next);
        if !same && prev_off.is_none() && p.visual_offsets.len() >= MAX_VISUAL_OFFSETS {
            return Err("prop.offset: at most 256 active offsets");
        }
        let Some((spec, state)) = entry else {
            return Ok(Action::Noop(false));
        };
        let (guid, released, cur_solid) = match state {
            State::Shown { guid, solid, .. } => (guid, false, solid),
            State::Released { guid, .. } => (
                guid,
                true,
                prev_off.as_ref().and_then(|v| v.solid).or(Some(spec.solid)),
            ),
            _ => return Ok(Action::Noop(false)),
        };
        if same {
            return Ok(Action::Noop(true));
        }
        let prev_pos = [
            spec.pos[0] + prev_off_pos[0],
            spec.pos[1] + prev_off_pos[1],
            spec.pos[2] + prev_off_pos[2],
        ];
        let target_solid = match next.solid {
            Some(s) if cur_solid != Some(s) => Some(s),
            _ => None,
        };
        Ok(Action::Apply {
            guid,
            model: spec.model,
            released,
            prev_pos,
            pos: [spec.pos[0] + next.pos[0], spec.pos[1] + next.pos[1], spec.pos[2] + next.pos[2]],
            rot: [spec.rotation[0] + next.rot[0], spec.rotation[1] + next.rot[1], spec.rotation[2] + next.rot[2]],
            solid: target_solid,
        })
    })?;
    match action {
        Action::Noop(v) => Ok(v),
        Action::Apply { guid, model, released, prev_pos, pos, rot, solid } => {
            let valid = if released {
                release_identity(m, guid, model, prev_pos) == Identity::Match
            } else {
                same_owned_object(m, guid, model) == Some(true)
            };
            if !valid {
                return Ok(false);
            }
            let moved = apply_coords(m, guid, pos);
            let _ = apply_rotation(m, guid, rot);
            let solid_ok = match solid {
                Some(s) => apply_solid(m, guid, model, s),
                None => true,
            };
            if let Some(off) = offset
                && moved
            {
                with(|p| {
                    let committed_solid = if solid_ok {
                        off.2
                    } else {
                        p.visual_offsets.get(&id).and_then(|v| v.solid)
                    };
                    p.visual_offsets.insert(
                        id,
                        VisualOffset {
                            owner: owner.to_owned(),
                            pos: off.0,
                            rot: off.1,
                            solid: committed_solid,
                        },
                    );
                    if !released
                        && solid_ok
                        && let Some(s) = solid
                    {
                        ensure_server_idx(p);
                        for &idx in &p.server_idx {
                            let e = &mut p.entries[idx];
                            if e.server_id() == Some(id)
                                && let State::Shown { guid: g, frozen, .. } = e.state
                                && g == guid
                            {
                                e.state = State::Shown { guid: g, frozen, solid: Some(s) };
                                break;
                            }
                        }
                    }
                });
            }
            Ok(moved)
        }
    }
}

/// Clears all client-local visual offsets owned by `owner` and restores live props.
pub(crate) fn clear_prop_offsets(m: &Mod, owner: &str) {
    let restores: Vec<(u64, Guid, u64, bool, [f32; 3], [f32; 3], [f32; 3], bool)> = with(|p| {
        let ids: Vec<u64> = p
            .visual_offsets
            .iter()
            .filter_map(|(&id, v)| (v.owner == owner).then_some(id))
            .collect();
        if ids.is_empty() {
            return Vec::new();
        }
        ensure_server_idx(p);
        let mut out = Vec::new();
        for id in ids {
            let prev_off = p.visual_offsets.remove(&id);
            let prev_off_pos = prev_off.as_ref().map_or([0.0f32; 3], |v| v.pos);
            for &idx in &p.server_idx {
                let e = &p.entries[idx];
                if e.server_id() == Some(id) {
                    let prev_pos = [
                        e.spec.pos[0] + prev_off_pos[0],
                        e.spec.pos[1] + prev_off_pos[1],
                        e.spec.pos[2] + prev_off_pos[2],
                    ];
                    match e.state {
                        State::Shown { guid, .. } => {
                            out.push((id, guid, e.spec.model, false, prev_pos, e.spec.pos, e.spec.rotation, e.spec.solid));
                        }
                        State::Released { guid, .. } => {
                            out.push((id, guid, e.spec.model, true, prev_pos, e.spec.pos, e.spec.rotation, e.spec.solid));
                        }
                        _ => {}
                    }
                    break;
                }
            }
        }
        out
    });
    for (_id, guid, model, released, prev_pos, pos, rot, solid) in restores {
        let valid = if released {
            release_identity(m, guid, model, prev_pos) == Identity::Match
        } else {
            same_owned_object(m, guid, model) == Some(true)
        };
        if valid {
            let _ = apply_coords(m, guid, pos);
            let _ = apply_rotation(m, guid, rot);
            let _ = apply_solid(m, guid, model, solid);
        }
    }
}

/// Whether this build has the natives needed to place objects.
pub fn supported(m: &Mod) -> bool {
    m.native_exists(n::CREATE_OBJECT)
        && m.native_exists(n::GET_CLOSEST_OBJECT_OF_TYPE)
        && m.native_exists(n::DELETE_OBJECT)
}

/// Whether this build has the natives `prop.hide` needs.
pub fn hide_supported(m: &Mod) -> bool {
    m.native_exists(n::CREATE_MODEL_HIDE_EXCLUDING_SCRIPT_OBJECTS)
        && m.native_exists(n::REMOVE_MODEL_HIDE)
}

/// Keeps or updates a keyed client-script prop for `owner` (`prop.set`).
pub(crate) fn set_script_prop(owner: &str, id: IdRef<'_>, spec: Spec) -> Result<(), &'static str> {
    with(|p| p.set_script_prop(owner, id, spec, clock::now()))
}

/// Clears one keyed client-script prop of `owner`, or all of them when `id` is `None` (`prop.clear`).
pub(crate) fn clear_script_prop(owner: &str, id: Option<IdRef<'_>>) -> bool {
    let now = clock::now();
    with(|p| match id {
        Some(id) => p.clear_script_prop(owner, id, now),
        None => p.clear_all_script_props(owner, now),
    })
}

/// Keeps or updates a keyed client-script model hide for `owner` (`prop.hide`).
pub(crate) fn set_script_hide(
    owner: &str,
    id: IdRef<'_>,
    spec: HideSpec,
) -> Result<(), &'static str> {
    with(|p| p.set_script_hide(owner, id, spec, clock::now()))
}

/// Clears one keyed client-script model hide of `owner`, or all of them when `id` is `None` (`prop.unhide`).
pub(crate) fn clear_script_hide(owner: &str, id: Option<IdRef<'_>>) -> bool {
    let now = clock::now();
    with(|p| match id {
        Some(id) => p.clear_script_hide(owner, id, now),
        None => p.clear_all_script_hides(owner, now),
    })
}

/// Releases all keyed client-script props and hides of `owner` (stop, restart, or failed start).
pub fn release_script(owner: &str) {
    with(|p| p.release_script(owner, clock::now()));
}

#[cfg(test)]
pub(crate) fn script_counts(owner: &str) -> (usize, usize) {
    with(|p| {
        let props = p
            .entries
            .iter()
            .filter(|e| e.owner == owner && e.is_client_prop())
            .count();
        let hides = p
            .hides
            .iter()
            .filter(|h| h.owner == owner && h.script_key.is_some())
            .count();
        (props, hides)
    })
}

/// Whether any map-file, client-script, or server-placed prop or hide is held.
pub fn has_any() -> bool {
    with(|p| !p.entries.is_empty() || !p.hides.is_empty() || p.server_snap.is_some())
}

fn parse_server_item(v: &serde_json::Value) -> Option<(u64, &str, Spec)> {
    let o = v.as_object()?;
    let id = o.get("id")?.as_u64().filter(|&id| id > 0)?;
    let owner = o.get("r")?.as_str().filter(|s| {
        !s.is_empty()
            && s.len() <= MAX_SERVER_OWNER_BYTES
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })?;
    let model = parse_script_model(o.get("m")?.as_str()?)?;
    let three = |key: &str| -> Option<[f64; 3]> {
        let a = o.get(key)?.as_array()?;
        if a.len() != 3 {
            return None;
        }
        Some([a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?])
    };
    let pos = three("p")?;
    let rot = three("rot")?;
    let solid = o.get("s")?.as_bool()?;
    let frozen = o.get("f")?.as_bool()?;
    let distance = o.get("d")?.as_f64()?;
    let spec = Spec::new(model, pos, rot, solid, frozen, distance).ok()?;
    Some((id, owner, spec))
}

fn stage_server_item(
    staged: &mut std::collections::BTreeMap<u64, (String, Spec)>,
    id: u64,
    owner: &str,
    spec: Spec,
) -> Result<(), &'static str> {
    if let Some((prev_owner, _)) = staged.get(&id) {
        if prev_owner != owner {
            let owned = staged.values().filter(|(o, _)| o == owner).count();
            if owned >= SERVER_PER_RESOURCE {
                return Err("server prop: at most 512 props per resource");
            }
        }
        staged.insert(id, (owner.to_owned(), spec));
        return Ok(());
    }
    if staged.len() >= SERVER_ALL {
        return Err("server prop: at most 2048 props in all");
    }
    let owned = staged.values().filter(|(o, _)| o == owner).count();
    if owned >= SERVER_PER_RESOURCE {
        return Err("server prop: at most 512 props per resource");
    }
    staged.insert(id, (owner.to_owned(), spec));
    Ok(())
}

/// `world.place(spec)` from `owner`'s client script: an object only this game has, streamed in and
/// out like a map file's (same 400-near-the-player and 2 m same-model limits), kept until
/// [`script_remove`] or the resource stops. Its id.
pub(crate) fn script_place(owner: &str, spec: Spec) -> Result<u64, &'static str> {
    with(|p| p.place_scripted(owner, spec))
}

/// `world.remove(id)`: whether `owner` had it.
pub(crate) fn script_remove(owner: &str, id: u64) -> bool {
    let now = Instant::now();
    with(|p| p.drop_scripted(|e| e.owner == owner && e.script_id() == Some(id), now))
}

/// A spec from `world.place`'s table values (the same rules as `prop.place`).
pub(crate) fn script_spec(model: &str, pos: [f64; 3], rot: [f64; 3], solid: bool, frozen: bool, distance: f64) -> Result<Spec, &'static str> {
    let model = parse_script_model(model).ok_or("world.place: model is \"0x\" and 16 hex digits")?;
    Spec::new(model, pos, rot, solid, frozen, distance).map_err(|why| match why {
        w if w.starts_with("server prop: ") => &w["server prop: ".len()..],
        w => w,
    })
}

/// Applies one `sixm:props1` message from the server (`snap`, `set`, or `del`).
/// Every field and array length is bounded and re-checked on the client before
/// entering [`Placer`]. Snapshots stage items until `done: true` and prune
/// replaced entries *before* inserting new ones so full-cap replacements never drop props.
pub(crate) fn apply_server_event(m: &Mod, args: &[serde_json::Value]) {
    let Some(obj) = args.first().and_then(|v| v.as_object()) else {
        return;
    };
    let Some(op) = obj.get("op").and_then(|v| v.as_str()) else {
        return;
    };
    let now = Instant::now();
    let mut logged_err = false;
    with(|p| match op {
        "snap" => {
            let reset = obj.get("reset").and_then(|v| v.as_bool()).unwrap_or(false);
            let done = obj.get("done").and_then(|v| v.as_bool()).unwrap_or(true);
            if reset {
                p.server_snap = Some(std::collections::BTreeMap::new());
            } else if p.server_snap.is_none() {
                return;
            }
            if let Some(items) = obj.get("items").and_then(|v| v.as_array())
                && let Some(staged) = p.server_snap.as_mut()
            {
                for item in items.iter().take(SERVER_ALL) {
                    let Some((id, owner, spec)) = parse_server_item(item) else {
                        if !logged_err {
                            m.log("map objects: ignored malformed server prop in snapshot");
                            logged_err = true;
                        }
                        continue;
                    };
                    if let Err(why) = stage_server_item(staged, id, owner, spec)
                        && !logged_err
                    {
                        m.log(&format!("map objects: [{owner}] {why}"));
                        logged_err = true;
                    }
                }
            }
            if done && let Some(staged) = p.server_snap.take() {
                let keep: std::collections::HashSet<u64> = staged.keys().copied().collect();
                p.retain_server_props(&keep, now);
                for (id, (owner, spec)) in staged {
                    if let Err(why) = p.set_server_prop(&owner, id, spec, now)
                        && !logged_err
                    {
                        m.log(&format!("map objects: [{owner}] {why}"));
                        logged_err = true;
                    }
                }
            }
        }
        "set" => {
            if let Some(items) = obj.get("items").and_then(|v| v.as_array()) {
                for item in items.iter().take(SERVER_ALL) {
                    let Some((id, owner, spec)) = parse_server_item(item) else {
                        if !logged_err {
                            m.log("map objects: ignored malformed server prop");
                            logged_err = true;
                        }
                        continue;
                    };
                    let res = if let Some(staged) = p.server_snap.as_mut() {
                        stage_server_item(staged, id, owner, spec)
                    } else {
                        p.set_server_prop(owner, id, spec, now)
                    };
                    if let Err(why) = res
                        && !logged_err
                    {
                        m.log(&format!("map objects: [{owner}] {why}"));
                        logged_err = true;
                    }
                }
            }
        }
        "del" => {
            if let Some(ids) = obj.get("ids").and_then(|v| v.as_array()) {
                let mut gone = std::collections::HashSet::with_capacity(ids.len().min(SERVER_ALL));
                for v in ids.iter().take(SERVER_ALL) {
                    if let Some(id) = v.as_u64().filter(|&id| id > 0) {
                        gone.insert(id);
                    }
                }
                if let Some(staged) = p.server_snap.as_mut() {
                    for id in gone {
                        staged.remove(&id);
                    }
                } else {
                    p.remove_server_props_batch(&gone, now);
                }
            }
        }
        _ => {}
    });
}

/// Immediately removes every server-placed prop (disconnect / server switch),
/// leaving `.map.json` entries untouched. Unconfirmed deletes and failed unloads
/// are retained until the engine confirms cleanup.
pub fn clear_server_props(m: &Mod) {
    let now = Instant::now();
    let (shown, models): (Vec<PendingDelete>, Vec<u64>) = with(|p| {
        p.server_snap = None;
        let mut guids = Vec::new();
        let mut models = Vec::new();
        let mut late = Vec::new();
        let mut any = false;
        p.entries.retain(|e| {
            if !e.is_server_prop() {
                return true;
            }
            any = true;
            match e.state {
                State::Shown { guid, .. } | State::Released { guid, .. } => {
                    let mut pd = entry_delete(e, guid, now);
                    if matches!(e.state, State::Released { .. })
                        && let Some(id) = e.server_id()
                        && let Some(off) = p.visual_offsets.get(&id)
                    {
                        pd.expected = Some([
                            e.spec.pos[0] + off.pos[0],
                            e.spec.pos[1] + off.pos[1],
                            e.spec.pos[2] + off.pos[2],
                        ]);
                    }
                    guids.push(pd);
                }
                State::Asked(r) => {
                    late.push((Spec { pos: r.pos, ..e.spec }, r.since.min(now)));
                    models.push(e.spec.model);
                }
                State::Loading(_) => models.push(e.spec.model),
                State::Away | State::Wait(_) | State::Lost | State::Refused => {}
            }
            false
        });
        p.visual_offsets.clear();
        if any {
            p.grid_dirty = true;
            p.live_dirty = true;
            p.client_prop_dirty = true;
            p.server_dirty = true;
            for (spec, since) in late {
                push_late(&mut p.late, spec, since);
            }
            p.survivors_rev = p.survivors_rev.wrapping_add(1);
        }
        models.sort_unstable();
        models.dedup();
        models.retain(|&model| !model_in_use(p, model, None));
        (guids, models)
    });
    let mut keep_deletes = Vec::new();
    for mut pd in shown {
        if pd.expected.is_some() || !step_delete(m, &mut pd, now) {
            keep_deletes.push(pd);
        }
    }
    let mut keep_unloads = Vec::new();
    for model in models {
        let mut ul = PendingUnload::new(model, now);
        if !step_unload(m, &mut ul, now) {
            keep_unloads.push(ul);
        }
    }
    if !keep_deletes.is_empty() || !keep_unloads.is_empty() {
        with(|p| {
            for pd in keep_deletes {
                push_pending_delete(&mut p.pending_deletes, pd);
            }
            for ul in keep_unloads {
                if !model_in_use(p, ul.model, None) {
                    push_pending_unload(&mut p.pending_unloads, ul);
                }
            }
            p.survivors_rev = p.survivors_rev.wrapping_add(1);
        });
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn recreate_server_props_in(p: &mut Placer, owners: &[String], now: Instant) {
    let mut to_retire = Vec::new();
    for e in &mut p.entries {
        if !e.is_server_prop() || !owners.iter().any(|o| o == &e.owner) || e.state == State::Away {
            continue;
        }
        let old_state = e.state;
        let spec = Spec { pos: stands_at(&p.visual_offsets, e), ..e.spec };
        e.reset_away();
        if let Some(id) = e.server_id() { p.visual_offsets.remove(&id); }
        to_retire.push((old_state, spec));
    }
    if !to_retire.is_empty() {
        for (state, spec) in to_retire {
            retire_entry_state(p, state, spec, now);
        }
        p.live_dirty = true;
    }
}

/// Retires any live or previously refused server-placed props owned by `owners` back to
/// `State::Away` so they respawn with freshly activated server custom models and grown boxes.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn recreate_server_props_for(owners: &[String]) {
    if owners.is_empty() {
        return;
    }
    let now = Instant::now();
    with(|p| recreate_server_props_in(p, owners, now));
}

/// The server props `wanted` in this game now (shown, or settled and released), with their
/// objects and the places the server gave them; for the interactions on them (`prop_prompts`).
pub(crate) fn server_objects(wanted: impl Fn(u64) -> bool) -> Vec<(u64, Guid, [f32; 3])> {
    with(|p| {
        ensure_server_idx(p);
        p.server_idx
            .iter()
            .filter_map(|&i| {
                let e = p.entries.get(i)?;
                let id = e.server_id().filter(|&id| wanted(id))?;
                let guid = e.state.guid().filter(|g| *g != Guid::NONE)?;
                Some((id, guid, e.spec.pos))
            })
            .collect()
    })
}

/// What [`has_unsettled_work`] and the unload handoff still hold, for the log: empty when
/// nothing.
fn unsettled_text(p: &Placer) -> String {
    #[cfg(windows)]
    let warm = p.warm.len();
    #[cfg(not(windows))]
    let warm = 0;
    let busy = p.entries.iter().filter(|e| !matches!(e.state, State::Away | State::Wait(_) | State::Lost | State::Refused)).count();
    let counts = [
        ("model(s) kept loaded", warm),
        ("delete(s)", p.pending_deletes.len()),
        ("unhide(s)", p.pending_unhides.len()),
        ("model unload(s)", p.pending_unloads.len()),
        ("late object(s)", p.late.len()),
        ("object(s) in the game or being made", busy),
        ("hide(s) made", p.hides.iter().filter(|h| h.made.is_some()).count()),
    ];
    let mut out: Vec<String> = counts.iter().filter(|(_, n)| *n > 0).map(|(what, n)| format!("{n} {what}")).collect();
    if let Some(h) = &p.unload_handoff {
        out.push(format!("an unload handoff{}", if h.pending_load.is_some() { " (an old ledger to read)" } else { "" }));
    }
    if p.pending_ledger_load.is_some() {
        out.push("a ledger to read".into());
    }
    if p.active_ledger_job.is_some() || !p.retired_ledger_jobs.is_empty() {
        out.push("a ledger file job".into());
    }
    out.join(", ")
}

/// What [`can_unload`] still waits for, for the log: empty when nothing.
pub(crate) fn unload_waits() -> String {
    with(|p| unsettled_text(p))
}

fn has_unsettled_work(p: &Placer) -> bool {
    #[cfg(windows)]
    if !p.warm.is_empty() { return true; }
    !p.pending_deletes.is_empty()
        || !p.pending_unhides.is_empty()
        || !p.pending_unloads.is_empty()
        || !p.late.is_empty()
        || p.unload_handoff.is_some()
        || p.pending_ledger_load.is_some()
        || p.active_ledger_job.is_some()
        || !p.retired_ledger_jobs.is_empty()
        || p.entries
            .iter()
            .any(|e| matches!(e.state, State::Shown { .. } | State::Released { .. } | State::Asked(_) | State::Loading(_)))
        || p.hides.iter().any(|h| h.made.is_some())
}

fn push_late(late: &mut Vec<(Spec, Instant)>, spec: Spec, since: Instant) {
    if let Some((_, prev)) = late
        .iter_mut()
        .find(|(s, _)| s.model == spec.model && s.pos == spec.pos)
    {
        *prev = (*prev).max(since);
    } else {
        late.push((spec, since));
    }
}

/// Extracts every active and already-pending cleanup item without pre-capping,
/// resetting entries/hides/queues while preserving any active unload handoff state.
/// Used by both [`clear`] and [`unload`].
fn take_all_for_cleanup(p: &mut Placer, now: Instant) -> UnloadSurvivors {
    let mut deletes = std::mem::take(&mut p.pending_deletes);
    let mut seen: std::collections::HashSet<_> = deletes.iter().map(|d| d.guid).collect();
    for e in &p.entries {
        if let Some(guid) = e.state.guid() && seen.insert(guid) {
            let mut pd = entry_delete(e, guid, now);
            if pd.expected.is_some() { pd.expected = Some(stands_at(&p.visual_offsets, e)); }
            deletes.push(pd);
        }
    }
    let mut unhides = std::mem::take(&mut p.pending_unhides);
    for h in &p.hides {
        if h.made.is_some() && !unhides.iter().any(|u| u.spec == h.spec) {
            unhides.push(PendingUnhide::new(h.spec, now));
        }
    }
    let mut unloads = std::mem::take(&mut p.pending_unloads);
    #[cfg(windows)]
    for (key, _) in p.warm.drain() { queue_unload(&mut unloads, key, now); }
    for e in &p.entries {
        if matches!(e.state, State::Asked(_) | State::Loading(_))
            && !unloads.iter().any(|u| u.model == e.spec.model)
        {
            unloads.push(PendingUnload::new(e.spec.model, now));
        }
    }
    let mut late = std::mem::take(&mut p.late);
    for e in &p.entries {
        if let State::Asked(r) = e.state {
            push_late(&mut late, Spec { pos: r.pos, ..e.spec }, r.since.min(now));
        }
    }
    let unload_handoff = p.unload_handoff.take();
    let ledger_handed_off = p.ledger_handed_off;
    let pending_ledger_load = p.pending_ledger_load.take();
    let active_ledger_job = p.active_ledger_job.take();
    let ledger_gen = p.ledger_gen;
    let survivors_rev = p.survivors_rev.wrapping_add(1);
    let known_absent_path = p.known_absent_path.take();
    let retired_ledger_jobs = std::mem::take(&mut p.retired_ledger_jobs);
    *p = Placer::default();
    p.unload_handoff = unload_handoff;
    p.ledger_handed_off = ledger_handed_off;
    p.pending_ledger_load = pending_ledger_load;
    p.active_ledger_job = active_ledger_job;
    p.ledger_gen = ledger_gen;
    p.survivors_rev = survivors_rev;
    p.known_absent_path = known_absent_path;
    p.retired_ledger_jobs = retired_ledger_jobs;
    UnloadSurvivors {
        deletes,
        unhides,
        unloads,
        late,
    }
}

#[derive(Default, Debug, PartialEq)]
struct CleanupLedger {
    deletes: Vec<(Guid, u64, u8, u8, u64)>,
    unhides: Vec<(HideSpec, u8)>,
    unloads: Vec<(u64, u8)>,
    late: Vec<(Spec, u64)>,
}

fn cleanup_counts_text(d: usize, u: usize, m: usize, l: usize) -> String {
    format!("{d} delete(s), {u} unhide(s), {m} model unload(s), {l} late sweep(s)")
}

impl CleanupLedger {
    fn is_empty(&self) -> bool {
        self.deletes.is_empty() && self.unhides.is_empty() && self.unloads.is_empty() && self.late.is_empty()
    }
    fn counts_text(&self) -> String {
        cleanup_counts_text(self.deletes.len(), self.unhides.len(), self.unloads.len(), self.late.len())
    }
}

fn render_cleanup_ledger(proc_id: ProcessInstance, ledger: &CleanupLedger) -> String {
    let mut out = format!("proc {} {:x}\n", proc_id.pid, proc_id.created);
    for &(g, model, ask, fail, wait_ms) in &ledger.deletes {
        out.push_str(&format!("del {:x} {:x} {:x} {} {} {}\n", g.low, g.high, model, ask, fail, wait_ms));
    }
    for &(s, att) in &ledger.unhides {
        out.push_str(&format!("unhide {:x} {:x} {:x} {:x} {:x} {}\n", s.model, s.pos[0].to_bits(), s.pos[1].to_bits(), s.pos[2].to_bits(), s.radius.to_bits(), att));
    }
    for &(model, att) in &ledger.unloads {
        out.push_str(&format!("unload {:x} {}\n", model, att));
    }
    for &(s, rem_ms) in &ledger.late {
        out.push_str(&format!("late {:x} {:x} {:x} {:x} {}\n", s.model, s.pos[0].to_bits(), s.pos[1].to_bits(), s.pos[2].to_bits(), rem_ms));
    }
    out
}

fn parse_cleanup_ledger(text: &str, proc_id: ProcessInstance) -> CleanupLedger {
    let mut out = CleanupLedger::default();
    if proc_id.pid == 0 || proc_id.created == 0 {
        return out;
    }
    let mut lines = text.lines();
    let Some(header) = lines.next() else { return out; };
    let mut hw = header.split_whitespace();
    if hw.next() != Some("proc")
        || hw.next().and_then(|s| s.parse::<u32>().ok()) != Some(proc_id.pid)
        || hw.next().and_then(|s| u64::from_str_radix(s, 16).ok()) != Some(proc_id.created)
        || hw.next().is_some()
    {
        return out;
    }
    let hex_u64 = |s: Option<&str>| u64::from_str_radix(s?, 16).ok();
    let hex_f32 = |s: Option<&str>| u32::from_str_radix(s?, 16).ok().map(f32::from_bits);
    let dec_u8 = |s: Option<&str>| s?.parse::<u8>().ok();
    let max_wait_ms = world::DeleteLedger::AGAIN_AFTER.as_millis() as u64;
    let max_late_ms = LATE_FOR.as_millis() as u64;
    let (mut seen_deletes, mut seen_unhides, mut seen_unloads) = (std::collections::HashSet::new(), std::collections::HashSet::new(), std::collections::HashSet::new());
    let mut seen_late: std::collections::HashMap<(u64, [u32; 3]), usize> = Default::default();
    for line in lines {
        let mut w = line.split_whitespace();
        match w.next() {
            Some("del") => {
                let (Some(low), Some(high), Some(model), Some(ask), Some(fail), Some(wait_ms)) =
                    (hex_u64(w.next()), hex_u64(w.next()), hex_u64(w.next()), dec_u8(w.next()), dec_u8(w.next()), w.next().and_then(|s| s.parse::<u64>().ok()))
                else { continue; };
                if w.next().is_some() { continue; }
                let guid = Guid { low, high };
                if guid != Guid::NONE && model != 0 && seen_deletes.insert((low, high)) {
                    out.deletes.push((guid, model, ask, fail, wait_ms.min(max_wait_ms)));
                }
            }
            Some("unhide") => {
                let (Some(model), Some(x), Some(y), Some(z), Some(r), Some(attempts)) =
                    (hex_u64(w.next()), hex_f32(w.next()), hex_f32(w.next()), hex_f32(w.next()), hex_f32(w.next()), dec_u8(w.next()))
                else { continue; };
                if w.next().is_some() { continue; }
                if let Ok(spec) = HideSpec::new(model, [f64::from(x), f64::from(y), f64::from(z)], f64::from(r))
                    && seen_unhides.insert((spec.model, spec.pos.map(f32::to_bits), spec.radius.to_bits()))
                {
                    out.unhides.push((spec, attempts));
                }
            }
            Some("unload") => {
                let (Some(model), Some(attempts)) = (hex_u64(w.next()), dec_u8(w.next())) else { continue; };
                if w.next().is_some() { continue; }
                if model != 0 && seen_unloads.insert(model) {
                    out.unloads.push((model, attempts));
                }
            }
            Some("late") => {
                let (Some(model), Some(x), Some(y), Some(z), Some(rem_ms)) =
                    (hex_u64(w.next()), hex_f32(w.next()), hex_f32(w.next()), hex_f32(w.next()), w.next().and_then(|s| s.parse::<u64>().ok()))
                else { continue; };
                if w.next().is_some() { continue; }
                let rem_ms = rem_ms.min(max_late_ms);
                if rem_ms > 0
                    && let Ok(spec) = Spec::new(model, [f64::from(x), f64::from(y), f64::from(z)], [0.0; 3], false, true, DEFAULT_DISTANCE)
                {
                    let key = (spec.model, spec.pos.map(f32::to_bits));
                    if let Some(&idx) = seen_late.get(&key) {
                        out.late[idx].1 = out.late[idx].1.max(rem_ms);
                    } else {
                        seen_late.insert(key, out.late.len());
                        out.late.push((spec, rem_ms));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

#[derive(Default)]
struct UnloadSurvivors {
    deletes: Vec<PendingDelete>,
    unhides: Vec<PendingUnhide>,
    unloads: Vec<PendingUnload>,
    late: Vec<(Spec, Instant)>,
}

impl UnloadSurvivors {
    fn is_empty(&self) -> bool {
        self.deletes.is_empty() && self.unhides.is_empty() && self.unloads.is_empty() && self.late.is_empty()
    }
    fn counts_text(&self) -> String {
        cleanup_counts_text(self.deletes.len(), self.unhides.len(), self.unloads.len(), self.late.len())
    }
}

fn merge_ledger_into_queues(ledger: CleanupLedger, queues: &mut UnloadSurvivors, now: Instant) {
    for (guid, model, ask_attempts, fail_attempts, wait_ms) in ledger.deletes {
        let mut pd = PendingDelete::new(guid, model, now);
        pd.ask_attempts = ask_attempts;
        pd.fail_attempts = fail_attempts;
        pd.logged_stuck =
            ask_attempts >= DELETE_MAX_ATTEMPTS || fail_attempts >= DELETE_FAIL_MAX_ATTEMPTS;
        if wait_ms > 0 {
            // Preserve DELETE_OBJECT cooldown across a fast DLL reload so we probe
            // for retirement on the next look without issuing a duplicate delete.
            let wait = Duration::from_millis(wait_ms);
            let elapsed = world::DeleteLedger::AGAIN_AFTER.saturating_sub(wait);
            pd.last_ask = Some(now.checked_sub(elapsed).unwrap_or(now));
            pd.cooldown_until = Some(now + wait);
            pd.next_try = now + wait;
        }
        push_pending_delete(&mut queues.deletes, pd);
    }
    for (spec, attempts) in ledger.unhides {
        let mut uh = PendingUnhide::new(spec, now);
        uh.attempts = attempts;
        uh.logged_stuck = attempts >= CLEANUP_MAX_ATTEMPTS;
        push_pending_unhide(&mut queues.unhides, uh);
    }
    for (model, attempts) in ledger.unloads {
        let mut ul = PendingUnload::new(model, now);
        ul.attempts = attempts;
        ul.logged_stuck = attempts >= CLEANUP_MAX_ATTEMPTS;
        push_pending_unload(&mut queues.unloads, ul);
    }
    for (spec, rem_ms) in ledger.late {
        let elapsed = LATE_FOR.saturating_sub(Duration::from_millis(rem_ms));
        let since = now.checked_sub(elapsed).unwrap_or(now);
        push_late(&mut queues.late, spec, since);
    }
}

fn apply_leftovers(p: &mut Placer, ledger: CleanupLedger, now: Instant) {
    p.ledger_handed_off = false;
    let mut hydrated = UnloadSurvivors::default();
    merge_ledger_into_queues(ledger, &mut hydrated, now);
    for pd in hydrated.deletes {
        push_pending_delete(&mut p.pending_deletes, pd);
    }
    for uh in hydrated.unhides {
        if !adopt_active_hide(&mut p.hides, &p.leaving, uh.spec, now) {
            push_pending_unhide(&mut p.pending_unhides, uh);
        }
    }
    for ul in hydrated.unloads {
        if !model_in_use(p, ul.model, None) {
            push_pending_unload(&mut p.pending_unloads, ul);
        }
    }
    for (spec, since) in hydrated.late {
        push_late(&mut p.late, spec, since);
    }
    p.survivors_rev = p.survivors_rev.wrapping_add(1);
}

fn build_cleanup_ledger(survivors: &UnloadSurvivors, now: Instant) -> CleanupLedger {
    let mut ledger = CleanupLedger::default();
    let max_wait_ms = world::DeleteLedger::AGAIN_AFTER.as_millis() as u64;
    for pd in &survivors.deletes {
        if pd.expected.is_some() { continue; }
        let wait_ms = delete_cooldown_rem(pd, now)
            .as_millis()
            .min(u128::from(max_wait_ms)) as u64;
        ledger
            .deletes
            .push((pd.guid, pd.model, pd.ask_attempts, pd.fail_attempts, wait_ms));
    }
    for uh in &survivors.unhides {
        ledger.unhides.push((uh.spec, uh.attempts));
    }
    for ul in &survivors.unloads {
        ledger.unloads.push((ul.model, ul.attempts));
    }
    for &(spec, since) in &survivors.late {
        let rem = LATE_FOR
            .saturating_sub(now.saturating_duration_since(since))
            .as_millis() as u64;
        if rem > 0 {
            if let Some((_, prev)) = ledger
                .late
                .iter_mut()
                .find(|(s, _)| s.model == spec.model && s.pos == spec.pos)
            {
                *prev = (*prev).max(rem);
            } else {
                ledger.late.push((spec, rem));
            }
        }
    }
    ledger
}

#[cfg(windows)]
fn atomic_replace_file(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    let to_wide = |p: &std::path::Path| -> std::io::Result<Vec<u16>> {
        let mut w: Vec<u16> = p.as_os_str().encode_wide().collect();
        if w.contains(&0) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "path contains interior NUL",
            ));
        }
        w.push(0);
        Ok(w)
    };
    let src_w = to_wide(src)?;
    let dst_w = to_wide(dst)?;
    let ok = unsafe {
        MoveFileExW(
            src_w.as_ptr(),
            dst_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn atomic_replace_file(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::rename(src, dst)
}

fn write_cleanup_ledger(path: &std::path::Path, proc_id: ProcessInstance, ledger: &CleanupLedger) -> std::io::Result<()> {
    use std::io::Write;
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if proc_id.pid == 0 || proc_id.created == 0 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "missing process-instance identity"));
    }
    let data = render_cleanup_ledger(proc_id, ledger);
    if data.len() > CLEANUP_LEDGER_MAX_BYTES {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "cleanup ledger exceeds size limit"));
    }
    let name = path.file_name().and_then(|n| n.to_str()).filter(|n| !n.is_empty())
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid ledger path"))?;
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| std::path::Path::new("."));
    std::fs::create_dir_all(parent)?;
    let mut created = None;
    for _ in 0..16 {
        let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = parent.join(format!(".{name}.{}.{:x}.{seq}.tmp", proc_id.pid, proc_id.created));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(file) => { created = Some((tmp, file)); break; }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    let (tmp, mut file) = created.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::AlreadyExists, "could not allocate unique temp file"))?;
    let write_res = (|| -> std::io::Result<()> { file.write_all(data.as_bytes())?; file.sync_all() })();
    drop(file);
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = atomic_replace_file(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

#[derive(Debug)]
enum LedgerReadError {
    NotFound,
    /// Exceeds `CLEANUP_LEDGER_MAX_BYTES` or invalid UTF-8: safe to discard.
    Corrupt(&'static str),
    /// Potentially transient filesystem I/O error (e.g. sharing violation, temporary lock,
    /// permission error). Preserve the ledger file on disk and retry rather than dropping receipts.
    Io(std::io::Error),
}

fn read_cleanup_ledger_bounded(path: &std::path::Path) -> Result<String, LedgerReadError> {
    use std::io::Read;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(LedgerReadError::NotFound),
        Err(e) => return Err(LedgerReadError::Io(e)),
    };
    let mut buf = Vec::new();
    if let Err(e) = file
        .take((CLEANUP_LEDGER_MAX_BYTES + 1) as u64)
        .read_to_end(&mut buf)
    {
        return Err(LedgerReadError::Io(e));
    }
    if buf.len() > CLEANUP_LEDGER_MAX_BYTES {
        return Err(LedgerReadError::Corrupt("cleanup ledger exceeds size limit"));
    }
    String::from_utf8(buf).map_err(|_| LedgerReadError::Corrupt("cleanup ledger is not UTF-8"))
}

fn next_ledger_gen(p: &mut Placer) -> u64 {
    p.ledger_gen = p.ledger_gen.wrapping_add(1).max(1);
    p.ledger_gen
}

fn reap_retired_jobs(p: &mut Placer) {
    p.retired_ledger_jobs.retain_mut(|j| j.poll_finished().is_none());
}

fn take_pending_queues(p: &mut Placer) -> UnloadSurvivors {
    UnloadSurvivors {
        deletes: std::mem::take(&mut p.pending_deletes),
        unhides: std::mem::take(&mut p.pending_unhides),
        unloads: std::mem::take(&mut p.pending_unloads),
        late: std::mem::take(&mut p.late),
    }
}

fn restore_unload_survivors(p: &mut Placer, survivors: UnloadSurvivors, handoff: UnloadHandoff, now: Instant) {
    for pd in survivors.deletes {
        push_pending_delete(&mut p.pending_deletes, pd);
    }
    for uh in survivors.unhides {
        if !adopt_active_hide(&mut p.hides, &p.leaving, uh.spec, now) {
            push_pending_unhide(&mut p.pending_unhides, uh);
        }
    }
    for ul in survivors.unloads {
        if !model_in_use(p, ul.model, None) {
            push_pending_unload(&mut p.pending_unloads, ul);
        }
    }
    for (spec, since) in survivors.late {
        push_late(&mut p.late, spec, since);
    }
    p.unload_handoff = Some(handoff);
}

fn sweep_late_for_unload(
    m: &Mod,
    deletes: &mut Vec<PendingDelete>,
    late: &mut Vec<(Spec, Instant)>,
    now: Instant,
) {
    let mut taken: Vec<Guid> = deletes.iter().map(|d| d.guid).collect();
    let mut kept: Vec<(Spec, Instant)> = Vec::new();
    for (spec, since) in std::mem::take(late) {
        if LATE_FOR
            .saturating_sub(now.saturating_duration_since(since))
            .as_millis()
            == 0
        {
            continue;
        }
        if let Some((g, _)) = made_late(m, &spec, &taken, since) {
            push_pending_delete(deletes, PendingDelete::new(g, spec.model, now));
            taken.push(g);
            continue;
        }
        push_late(&mut kept, spec, since);
    }
    *late = kept;
}

fn run_ledger_op_bg(
    op: LedgerOp,
    stop: &std::sync::atomic::AtomicBool,
) -> (LedgerJobKind, std::path::PathBuf, BgLedgerOutcome) {
    match op {
        LedgerOp::Read { path, proc_id, unlink_on_load } => {
            let outcome = if stop.load(std::sync::atomic::Ordering::Acquire) {
                BgLedgerOutcome::Canceled
            } else {
                match read_cleanup_ledger_bounded(&path) {
                    Ok(text) => {
                        let ledger = parse_cleanup_ledger(&text, proc_id);
                        if !unlink_on_load || stop.load(std::sync::atomic::Ordering::Acquire) {
                            BgLedgerOutcome::Loaded { ledger, unlinked: false }
                        } else {
                            let unlinked = match std::fs::remove_file(&path) {
                                Ok(()) => true,
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
                                Err(_) => false,
                            };
                            BgLedgerOutcome::Loaded { ledger, unlinked }
                        }
                    }
                    Err(LedgerReadError::NotFound) => BgLedgerOutcome::NotFound,
                    Err(LedgerReadError::Corrupt(why)) => {
                        if stop.load(std::sync::atomic::Ordering::Acquire) {
                            BgLedgerOutcome::Canceled
                        } else {
                            let _ = std::fs::remove_file(&path);
                            BgLedgerOutcome::Corrupt(why)
                        }
                    }
                    Err(LedgerReadError::Io(e)) => BgLedgerOutcome::Io(e.to_string()),
                }
            };
            (LedgerJobKind::Read, path, outcome)
        }
        LedgerOp::Write { path, proc_id, ledger, revision } => {
            let outcome = match write_cleanup_ledger(&path, proc_id, &ledger) {
                Ok(()) => BgLedgerOutcome::Written { revision },
                Err(e) => BgLedgerOutcome::Io(e.to_string()),
            };
            (LedgerJobKind::Write, path, outcome)
        }
        LedgerOp::Unlink { path } => {
            let outcome = match std::fs::remove_file(&path) {
                Ok(()) => BgLedgerOutcome::Unlinked,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => BgLedgerOutcome::Unlinked,
                Err(e) => BgLedgerOutcome::Io(e.to_string()),
            };
            (LedgerJobKind::Unlink, path, outcome)
        }
    }
}

fn spawn_ledger_job(generation: u64, op: LedgerOp) -> Result<LedgerJob, std::io::Error> {
    let (kind, path_copy) = match &op {
        LedgerOp::Read { path, .. } => (LedgerJobKind::Read, path.clone()),
        LedgerOp::Write { path, .. } => (LedgerJobKind::Write, path.clone()),
        LedgerOp::Unlink { path } => (LedgerJobKind::Unlink, path.clone()),
    };
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop = std::sync::Arc::clone(&cancel);
    let (tx, rx) = std::sync::mpsc::sync_channel::<BgLedgerReply>(1);
    let thread = std::thread::Builder::new()
        .name("map-objects-ledger".into())
        .spawn(move || {
            let (kind, path, outcome) = run_ledger_op_bg(op, &stop);
            let _ = tx.send(BgLedgerReply { generation, kind, path, outcome });
        })?;
    Ok(LedgerJob {
        generation,
        kind,
        path: path_copy,
        cancel,
        rx,
        thread: Some(thread),
    })
}

/// Applies one finished background worker result during unload / `can_unload()`.
/// Retains receipts until `Write` acknowledges commit for the current `survivors_rev`.
/// Returns `true` if a `Read` reply just failed with recoverable `Io`.
fn apply_unload_reply(
    p: &mut Placer,
    handoff: &mut UnloadHandoff,
    queues: &mut UnloadSurvivors,
    reply: BgLedgerReply,
    now: Instant,
) -> bool {
    let m = &handoff.m;
    match reply.kind {
        LedgerJobKind::Write => {
            if handoff.write_gen != Some(reply.generation) {
                return false;
            }
            handoff.write_gen = None;
            match reply.outcome {
                BgLedgerOutcome::Written { revision } => {
                    p.known_absent_path = None;
                    if revision == p.survivors_rev
                        && handoff.pending_load.is_none()
                        && p.entries.is_empty()
                        && p.hides.is_empty()
                    {
                        m.log(&format!("map objects: unload kept {} for reload cleanup", queues.counts_text()));
                        *queues = UnloadSurvivors::default();
                        p.ledger_handed_off = true;
                        if handoff.deferred_unlink.as_deref() == Some(reply.path.as_path()) {
                            handoff.deferred_unlink = None;
                        }
                    } else {
                        handoff.next_write_try = now;
                    }
                }
                BgLedgerOutcome::Io(err) => {
                    handoff.write_attempts = handoff.write_attempts.saturating_add(1);
                    if !handoff.logged_write_err {
                        handoff.logged_write_err = true;
                        m.log(&format!("map objects: failed to persist reload cleanup ledger ({}): {err}; keeping receipts alive until handoff succeeds or cleanup settles", queues.counts_text()));
                    }
                    handoff.next_write_try = now + cleanup_retry_delay(handoff.write_attempts);
                }
                _ => {
                    handoff.next_write_try = now + CLEANUP_RETRY_AFTER;
                }
            }
            false
        }
        LedgerJobKind::Unlink => {
            if handoff.unlink_gen != Some(reply.generation) {
                return false;
            }
            handoff.unlink_gen = None;
            match reply.outcome {
                BgLedgerOutcome::Unlinked => {
                    p.known_absent_path = Some(reply.path.clone());
                    if handoff.deferred_unlink.as_deref() == Some(reply.path.as_path()) {
                        handoff.deferred_unlink = None;
                    }
                    handoff.unlink_attempts = 0;
                }
                BgLedgerOutcome::Io(err) => {
                    handoff.unlink_attempts = handoff.unlink_attempts.saturating_add(1);
                    if !handoff.logged_unlink_err {
                        handoff.logged_unlink_err = true;
                        m.log(&format!(
                            "map objects: failed to remove stale reload cleanup ledger: {err}"
                        ));
                    }
                    if handoff.unlink_attempts >= UNLINK_MAX_ATTEMPTS {
                        handoff.deferred_unlink = None;
                        p.known_absent_path = Some(reply.path);
                    } else {
                        handoff.next_write_try = now + cleanup_retry_delay(handoff.unlink_attempts);
                    }
                }
                _ => {
                    handoff.unlink_attempts = handoff.unlink_attempts.saturating_add(1);
                    handoff.next_write_try = now + CLEANUP_RETRY_AFTER;
                }
            }
            false
        }
        LedgerJobKind::Read => {
            let Some(mut pl) = handoff.pending_load.take() else {
                return false;
            };
            if reply.generation != pl.generation {
                handoff.pending_load = Some(pl);
                return false;
            }
            match reply.outcome {
                BgLedgerOutcome::Loaded { ledger, unlinked } => {
                    if !ledger.is_empty() {
                        m.log(&format!("map objects: merged {} from background reload ledger before unload", ledger.counts_text()));
                        merge_ledger_into_queues(ledger, queues, now);
                        p.survivors_rev = p.survivors_rev.wrapping_add(1);
                    }
                    if unlinked {
                        p.known_absent_path = Some(reply.path);
                    } else {
                        p.known_absent_path = None;
                        handoff.deferred_unlink = Some(reply.path);
                    }
                    handoff.next_write_try = now;
                    false
                }
                BgLedgerOutcome::NotFound => {
                    p.known_absent_path = Some(reply.path);
                    handoff.next_write_try = now;
                    false
                }
                BgLedgerOutcome::Corrupt(why) => {
                    m.log(&format!("map objects: ignoring corrupt cleanup ledger: {why}"));
                    p.known_absent_path = Some(reply.path);
                    handoff.next_write_try = now;
                    false
                }
                BgLedgerOutcome::Io(err) => {
                    p.known_absent_path = None;
                    if !pl.logged_io_err {
                        pl.logged_io_err = true;
                        m.log(&format!(
                            "map objects: temporarily could not read cleanup ledger ({err}); preserving file and retrying"
                        ));
                    }
                    pl.attempts = pl.attempts.saturating_add(1);
                    pl.next_try = now + cleanup_retry_delay(pl.attempts);
                    handoff.pending_load = Some(pl);
                    true
                }
                BgLedgerOutcome::Canceled | _ => {
                    p.known_absent_path = None;
                    pl.next_try = now;
                    handoff.pending_load = Some(pl);
                    false
                }
            }
        }
    }
}

/// Released receipts cannot go into the old ledger (it has no position).
/// Rotate the small batch so blocked rows cannot starve other receipts.
fn drain_released_on_unload(m: &Mod, mut released: Vec<PendingDelete>, now: Instant) -> Vec<PendingDelete> {
    let started = clock::now();
    let mut cursor = 0;
    drain_delete_slice(&mut released, &mut cursor, || clock::since(started) >= DELETE_SLICE,
        |pd| step_delete(m, pd, now));
    if !released.is_empty() {
        let next = cursor % released.len();
        released.rotate_left(next);
    }
    released
}

fn drain_unload_natives(m: &Mod, mut queues: UnloadSurvivors, now: Instant) -> UnloadSurvivors {
    sweep_late_for_unload(m, &mut queues.deletes, &mut queues.late, now);

    let mut survivors = UnloadSurvivors {
        deletes: Vec::new(),
        unhides: Vec::new(),
        unloads: Vec::new(),
        late: queues.late,
    };
    let (released, ordinary): (Vec<_>, Vec<_>) = queues.deletes.into_iter().partition(|pd| pd.expected.is_some());
    survivors.deletes = drain_released_on_unload(m, released, now);
    for mut pd in ordinary {
        let mut confirmed_gone = false;
        let mut probe_failed = false;
        let mut delete_failed = false;
        let mut asked_this_unload = false;
        for _ in 0..UNLOAD_IMMEDIATE_TRIES {
            match world::existence(m, pd.guid) {
                Some(false) => {
                    confirmed_gone = true;
                    break;
                }
                None => {
                    probe_failed = true;
                    continue;
                }
                Some(true) => {}
            }
            match same_owned_object(m, pd.guid, pd.model) {
                Some(false) => {
                    confirmed_gone = true;
                    break;
                }
                None => {
                    probe_failed = true;
                    continue;
                }
                Some(true) => {}
            }
            probe_failed = false;
            if !delete_cooldown_rem(&pd, now).is_zero() {
                break;
            }
            match world::try_delete_object(m, pd.guid, now) {
                world::DeleteObjectOutcome::Asked => {
                    asked_this_unload = true;
                    pd.last_ask = Some(now);
                    pd.cooldown_until = Some(now + world::DeleteLedger::AGAIN_AFTER);
                    pd.ask_attempts = pd.ask_attempts.saturating_add(1);
                    pd.next_try = now + world::DeleteLedger::AGAIN_AFTER;
                    if world::existence(m, pd.guid) == Some(false) {
                        confirmed_gone = true;
                    }
                    break;
                }
                world::DeleteObjectOutcome::Throttled => {
                    asked_this_unload = true;
                    pd.last_ask = Some(now);
                    if pd.cooldown_until.is_none_or(|until| now >= until) {
                        pd.cooldown_until = Some(now + world::DeleteLedger::AGAIN_AFTER);
                    }
                    pd.next_try = pd.next_try.max(now + world::DeleteLedger::AGAIN_AFTER);
                    break;
                }
                world::DeleteObjectOutcome::Failed => {
                    delete_failed = true;
                }
            }
        }
        if confirmed_gone {
            continue;
        }
        if probe_failed || (!asked_this_unload && delete_failed) {
            pd.fail_attempts = pd.fail_attempts.saturating_add(1);
            pd.next_try = pd.next_try.max(now + cleanup_retry_delay(pd.fail_attempts));
        } else {
            let rem = delete_cooldown_rem(&pd, now);
            if !rem.is_zero() {
                pd.next_try = pd.next_try.max(now + rem);
            }
        }
        log_delete_stuck(m, &mut pd, now);
        survivors.deletes.push(pd);
    }

    for mut uh in queues.unhides {
        if (0..UNLOAD_IMMEDIATE_TRIES).any(|_| unhide(m, &uh.spec)) {
            continue;
        }
        uh.attempts = uh.attempts.saturating_add(1);
        uh.next_try = now + cleanup_retry_delay(uh.attempts);
        log_unhide_stuck(m, &mut uh, now);
        survivors.unhides.push(uh);
    }

    for mut ul in queues.unloads {
        if (0..UNLOAD_IMMEDIATE_TRIES).any(|_| unload_model(m, ul.model)) {
            continue;
        }
        ul.attempts = ul.attempts.saturating_add(1);
        ul.next_try = now + cleanup_retry_delay(ul.attempts);
        log_unload_stuck(m, &mut ul, now);
        survivors.unloads.push(ul);
    }
    survivors
}

fn step_unload_natives(m: &Mod, mut queues: UnloadSurvivors, now: Instant) -> UnloadSurvivors {
    sweep_late_for_unload(m, &mut queues.deletes, &mut queues.late, now);
    let (released, mut ordinary): (Vec<_>, Vec<_>) = queues.deletes.into_iter().partition(|pd| pd.expected.is_some());
    ordinary.retain_mut(|pd| {
        if pd.last_ask.is_none() && now < pd.next_try { return true; }
        !step_delete(m, pd, now)
    });
    queues.deletes = ordinary;
    queues.deletes.extend(drain_released_on_unload(m, released, now));
    queues.unhides.retain_mut(|uh| now < uh.next_try || !step_unhide(m, uh, now));
    queues.unloads.retain_mut(|ul| now < ul.next_try || !step_unload(m, ul, now));
    queues
}

fn take_handoff_for_unload(
    m: &Mod,
    p: &mut Placer,
    path: Option<std::path::PathBuf>,
    proc_id: Option<ProcessInstance>,
    now: Instant,
) -> UnloadHandoff {
    let mut handoff = match p.unload_handoff.take() {
        Some(mut prev) => {
            prev.m = m.clone();
            if path.is_some() {
                prev.path = path;
            }
            if proc_id.is_some() {
                prev.proc_id = proc_id;
            }
            prev
        }
        None => UnloadHandoff::new(m.clone(), path, proc_id, None, now),
    };
    if let Some(newer) = p.pending_ledger_load.take()
        && let Some(older) = handoff.pending_load.replace(newer)
        && let Some(job) = p.active_ledger_job.take()
    {
        if job.kind == LedgerJobKind::Read && job.generation == older.generation {
            job.cancel();
            p.retired_ledger_jobs.push(job);
        } else {
            p.active_ledger_job = Some(job);
        }
    }
    handoff
}

struct UnloadWork {
    handoff: UnloadHandoff,
    queues: UnloadSurvivors,
    just_failed_read_io: bool,
}

fn begin_unload_drain(
    m: &Mod,
    p: &mut Placer,
    path: Option<std::path::PathBuf>,
    proc_id: Option<ProcessInstance>,
    now: Instant,
) -> Option<UnloadWork> {
    // Stock scenery a script hid by its handle: put back now, as on a
    // disconnect. A map hide's model hide goes with the drain below, but
    // this entity's own flags have nothing else to restore them.
    p.scenery.restore_unused(m, &[]);
    reap_retired_jobs(p);
    if p.unload_handoff.is_some() && p.entries.is_empty() && p.hides.is_empty() {
        return None;
    }
    if p.ledger_handed_off && !has_unsettled_work(p) {
        return None;
    }
    let mut queues = take_all_for_cleanup(p, now);
    let mut handoff = take_handoff_for_unload(m, p, path, proc_id, now);
    let mut just_failed_read_io = false;
    if let Some(mut job) = p.active_ledger_job.take() {
        if let Some(reply) = job.poll_finished() {
            just_failed_read_io = apply_unload_reply(p, &mut handoff, &mut queues, reply, now);
        } else {
            p.active_ledger_job = Some(job);
        }
    }
    Some(UnloadWork {
        handoff,
        queues,
        just_failed_read_io,
    })
}

fn finish_unload_drain(
    p: &mut Placer,
    mut handoff: UnloadHandoff,
    drained: UnloadSurvivors,
    just_failed_read_io: bool,
    now: Instant,
) -> bool {
    p.survivors_rev = p.survivors_rev.wrapping_add(1);
    if !drained.is_empty()
        && p.active_ledger_job.is_none()
        && p.retired_ledger_jobs.is_empty()
        && let Some(pl) = handoff.pending_load.as_mut()
    {
        if !handoff.logged_pending_read_defer {
            handoff.logged_pending_read_defer = true;
            handoff.m.log(&format!("map objects: previous reload cleanup ledger is still unreadable; deferring unload to preserve unread receipts alongside {}", drained.counts_text()));
        }
        if !just_failed_read_io {
            pl.next_try = now;
        }
    }
    finish_poll_unload(p, handoff, drained, now)
}

enum PollBegin {
    Done(bool),
    RunNatives {
        handoff: UnloadHandoff,
        queues: UnloadSurvivors,
    },
}

fn begin_poll_unload(p: &mut Placer, now: Instant) -> PollBegin {
    reap_retired_jobs(p);
    let Some(mut handoff) = p.unload_handoff.take() else {
        return PollBegin::Done(!has_unsettled_work(p));
    };
    let mut queues = take_pending_queues(p);
    if let Some(mut job) = p.active_ledger_job.take() {
        if let Some(reply) = job.poll_finished() {
            let _ = apply_unload_reply(p, &mut handoff, &mut queues, reply, now);
        } else {
            let pause_natives = matches!(job.kind, LedgerJobKind::Write | LedgerJobKind::Unlink);
            p.active_ledger_job = Some(job);
            if pause_natives {
                restore_unload_survivors(p, queues, handoff, now);
                return PollBegin::Done(false);
            }
        }
    }
    if queues.is_empty() {
        return PollBegin::Done(finish_poll_unload(p, handoff, queues, now));
    }
    PollBegin::RunNatives { handoff, queues }
}

fn finish_poll_unload(
    p: &mut Placer,
    mut handoff: UnloadHandoff,
    mut queues: UnloadSurvivors,
    now: Instant,
) -> bool {
    reap_retired_jobs(p);
    queues.late.retain(|(_, since)| {
        LATE_FOR
            .saturating_sub(now.saturating_duration_since(*since))
            .as_millis()
            > 0
    });
    if p.active_ledger_job.is_some() || !p.retired_ledger_jobs.is_empty() {
        restore_unload_survivors(p, queues, handoff, now);
        return false;
    }
    if queues.is_empty() {
        if handoff.pending_load.is_some() {
            handoff.pending_load = None;
            handoff.deferred_unlink = None;
            p.ledger_handed_off = true;
            return !has_unsettled_work(p);
        }
        let unlink_path = if let Some(dp) = handoff.deferred_unlink.clone() {
            (p.known_absent_path.as_deref() != Some(dp.as_path())).then_some(dp)
        } else if !p.ledger_handed_off && handoff.proc_id.is_some() {
            handoff
                .path
                .as_ref()
                .filter(|path| p.known_absent_path.as_deref() != Some(path.as_path()))
                .cloned()
        } else {
            None
        };
        let Some(path) = unlink_path else {
            return !has_unsettled_work(p);
        };
        if handoff.unlink_attempts > 0 && now < handoff.next_write_try {
            p.unload_handoff = Some(handoff);
            return false;
        }
        let job_gen = next_ledger_gen(p);
        match spawn_ledger_job(job_gen, LedgerOp::Unlink { path: path.clone() }) {
            Ok(job) => {
                p.active_ledger_job = Some(job);
                handoff.unlink_gen = Some(job_gen);
                p.unload_handoff = Some(handoff);
                return false;
            }
            Err(e) => {
                handoff.unlink_attempts = handoff.unlink_attempts.saturating_add(1);
                if !handoff.logged_unlink_err {
                    handoff.logged_unlink_err = true;
                    handoff.m.log(&format!(
                        "map objects: could not start background cleanup ledger unlink ({e})"
                    ));
                }
                if handoff.unlink_attempts >= UNLINK_MAX_ATTEMPTS {
                    p.known_absent_path = Some(path);
                    return !has_unsettled_work(p);
                }
                handoff.next_write_try = now + cleanup_retry_delay(handoff.unlink_attempts);
                p.unload_handoff = Some(handoff);
                return false;
            }
        }
    }
    if let Some(pl) = handoff.pending_load.as_mut() {
        if now >= pl.next_try {
            let defer_unlink = handoff.path.as_deref() == Some(pl.path.as_path())
                && handoff.proc_id.is_some()
                && !p.ledger_handed_off;
            match spawn_ledger_job(
                pl.generation,
                LedgerOp::Read {
                    path: pl.path.clone(),
                    proc_id: pl.proc_id,
                    unlink_on_load: !defer_unlink,
                },
            ) {
                Ok(job) => p.active_ledger_job = Some(job),
                Err(e) => {
                    pl.attempts = pl.attempts.saturating_add(1);
                    if !pl.logged_io_err {
                        pl.logged_io_err = true;
                        handoff.m.log(&format!(
                            "map objects: could not start background cleanup ledger read ({e}); preserving file and retrying"
                        ));
                    }
                    pl.next_try = now + cleanup_retry_delay(pl.attempts);
                }
            }
        }
        restore_unload_survivors(p, queues, handoff, now);
        return false;
    }
    if queues.deletes.iter().any(|pd| pd.expected.is_some()) {
        restore_unload_survivors(p, queues, handoff, now);
        return false;
    }
    let (Some(path), Some(proc_id)) = (handoff.path.clone(), handoff.proc_id) else {
        if !handoff.logged_write_err {
            handoff.logged_write_err = true;
            let why = if handoff.path.is_none() { "no data directory" } else { "no verified process identity" };
            handoff.m.log(&format!("map objects: {why} to persist {}; keeping receipts alive until cleanup settles", queues.counts_text()));
        }
        restore_unload_survivors(p, queues, handoff, now);
        return false;
    };
    if now >= handoff.next_write_try {
        let ledger = build_cleanup_ledger(&queues, now);
        let job_gen = next_ledger_gen(p);
        let revision = p.survivors_rev;
        match spawn_ledger_job(
            job_gen,
            LedgerOp::Write {
                path,
                proc_id,
                ledger,
                revision,
            },
        ) {
            Ok(job) => {
                p.known_absent_path = None;
                p.active_ledger_job = Some(job);
                handoff.write_gen = Some(job_gen);
            }
            Err(e) => {
                handoff.write_attempts = handoff.write_attempts.saturating_add(1);
                if !handoff.logged_write_err {
                    handoff.logged_write_err = true;
                    handoff.m.log(&format!(
                        "map objects: failed to start background cleanup ledger write ({e}); keeping receipts alive until handoff succeeds or cleanup settles"
                    ));
                }
                handoff.next_write_try = now + cleanup_retry_delay(handoff.write_attempts);
            }
        }
    }
    restore_unload_survivors(p, queues, handoff, now);
    false
}

#[cfg(test)]
fn unload_drain(
    m: &Mod,
    queues: UnloadSurvivors,
    path: Option<&std::path::Path>,
    proc_id: Option<ProcessInstance>,
    now: Instant,
) -> CleanupLedger {
    let drained = drain_unload_natives(m, queues, now);
    let ledger = build_cleanup_ledger(&drained, now);
    if let Some(path) = path {
        let mut p = Placer::default();
        let handoff = UnloadHandoff::new(m.clone(), Some(path.to_path_buf()), proc_id, None, now);
        if !finish_unload_drain(&mut p, handoff, drained, false, now) {
            let deadline = Instant::now() + Duration::from_secs(3);
            while !poll_unload_placer(&mut p, now) {
                assert!(Instant::now() < deadline, "unload_drain background worker timed out");
                std::thread::yield_now();
            }
        }
    }
    ledger
}

#[cfg(test)]
fn unload_placer(
    m: &Mod,
    p: &mut Placer,
    path: Option<std::path::PathBuf>,
    proc_id: Option<ProcessInstance>,
    now: Instant,
) -> bool {
    let Some(work) = begin_unload_drain(m, p, path, proc_id, now) else {
        return !has_unsettled_work(p);
    };
    let drained = drain_unload_natives(m, work.queues, now);
    finish_unload_drain(p, work.handoff, drained, work.just_failed_read_io, now)
}

#[cfg(test)]
fn poll_unload_placer(p: &mut Placer, now: Instant) -> bool {
    match begin_poll_unload(p, now) {
        PollBegin::Done(ready) => ready,
        PollBegin::RunNatives { handoff, queues } => {
            let queues = step_unload_natives(&handoff.m, queues, now);
            p.survivors_rev = p.survivors_rev.wrapping_add(1);
            finish_poll_unload(p, handoff, queues, now)
        }
    }
}

fn finish_legacy_unload_workers() {
    for _ in 0..4 {
        let waited = with(|p| {
            let mut any = false;
            for mut j in std::mem::take(&mut p.retired_ledger_jobs) {
                let _ = j.wait_finished();
                any = true;
            }
            if let Some(j) = p.active_ledger_job.as_mut() {
                if let Some(thread) = j.thread.take() {
                    let _ = thread.join();
                }
                any = true;
            }
            any
        });
        if !waited || can_unload() {
            break;
        }
    }
    with(|p| {
        if let Some(mut j) = p.active_ledger_job.take() {
            j.cancel();
            let _ = j.wait_finished();
        }
        for mut j in std::mem::take(&mut p.retired_ledger_jobs) {
            j.cancel();
            let _ = j.wait_finished();
        }
    });
}

pub fn unload(m: &Mod) {
    let now = Instant::now();
    let dir = m.data_dir();
    let path = (!dir.as_os_str().is_empty()).then(|| dir.join(CLEANUP_LEDGER));
    let work = with(|p| {
        let proc_id = current_process_instance().or_else(|| {
            p.pending_ledger_load
                .as_ref()
                .or_else(|| p.unload_handoff.as_ref().and_then(|h| h.pending_load.as_ref()))
                .map(|pl| pl.proc_id)
        });
        begin_unload_drain(m, p, path, proc_id, now)
    });
    let done = match work {
        None => with(|p| !has_unsettled_work(p)),
        Some(work) => {
            let drained = drain_unload_natives(m, work.queues, now);
            with(|p| finish_unload_drain(p, work.handoff, drained, work.just_failed_read_io, now))
        }
    };
    if !done && !crate::deferred_unload_supported() {
        finish_legacy_unload_workers();
    }
}

pub(crate) fn can_unload() -> bool {
    let now = Instant::now();
    match with(|p| begin_poll_unload(p, now)) {
        PollBegin::Done(ready) => ready,
        PollBegin::RunNatives { handoff, queues } => {
            let queues = step_unload_natives(&handoff.m, queues, now);
            with(|p| {
                p.survivors_rev = p.survivors_rev.wrapping_add(1);
                finish_poll_unload(p, handoff, queues, now)
            })
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LedgerLoadOutcome {
    Done(usize),
    NotFound,
    Corrupt,
    RetryLater,
    Stale,
}

fn schedule_ledger_load(
    p: &mut Placer,
    path: std::path::PathBuf,
    proc_id: ProcessInstance,
    now: Instant,
) -> u64 {
    let _ = p.pending_ledger_load.take();
    if let Some(job) = p.active_ledger_job.take() {
        job.cancel();
        p.retired_ledger_jobs.push(job);
    }
    let generation = next_ledger_gen(p);
    p.pending_ledger_load = Some(PendingLedgerLoad {
        generation,
        path,
        proc_id,
        next_try: now,
        attempts: 0,
        logged_io_err: false,
    });
    generation
}

fn apply_bg_ledger_reply(
    m: &Mod,
    p: &mut Placer,
    reply: BgLedgerReply,
    now: Instant,
) -> LedgerLoadOutcome {
    if reply.kind != LedgerJobKind::Read {
        return LedgerLoadOutcome::Stale;
    }
    let Some(pending) = p.pending_ledger_load.as_mut() else {
        return LedgerLoadOutcome::Stale;
    };
    if reply.generation != pending.generation {
        return LedgerLoadOutcome::Stale;
    }
    match reply.outcome {
        BgLedgerOutcome::Loaded { ledger, unlinked } => {
            if !unlinked {
                p.known_absent_path = None;
                pending.attempts = pending.attempts.saturating_add(1);
                if !pending.logged_io_err {
                    pending.logged_io_err = true;
                    m.log("map objects: temporarily could not unlink cleanup ledger after reading; preserving file and retrying");
                }
                pending.next_try = now + cleanup_retry_delay(pending.attempts);
                return LedgerLoadOutcome::RetryLater;
            }
            p.known_absent_path = Some(reply.path);
            p.pending_ledger_load = None;
            let total = ledger.deletes.len() + ledger.unhides.len() + ledger.unloads.len() + ledger.late.len();
            if total > 0 {
                m.log(&format!("map objects: continuing {} from previous load", ledger.counts_text()));
                apply_leftovers(p, ledger, now);
            }
            LedgerLoadOutcome::Done(total)
        }
        BgLedgerOutcome::NotFound => {
            p.known_absent_path = Some(reply.path);
            p.pending_ledger_load = None;
            LedgerLoadOutcome::NotFound
        }
        BgLedgerOutcome::Corrupt(why) => {
            m.log(&format!("map objects: ignoring corrupt cleanup ledger: {why}"));
            p.known_absent_path = Some(reply.path);
            p.pending_ledger_load = None;
            LedgerLoadOutcome::Corrupt
        }
        BgLedgerOutcome::Io(err) => {
            p.known_absent_path = None;
            pending.attempts = pending.attempts.saturating_add(1);
            if !pending.logged_io_err {
                pending.logged_io_err = true;
                m.log(&format!(
                    "map objects: temporarily could not read cleanup ledger ({err}); preserving file and retrying"
                ));
            }
            pending.next_try = now + cleanup_retry_delay(pending.attempts);
            LedgerLoadOutcome::RetryLater
        }
        BgLedgerOutcome::Canceled => {
            p.known_absent_path = None;
            pending.next_try = now + cleanup_retry_delay(pending.attempts.max(1));
            LedgerLoadOutcome::RetryLater
        }
        BgLedgerOutcome::Written { .. } | BgLedgerOutcome::Unlinked => LedgerLoadOutcome::Stale,
    }
}

/// Non-blocking game-frame step for the reload cleanup ledger: reaps completed background
/// requests, applies generation-matched results, and launches at most one background read
/// when retry backoff has elapsed. Never blocks or touches the filesystem on the game frame.
fn step_ledger_load(m: &Mod, p: &mut Placer, now: Instant) -> Option<LedgerLoadOutcome> {
    reap_retired_jobs(p);
    if p.unload_handoff.is_some() {
        return None;
    }
    let mut outcome = None;
    if let Some(mut job) = p.active_ledger_job.take() {
        match job.poll_finished() {
            Some(reply) => {
                outcome = Some(apply_bg_ledger_reply(m, p, reply, now));
            }
            None => {
                p.active_ledger_job = Some(job);
                return None;
            }
        }
    }
    let Some(pending) = p.pending_ledger_load.as_mut() else {
        return outcome;
    };
    if p.active_ledger_job.is_some() || !p.retired_ledger_jobs.is_empty() || now < pending.next_try {
        return outcome;
    }
    match spawn_ledger_job(
        pending.generation,
        LedgerOp::Read {
            path: pending.path.clone(),
            proc_id: pending.proc_id,
            unlink_on_load: true,
        },
    ) {
        Ok(job) => p.active_ledger_job = Some(job),
        Err(e) => {
            pending.attempts = pending.attempts.saturating_add(1);
            if !pending.logged_io_err {
                pending.logged_io_err = true;
                m.log(&format!(
                    "map objects: could not start background cleanup ledger read ({e}); preserving file and retrying"
                ));
            }
            pending.next_try = now + cleanup_retry_delay(pending.attempts);
            outcome = Some(LedgerLoadOutcome::RetryLater);
        }
    }
    outcome
}

/// At DLL load: schedules one background request to resume any unconfirmed map-object
/// cleanup persisted by a previous load in this exact game process instance (discarding
/// ledgers from earlier processes or reused PIDs, while preserving and retrying on
/// recoverable I/O errors without blocking the game frame).
pub fn load_leftovers(m: &Mod) {
    let dir = m.data_dir();
    if dir.as_os_str().is_empty() {
        return;
    }
    let Some(proc_id) = current_process_instance() else {
        m.log("map objects: could not verify process identity; skipping reload cleanup ledger");
        return;
    };
    let now = Instant::now();
    with(|p| {
        schedule_ledger_load(p, dir.join(CLEANUP_LEDGER), proc_id, now);
        let _ = step_ledger_load(m, p, now);
    });
}

/// Checks whether `g` still identifies our script-owned object of `model`.
/// `Some(false)` means the guid was recycled for another model/entity type/owner.
/// `None` means a native probe transiently failed and identity is uncertain.
fn same_owned_object(m: &Mod, g: Guid, model: u64) -> Option<bool> {
    if world::model_of(m, g)? != model {
        return Some(false);
    }
    let a = Args::new().guid(g);
    if m.call(n::GET_ENTITY_TYPE, &a)?.int() != 3 {
        return Some(false);
    }
    if !m.call(n::DOES_ENTITY_BELONG_TO_THIS_SCRIPT, &Args::new().guid(g).bool(false))?.bool() {
        return Some(false);
    }
    Some(true)
}

fn log_delete_stuck(m: &Mod, pd: &mut PendingDelete, now: Instant) {
    if !pd.logged_stuck
        && (pd.ask_attempts >= DELETE_MAX_ATTEMPTS
            || pd.fail_attempts >= DELETE_FAIL_MAX_ATTEMPTS
            || now.saturating_duration_since(pd.queued_at) >= DELETE_MAX_AGE)
    {
        pd.logged_stuck = true;
        m.log(&format!(
            "map objects: deletion of {:016x} still unconfirmed after {} attempt(s); keeping receipt alive",
            pd.model,
            pd.total_attempts()
        ));
    }
}

fn log_unhide_stuck(m: &Mod, uh: &mut PendingUnhide, now: Instant) {
    if !uh.logged_stuck
        && (uh.attempts >= CLEANUP_MAX_ATTEMPTS
            || now.saturating_duration_since(uh.queued_at) >= CLEANUP_MAX_AGE)
    {
        uh.logged_stuck = true;
        m.log(&format!(
            "map objects: stock model hide {:016x} still unconfirmed after {} attempt(s); keeping receipt alive",
            uh.spec.model, uh.attempts
        ));
    }
}

fn log_unload_stuck(m: &Mod, ul: &mut PendingUnload, now: Instant) {
    if !ul.logged_stuck
        && (ul.attempts >= CLEANUP_MAX_ATTEMPTS
            || now.saturating_duration_since(ul.queued_at) >= CLEANUP_MAX_AGE)
    {
        ul.logged_stuck = true;
        m.log(&format!(
            "map objects: model unload {:016x} still unconfirmed after {} attempt(s); keeping receipt alive",
            ul.model, ul.attempts
        ));
    }
}

/// Returns `true` only once the engine confirms the entity is gone (or its GUID
/// was recycled for a different entity). Otherwise preserves the receipt with backoff.
fn step_delete(m: &Mod, pd: &mut PendingDelete, now: Instant) -> bool {
    if let Some(pos) = pd.expected {
        match release_identity(m, pd.guid, pd.model, pos) {
            Identity::Gone => return true,
            Identity::Other => { pd.identity_rejected = true; return true; }
            Identity::Unknown => return false,
            Identity::Match => {}
        }
        if now < pd.next_try { return false; }
        match belongs(m, pd.guid) {
            Some(true) => pd.regrabbed = true,
            None => return false,
            Some(false) if pd.regrabbed => {
                // We previously held this receipt, but no longer own it. Do not steal it.
                pd.identity_rejected = true;
                return true;
            }
            Some(false) => {
                match m.call(n::IS_ENTITY_A_MISSION_ENTITY, &Args::new().guid(pd.guid)).map(|r| r.bool()) {
                    Some(true) => { pd.identity_rejected = true; return true; }
                    None => return false,
                    Some(false) => {}
                }
                if tracker_count().map_or(0, tracker_room) == 0 { return false; }
                apply_mission(m, pd.guid);
                match belongs(m, pd.guid) {
                    Some(true) => pd.regrabbed = true,
                    _ => {
                        pd.next_try = now + CLEANUP_RETRY_AFTER;
                        return false;
                    }
                }
            }
        }
        match release_identity(m, pd.guid, pd.model, pos) {
            Identity::Gone => return true,
            Identity::Other => { pd.identity_rejected = true; return true; }
            Identity::Unknown => return false,
            Identity::Match => {}
        }
    }
    match world::existence(m, pd.guid) {
        Some(false) => return true,
        None => {
            if now >= pd.next_try {
                pd.next_try = now + CLEANUP_RETRY_AFTER;
            }
            log_delete_stuck(m, pd, now);
            return false;
        }
        Some(true) => {}
    }
    match same_owned_object(m, pd.guid, pd.model) {
        Some(false) => return true,
        None => {
            if now >= pd.next_try {
                pd.next_try = now + CLEANUP_RETRY_AFTER;
            }
            log_delete_stuck(m, pd, now);
            return false;
        }
        Some(true) => {}
    }
    if now < pd.next_try {
        return false;
    }
    match world::try_delete_object(m, pd.guid, now) {
        world::DeleteObjectOutcome::Asked => {
            pd.last_ask = Some(now);
            pd.cooldown_until = Some(now + world::DeleteLedger::AGAIN_AFTER);
            pd.ask_attempts = pd.ask_attempts.saturating_add(1);
            pd.next_try = now + world::DeleteLedger::AGAIN_AFTER;
            if world::existence(m, pd.guid) == Some(false) {
                return true;
            }
            log_delete_stuck(m, pd, now);
            false
        }
        world::DeleteObjectOutcome::Throttled => {
            pd.last_ask = Some(now);
            if pd.cooldown_until.is_none_or(|until| now >= until) {
                pd.cooldown_until = Some(now + world::DeleteLedger::AGAIN_AFTER);
            }
            pd.next_try = pd.next_try.max(now + CLEANUP_RETRY_AFTER);
            log_delete_stuck(m, pd, now);
            false
        }
        world::DeleteObjectOutcome::Failed => {
            pd.fail_attempts = pd.fail_attempts.saturating_add(1);
            pd.next_try = now + cleanup_retry_delay(pd.fail_attempts);
            log_delete_stuck(m, pd, now);
            false
        }
    }
}

fn step_unhide(m: &Mod, uh: &mut PendingUnhide, now: Instant) -> bool {
    if unhide(m, &uh.spec) {
        return true;
    }
    uh.attempts = uh.attempts.saturating_add(1);
    uh.next_try = now + cleanup_retry_delay(uh.attempts);
    log_unhide_stuck(m, uh, now);
    false
}

fn step_unload(m: &Mod, ul: &mut PendingUnload, now: Instant) -> bool {
    if unload_model(m, ul.model) {
        return true;
    }
    ul.attempts = ul.attempts.saturating_add(1);
    ul.next_try = now + cleanup_retry_delay(ul.attempts);
    log_unload_stuck(m, ul, now);
    false
}

/// Round-robin, keeping each pending handle until its own retirement is confirmed.
fn drain_delete_slice(
    pending: &mut Vec<PendingDelete>, cursor: &mut usize,
    mut spent: impl FnMut() -> bool, mut step: impl FnMut(&mut PendingDelete) -> bool,
) -> u32 {
    let mut retired = 0;
    for _ in 0..pending.len().min(DELETE_A_FRAME) {
        if spent() { break; }
        let i = *cursor % pending.len();
        if step(&mut pending[i]) {
            pending.swap_remove(i);
            *cursor = i;
            retired += 1;
        } else {
            *cursor = i + 1;
        }
    }
    retired
}

/// Drains queued removals (retaining unconfirmed cleanup until the engine confirms),
/// retries any deferred reload-ledger read, and retries transiently failed `settle()`
/// native writes with exponential backoff.
fn flush_pending(m: &Mod, p: &mut Placer, now: Instant) {
    let _ = step_ledger_load(m, p, now);
    let began = Instant::now();
    let confirm = p.looked.is_none_or(|at| now.saturating_duration_since(at) >= LOOK_EVERY);
    let mut rejects = 0u64;
    let mut regrab_deletes = 0u32;
    let retired = drain_delete_slice(&mut p.pending_deletes, &mut p.delete_from,
        || began.elapsed() >= DELETE_SLICE, |pd| {
            let before = pd.ask_attempts;
            let done = (now >= pd.next_try || (confirm && pd.last_ask.is_some())) && step_delete(m, pd, now);
            rejects += u64::from(done && pd.identity_rejected);
            regrab_deletes += u32::from(pd.expected.is_some() && pd.ask_attempts > before);
            done
        });
    p.identity_rejects = p.identity_rejects.saturating_add(rejects);
    p.streaming.current.regrab_deletes = p.streaming.current.regrab_deletes.saturating_add(regrab_deletes);
    p.streaming.current.retired = p.streaming.current.retired.saturating_add(retired);
    if !p.pending_unloads.is_empty() {
        let mut budget = UNLOAD_A_FRAME;
        let mut drop_indices = Vec::new();
        for i in 0..p.pending_unloads.len() {
            if budget == 0 {
                break;
            }
            let model = p.pending_unloads[i].model;
            if model_in_use(p, model, None) {
                drop_indices.push(i);
                continue;
            }
            if now < p.pending_unloads[i].next_try {
                continue;
            }
            budget -= 1;
            p.unprepared(model);
            if step_unload(m, &mut p.pending_unloads[i], now) {
                drop_indices.push(i);
            }
        }
        for i in drop_indices.into_iter().rev() {
            p.pending_unloads.swap_remove(i);
        }
    }
    if !p.pending_unhides.is_empty() {
        let mut budget = HIDE_A_LOOK;
        let hides = &mut p.hides;
        let leaving = &p.leaving;
        p.pending_unhides.retain_mut(|uh| {
            if adopt_active_hide(hides, leaving, uh.spec, now) {
                return false;
            }
            if budget == 0 || now < uh.next_try {
                return true;
            }
            budget -= 1;
            !step_unhide(m, uh, now)
        });
    }
    if !p.pending_moves {
        return;
    }
    if p.live_dirty {
        rebuild_live(p);
    }
    let live_len = p.live.len();
    if live_len == 0 {
        p.pending_moves = false;
        p.move_from = 0;
        return;
    }
    let mut any_retryable = false;
    let mut any_due = false;
    for &i in &p.live {
        let e = &p.entries[i];
        if e.dirty.any() && e.dirty_failures < MOVE_MAX_ATTEMPTS {
            any_retryable = true;
            if e.dirty_retry_at.is_none_or(|at| now >= at) {
                any_due = true;
                break;
            }
        }
    }
    if !any_retryable {
        p.pending_moves = false;
        return;
    }
    if !any_due {
        return;
    }
    let Some(me) = around(m, p) else {
        return;
    };
    let start = p.move_from % live_len;
    let mut moved = 0usize;
    let mut any_left = false;
    let mut advanced = 0usize;
    for k in 0..live_len {
        let pos = (start + k) % live_len;
        let i = p.live[pos];
        let e = &mut p.entries[i];
        if !e.dirty.any() || e.dirty_failures >= MOVE_MAX_ATTEMPTS {
            advanced = k + 1;
            continue;
        }
        if !matches!(e.state, State::Shown { .. } | State::Released { .. }) {
            e.dirty.clear();
            e.dirty_retry_at = None;
            e.dirty_failures = 0;
            e.released_pos = None;
            advanced = k + 1;
            continue;
        }
        if e.dirty_retry_at.is_some_and(|at| now < at) {
            any_left = true;
            advanced = k + 1;
            continue;
        }
        if moved >= MOVE_A_FRAME {
            any_left = true;
            break;
        }
        moved += 1;
        advanced = k + 1;
        match e.state {
            State::Released { guid, leaving, .. } => {
                if !in_reach(dist(e.spec.pos, me), e.seen_from(), true) {
                    push_pending_delete(&mut p.pending_deletes, entry_delete(e, guid, now));
                    e.reset_away();
                    continue;
                }
                match release_identity(m, guid, e.spec.model, e.expected_pos()) {
                    Identity::Gone => {
                        if e.is_client_prop() { p.rank_at = None; }
                        e.reset_away();
                        continue;
                    }
                    Identity::Other => {
                        p.identity_rejects = p.identity_rejects.saturating_add(1);
                        if e.is_client_prop() { p.rank_at = None; }
                        e.reset_away();
                        continue;
                    }
                    Identity::Unknown => {
                        any_left |= e.record_dirty_failure(m, now);
                        continue;
                    }
                    Identity::Match => {}
                }
                if !e.spec.frozen {
                    // Unfreezing a released prop requires taking script ownership back first.
                    match belongs(m, guid) {
                        Some(true) => {}
                        Some(false) => {
                            match m
                                .call(n::IS_ENTITY_A_MISSION_ENTITY, &Args::new().guid(guid))
                                .map(|r| r.bool())
                            {
                                Some(true) => {
                                    p.identity_rejects = p.identity_rejects.saturating_add(1);
                                    if e.is_client_prop() { p.rank_at = None; }
                                    e.reset_away();
                                    continue;
                                }
                                None => {
                                    any_left |= e.record_dirty_failure(m, now);
                                    continue;
                                }
                                Some(false) => {}
                            }
                            let records = p.pool_gate.read();
                            let regrabs = p
                                .pending_deletes
                                .iter()
                                .filter(|d| d.expected.is_some() || d.holds_regrab)
                                .count()
                                + p.live.iter().filter(|&&j| p.entries[j].regrab_held).count();
                            let e = &mut p.entries[i];
                            if tracker_count().map_or(0, tracker_room) == 0
                                || regrab_room(records, regrabs) == 0
                            {
                                any_left |= e.record_dirty_failure(m, now);
                                continue;
                            }
                            // Mark row_free=false before calling mission ownership so an uncertain
                            // read afterwards still lets look_inner release the row if reverted.
                            e.state = State::Released { guid, leaving, row_free: false };
                            e.regrab_held = true;
                            apply_mission(m, guid);
                            match belongs(m, guid) {
                                Some(true) => {}
                                Some(false) => {
                                    e.state = State::Released { guid, leaving, row_free: true };
                                    e.regrab_held = false;
                                    any_left |= e.record_dirty_failure(m, now);
                                    continue;
                                }
                                None => {
                                    any_left |= e.record_dirty_failure(m, now);
                                    continue;
                                }
                            }
                        }
                        None => {
                            any_left |= e.record_dirty_failure(m, now);
                            continue;
                        }
                    }
                    let e = &mut p.entries[i];
                    e.dirty.mission = false;
                    e.released_pos = None;
                    e.regrab_held = false;
                    let mut frozen = Some(true);
                    let mut solid = (!e.dirty.solid).then_some(e.spec.solid);
                    if e.dirty.coords && apply_coords(m, guid, e.spec.pos) {
                        e.dirty.coords = false;
                    }
                    if e.dirty.rotation && apply_rotation(m, guid, e.spec.rotation) {
                        e.dirty.rotation = false;
                    }
                    if e.dirty.frozen && apply_frozen(m, guid, e.spec.frozen) {
                        frozen = Some(e.spec.frozen);
                        e.dirty.frozen = false;
                    }
                    if e.dirty.solid && apply_solid(m, guid, e.spec.model, e.spec.solid) {
                        solid = Some(e.spec.solid);
                        e.dirty.solid = false;
                    }
                    e.state = State::Shown { guid, frozen, solid };
                    if e.dirty.any() {
                        any_left |= e.record_dirty_failure(m, now);
                    } else {
                        e.dirty_retry_at = None;
                        e.dirty_failures = 0;
                    }
                    continue;
                }
                e.dirty.mission = false;
                if e.dirty.coords && apply_coords(m, guid, e.spec.pos) {
                    e.dirty.coords = false;
                    e.released_pos = Some(e.spec.pos);
                }
                if e.dirty.rotation && apply_rotation(m, guid, e.spec.rotation) {
                    e.dirty.rotation = false;
                }
                if e.dirty.frozen {
                    e.dirty.frozen = false;
                }
                if e.dirty.solid && apply_solid(m, guid, e.spec.model, e.spec.solid) {
                    e.dirty.solid = false;
                }
                if e.dirty.any() {
                    any_left |= e.record_dirty_failure(m, now);
                } else {
                    e.released_pos = None;
                    e.dirty_retry_at = None;
                    e.dirty_failures = 0;
                }
            }
            State::Shown { guid, mut frozen, mut solid } => {
                if !in_reach(dist(e.spec.pos, me), e.seen_from(), true) {
                    push_pending_delete(&mut p.pending_deletes, entry_delete(e, guid, now));
                    e.reset_away();
                    continue;
                }
                match world::existence(m, guid) {
                    Some(false) => {
                        if e.is_client_prop() { p.rank_at = None; }
                        e.reset_away();
                        continue;
                    }
                    None => {
                        any_left |= e.record_dirty_failure(m, now);
                        continue;
                    }
                    Some(true) => {}
                }
                match same_owned_object(m, guid, e.spec.model) {
                    Some(false) => {
                        if e.is_client_prop() { p.rank_at = None; }
                        e.reset_away();
                        continue;
                    }
                    None => {
                        any_left |= e.record_dirty_failure(m, now);
                        continue;
                    }
                    Some(true) => {}
                }
                if e.dirty.mission && apply_mission(m, guid) {
                    e.dirty.mission = false;
                }
                if e.dirty.coords && apply_coords(m, guid, e.spec.pos) {
                    e.dirty.coords = false;
                }
                if e.dirty.rotation && apply_rotation(m, guid, e.spec.rotation) {
                    e.dirty.rotation = false;
                }
                if e.dirty.frozen {
                    if frozen == Some(e.spec.frozen) {
                        e.dirty.frozen = false;
                    } else if apply_frozen(m, guid, e.spec.frozen) {
                        frozen = Some(e.spec.frozen);
                        e.dirty.frozen = false;
                    }
                }
                if e.dirty.solid {
                    if solid == Some(e.spec.solid) {
                        e.dirty.solid = false;
                    } else if apply_solid(m, guid, e.spec.model, e.spec.solid) {
                        solid = Some(e.spec.solid);
                        e.dirty.solid = false;
                    }
                }
                e.state = State::Shown { guid, frozen, solid };
                if e.dirty.any() {
                    any_left |= e.record_dirty_failure(m, now);
                } else {
                    e.dirty_retry_at = None;
                    e.dirty_failures = 0;
                    if p.release_mode == Some(true) && !e.map_leaving(&p.leaving) {
                        release_settled(m, e, guid, &mut p.streaming.current.stages);
                    }
                }
            }
            _ => unreachable!(),
        }
    }
    p.move_from = (start + advanced) % live_len;
    p.pending_moves = any_left;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_hides_are_keyed_per_resource() {
        let mut p = Placer::default();
        let s = HideSpec { pos: [1.0; 3], model: 1, radius: 0.15, entity: false };
        for owner in ["a", "a", "b"] {
            assert!(change_hide(&mut p, owner, 1, Some(s)));
        }
        assert_eq!(p.hides.len(), 2);
        p.hides[0].made = Some(Instant::now());
        assert!(change_hide(&mut p, "a", 1, None));
        assert_eq!(p.hides[0].key, Some(0));
        assert_eq!(p.hides[1].key, Some(1));
        assert!(change_hide(&mut p, "b", 1, None));
        assert_eq!(p.hides.len(), 1);
    }

    #[test]
    fn script_hides_set_at_start_outlive_the_map_files_loading() {
        let mut p = Placer::default();
        let s = HideSpec { pos: [1.0; 3], model: 1, radius: 0.15, entity: false };
        // The old copy's map-file hide, then a hide its new scripts set at start.
        p.generations += 1;
        p.hides.push(Hide { key: None, script_key: None, owner: "a".into(), generation: p.generations, spec: s, made: None });
        let file = p.generations;
        assert!(change_hide(&mut p, "a", 7, Some(s)));
        let keyed = p.hides[1].generation;
        // The map files load after the scripts ran: only the file hide goes.
        retire_files(&mut p, "a");
        assert!(leaves(&p.leaving, "a", file));
        assert!(!leaves(&p.leaving, "a", keyed), "the script's hide stays");
        // A stop takes both.
        retire(&mut p, "a");
        assert!(leaves(&p.leaving, "a", keyed));
    }

    const ONE: &str = r#"{"version":1,"objects":[{"model":"0x29d36e3922988b3d","pos":[10,20,30],"rotation":[0,0,90],"solid":true,"frozen":true,"distance":150}],"hide":[{"model":"0x2222222222222222","pos":[1,2,3],"radius":1}]}"#;

    #[test]
    fn a_map_file_is_read_as_the_server_checks_it() {
        let (objects, hides) = parse(ONE).unwrap();
        assert_eq!(objects, vec![Spec { model: 0x29d3_6e39_2298_8b3d, pos: [10.0, 20.0, 30.0], rotation: [0.0, 0.0, 90.0], solid: true, frozen: true, distance: 150.0 }]);
        assert_eq!(hides, vec![HideSpec { model: 0x2222_2222_2222_2222, pos: [1.0, 2.0, 3.0], radius: 1.0, entity: false }]);
        assert_eq!(parse(r#"{"version":1,"hide":[]}"#), Some((vec![], vec![])));
        assert_eq!(parse(r#"{"version":1}"#), Some((vec![], vec![])));
        for bad in [
            ONE.replace("\"version\":1", "\"version\":2"),
            ONE.replace("0x29d36e3922988b3d", "0x29d36e39"),
            ONE.replace("0x29d36e3922988b3d", "0x0000000000000000"),
            ONE.replace("[10,20,30]", "[10,20]"),
            ONE.replace("[10,20,30]", "[10,20,300000]"),
            ONE.replace("[0,0,90]", "[0,0,400]"),
            ONE.replace("\"distance\":150", "\"distance\":0.5"),
            ONE.replace("\"solid\":true", "\"solid\":1"),
            ONE.replace("\"radius\":1", "\"radius\":30"),
            ONE.replace("\"radius\":1", "\"radius\":0.05"),
            ONE.replace("0x2222222222222222", "2222222222222222"),
            ONE.replace("\"hide\":[", "\"hide\":{\"x\":[").replace("}]}", "}]}}"),
            "not json".to_owned(),
        ] {
            assert_eq!(parse(&bad), None, "{bad}");
        }
    }

    #[test]
    fn the_nearest_wanted_are_asked_for_within_room_and_budget() {
        let wanted = vec![(0, 50.0), (1, 5.0), (2, 20.0), (3, 1.0)];
        assert_eq!(pick(wanted.clone(), 10, 2), vec![3, 1]);
        assert_eq!(pick(wanted.clone(), 1, 4), vec![3]);
        assert!(pick(wanted, 0, 4).is_empty());
    }

    #[test]
    fn tracker_reserve_and_in_flight_creates_gate_nearest_first() {
        let sample = |used, size, free_empty| Some(TrackerCount { used, size, free_empty });
        let wanted = vec![(0, 40.0), (3, 10.0), (2, 10.0)];
        let room = row_room(sample(297, 400, false), 90, 1);
        assert_eq!(pick(wanted.clone(), room, 4), vec![2, 3]);
        assert!(pick(wanted, row_room(sample(299, 400, false), 90, 1), 4).is_empty());
        assert_eq!(row_room(sample(301, 400, false), 90, 0), 0);
        assert_eq!(row_room(sample(191, 256, false), 0, 0), 1);
        assert_eq!(row_room(sample(63, 128, false), 0, 0), 1);
        assert_eq!(row_room(sample(0, 63, false), 0, 0), 0);
        assert_eq!(row_room(sample(0, 400, true), 0, 0), 0);
    }

    #[test]
    fn missing_tracker_counts_live_leaving_and_in_flight_against_fixed_budget() {
        assert_eq!(row_room(None, 0, 0), FALLBACK_MAX);
        assert_eq!(row_room(None, 126, 1), 1);
        assert_eq!(row_room(None, 126, 2), 0);
        assert_eq!(row_room(None, 125, 2), 1);
    }

    #[test]
    fn a_tall_model_matches_its_lifted_origin_without_widening_xy() {
        let s = Spec { model: 1, pos: [10.0, 20.0, 40.0], rotation: [0.0;3], solid: true, frozen: true, distance: 150.0 };
        let height = height_from_bounds(-2.2, 2.8).unwrap();
        let lifted = Vector3::new(10.0, 20., 42.2);
        assert!(dist(s.pos, lifted) > FIND_WITHIN, "would be rejected by the old sphere");
        assert!(in_column(&s, lifted, height));
        let (center, radius) = column_query(&s, height);
        assert!(dist([center.x, center.y, center.z], lifted) <= radius, "the native search can reach it");
        assert!(!in_column(&s, Vector3::new(12.1, 20., 42.2), height));
        assert!(!in_column(&s, Vector3::new(10., 20., 45.1), height));
        assert_eq!(height_from_bounds(f32::NAN, 5.), None);
        assert_eq!(height_from_bounds(5., 2.), None);
    }

    #[test]
    fn a_site_is_checked_in_the_column_not_just_the_sphere() {
        let s = Spec { model: 1, pos: [10.0, 20.0, 40.0], rotation: [0.0;3], solid: true, frozen: true, distance: 150.0 };
        let (g_doomed, g_foreign) = (Guid { low: 2, high: 0 }, Guid { low: 3, high: 0 });
        let lifted = Some(Vector3::new(10.0, 20.0, 44.0));
        let inside = |v| in_column(&s, v, 5.0);
        assert_eq!(classify_site_in(Some(g_foreign), |_| lifted, inside, &[], &[]), Site::Occupied);
        assert_eq!(classify_site_in(Some(g_doomed), |_| lifted, inside, &[], &[g_doomed]), Site::Deleting);
        assert_eq!(classify_site_in(Some(g_foreign), |_| lifted, |v| in_column(&s, v, 2.0), &[], &[]), Site::Empty);
        assert!(Site::Occupied > Site::Deleting && Site::Deleting > Site::Empty, "the worst answer wins");
    }

    #[test]
    fn rotating_probes_find_a_lifted_object_behind_a_shown_neighbour() {
        let spec = Spec { model: 4, pos: [0., 0., 40.], rotation: [0.;3], solid: true, frozen: true, distance: 150. };
        let mut pending = Pending::new(Instant::now(), 4.4, spec.pos);
        let taken = Guid { low: 1, high: 0 };
        let raised = Guid { low: 2, high: 0 };
        let mut probes = Vec::new();
        let objects = [(taken, Vector3::new(0.5, 0., 41.0)), (raised, Vector3::new(0., 0., 42.2))];
        let pick = |at: Vector3, radius: f32| {
            objects.iter().map(|&(g, v)| (g, dist([at.x, at.y, at.z], v)))
                .filter(|&(_, d)| d <= radius).min_by(|a,b| a.1.total_cmp(&b.1))
                .map_or(Guid::NONE, |(g, _)| g)
        };
        assert_eq!(pick(v3(spec.pos), FIND_WITHIN), taken);
        let (center, radius) = column_query(&spec, pending.height);
        assert_eq!(pick(center, radius), taken);
        let found = probe_column(&spec, &mut pending,
            |at,r| { probes.push(at); Some(pick(at,r)) },
            |g| (g == raised).then_some((g,true)));
        assert_eq!(found, Some((raised,true)));
        assert!(probes.len() <= 2 + usize::from(OFFSET_PROBES));
    }

    #[test]
    fn stacked_probes_advance_past_both_taken_layers() {
        let spec = Spec { model: 4, pos: [0., 0., 40.], rotation: [0.;3], solid: true, frozen: true, distance: 150. };
        let mut pending = Pending::new(Instant::now(), 12.0, spec.pos);
        let objects: [(u64, f32); 4] = [(1, 41.0), (2, 45.0), (3, 50.0), (4, 49.0)];
        let query = |at: Vector3, radius: f32| {
            objects.iter().filter(|&&(_, z)| (z - at.z).abs() <= radius)
                .min_by(|a,b| (a.1 - at.z).abs().total_cmp(&(b.1 - at.z).abs()))
                .map(|&(low, _)| Guid { low, high: 0 }).or(Some(Guid::NONE))
        };
        let accept = |g: Guid| (g.low == 4).then_some((g, true));
        let mut found = None;
        let mut looks = 0;
        while found.is_none() && looks < 13 {
            found = probe_column(&spec, &mut pending, query, accept);
            looks += 1;
        }
        assert_eq!(found, Some((Guid { low: 4, high: 0 }, true)));
        assert!(looks > 1, "resume the bounded probe sequence across looks");
    }

    #[test]
    fn an_unmatched_create_is_never_repeated_and_ends_lost() {
        use native_harness::{HOST, MockHost, with_mock};
        let now = Instant::now();
        let m = with_mock(MockHost::default());
        let mut p = Placer::default();
        let spec = Spec::new(0x5151, [5.0, 0.0, 0.0], [0.0; 3], false, true, 150.0).unwrap();
        p.set_server_prop("res", 1, spec, now).unwrap();
        index(&mut p);
        look_with(&m, &mut p, now, &[], |_, _| crate::own_models::SolidStatus::Ready);
        let State::Asked(r) = p.entries[0].state else { panic!("{:?}", p.entries[0].state) };
        assert_eq!(r.height, 2.0, "matched in the model's own column");
        assert_eq!(p.lifecycle.sent, 1);
        // Nothing turns up: no second create while it is looked for, then lost for good.
        HOST.with_borrow_mut(|h| h.calls.clear());
        let mut t = now;
        while t < now + LOST_AFTER {
            t += Duration::from_secs(1);
            look_with(&m, &mut p, t, &[], |_, _| crate::own_models::SolidStatus::Ready);
        }
        assert_eq!(p.entries[0].state, State::Lost);
        assert_eq!(p.late.len(), 1, "still looked for, to be deleted if it turns up");
        look_with(&m, &mut p, t + RETRY_AFTER + LOOK_EVERY, &[], |_, _| crate::own_models::SolidStatus::Ready);
        look_with(&m, &mut p, t + LATE_FOR, &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert!(!HOST.with_borrow(|h| h.calls.contains(&n::CREATE_OBJECT)), "a create is never repeated");
        assert!(p.late.is_empty());
        assert_eq!((p.lifecycle.lost, p.lifecycle.late_expired), (1, 1));
        assert!(format_status(&p).contains("1 lost"));
    }

    #[test]
    fn a_create_that_turns_up_out_of_range_or_after_its_entry_went_is_deleted() {
        use native_harness::{EntityInfo, HOST, MockHost, with_mock};
        let now = Instant::now();
        let model = 0x5252;
        let m = with_mock(MockHost::default());
        let spec = Spec::new(model, [5.0, 0.0, 0.0], [0.0; 3], false, true, 50.0).unwrap();

        // Asked, then the player walks off: the object that turns up is the original one, and goes.
        let mut p = Placer::default();
        p.set_server_prop("res", 1, spec, now).unwrap();
        index(&mut p);
        look_with(&m, &mut p, now, &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert!(matches!(p.entries[0].state, State::Asked(_)));
        let g = Guid { low: 0x52_0001, high: 98 };
        HOST.with_borrow_mut(|h| {
            h.player_pos = [500.0, 0.0, 0.0];
            h.entities.insert((g.low, g.high), EntityInfo::owned(model, [5.0, 0.0, 1.5]));
            h.closest = Some((g.low, g.high));
        });
        look_with(&m, &mut p, now + Duration::from_secs(10), &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert_eq!(p.entries[0].state, State::Away);
        assert_eq!(p.pending_deletes.iter().map(|d| d.guid).collect::<Vec<_>>(), vec![g]);
        assert_eq!(p.lifecycle.late_found, 1);

        // Asked, then its prop is removed: kept as late from its create's time and deleted when
        // it turns up; past LOST_AFTER from the create it is given up and holds no admission.
        HOST.with_borrow_mut(|h| {
            h.player_pos = [0.0; 3];
            h.closest = None;
        });
        let mut p = Placer::default();
        p.set_server_prop("res", 2, spec, now).unwrap();
        p.set_server_prop("res", 3, Spec::new(model, [5.0, 40.0, 0.0], [0.0; 3], false, true, 50.0).unwrap(), now).unwrap();
        index(&mut p);
        look_with(&m, &mut p, now, &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert!(p.entries.iter().all(|e| matches!(e.state, State::Asked(_))));
        let t = now + Duration::from_secs(20);
        assert!(p.remove_server_prop(2, t));
        assert_eq!(p.late.len(), 1);
        assert_eq!(p.late[0].1, now, "late from when it was asked for, not when it went");
        let g2 = Guid { low: 0x52_0002, high: 98 };
        HOST.with_borrow_mut(|h| {
            h.entities.insert((g2.low, g2.high), EntityInfo::owned(model, [5.0, 0.0, 0.0]));
            h.closest = Some((g2.low, g2.high));
        });
        look_with(&m, &mut p, t + LOOK_EVERY, &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert!(p.late.is_empty());
        assert!(p.pending_deletes.iter().any(|d| d.guid == g2), "deleted through the delete queue");

        // The other create isn't found in LOST_AFTER: lost, and still looked for. When its object
        // turns up late it is deleted (its row given back) and it holds no admission any more.
        HOST.with_borrow_mut(|h| h.closest = None);
        look_with(&m, &mut p, now + LOST_AFTER, &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert_eq!(p.entries[0].state, State::Lost);
        assert_eq!(p.late.len(), 1);
        let g3 = Guid { low: 0x52_0003, high: 98 };
        HOST.with_borrow_mut(|h| {
            h.entities.insert((g3.low, g3.high), EntityInfo::owned(model, [5.0, 40.0, 1.0]));
            h.closest = Some((g3.low, g3.high));
        });
        look_with(&m, &mut p, now + LOST_AFTER + LOOK_EVERY, &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert!(p.late.is_empty());
        assert!(p.pending_deletes.iter().any(|d| d.guid == g3), "the lost create's object is deleted");
        assert_eq!(p.lifecycle.late_found, 2);
        assert_eq!(p.lifecycle.lost, 0, "found late, not lost");
        assert_eq!(row_room(None, 0, p.late.len()), FALLBACK_MAX, "no admission held");
        assert_eq!(p.entries[0].state, State::Lost, "and never made again");
    }

    #[test]
    fn a_grown_model_is_measured_after_its_boxes_grow_and_its_raised_spawn_matched() {
        use native_harness::{EntityInfo, HOST, MockHost, with_mock};
        let now = Instant::now();
        let model = 0x5353;
        let mut host = MockHost::default();
        // The stock part is 2 m tall until fit_model (prepare) grows it to 10 m.
        host.dimensions_z = Some((0.0, 2.0));
        let m = with_mock(host);
        let mut p = Placer::default();
        let spec = Spec::new(model, [5.0, 0.0, 0.0], [0.0; 3], false, true, 150.0).unwrap();
        p.set_server_prop("res", 1, spec, now).unwrap();
        index(&mut p);
        look_with(&m, &mut p, now, &[], |_, _| {
            HOST.with_borrow_mut(|h| h.dimensions_z = Some((0.0, 10.0)));
            crate::own_models::SolidStatus::Ready
        });
        let State::Asked(r) = p.entries[0].state else { panic!("{:?}", p.entries[0].state) };
        assert_eq!(r.height, 10.0, "the grown height, read after prepare");
        // The game lifts the new object 6 m: beyond the old 2 m sphere, inside the column.
        let g = Guid { low: 0x53_0001, high: 98 };
        HOST.with_borrow_mut(|h| {
            h.entities.insert((g.low, g.high), EntityInfo::owned(model, [5.5, 0.0, 6.0]));
            h.closest = Some((g.low, g.high));
        });
        look_with(&m, &mut p, now + LOOK_EVERY, &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert!(matches!(p.entries[0].state, State::Shown { guid, .. } if guid == g));
        assert_eq!((p.lifecycle.found, p.lifecycle.height_found), (1, 1));
        // Too far sideways or above the model's height: never taken.
        let mut r = Pending::new(now, 10.0, spec.pos);
        for at in [[7.6, 0.0, 6.0], [5.0, 0.0, 10.5], [5.0, 0.0, -2.5]] {
            HOST.with_borrow_mut(|h| h.entities.get_mut(&(g.low, g.high)).unwrap().pos = at);
            assert_eq!(made(&m, &spec, &[], &mut r), None, "{at:?}");
        }
    }

    #[test]
    fn a_shown_object_stays_a_little_beyond_its_distance() {
        assert!(in_reach(100.0, 100.0, false));
        assert!(!in_reach(101.0, 100.0, false));
        assert!(in_reach(120.0, 100.0, true));
        assert!(!in_reach(100.0 + KEEP_BEYOND + 1.0, 100.0, true));
    }

    #[test]
    fn a_hide_is_kept_fresh_near_the_player_and_taken_back_beyond() {
        let t = Instant::now();
        let later = t + HIDE_REFRESH;
        assert_eq!(hide_step(None, true, t), HideStep::Apply);
        assert_eq!(hide_step(None, false, t), HideStep::Nothing);
        assert_eq!(hide_step(Some(t), true, t + Duration::from_millis(500)), HideStep::Nothing);
        assert_eq!(hide_step(Some(t), true, later), HideStep::Refresh);
        assert_eq!(hide_step(Some(t), false, t), HideStep::Withdraw);
    }

    #[test]
    fn a_restart_replaces_and_a_stop_removes_only_what_was_there() {
        let spec = Spec { model: 1, pos: [0.0; 3], rotation: [0.0; 3], solid: true, frozen: true, distance: 10.0 };
        let entry = |owner: &str, generation| Entry::new(owner.into(), Origin::MapFile { generation }, spec);
        let mut p = Placer { entries: vec![entry("a", 1), entry("a", 2), entry("b", 1)], ..Default::default() };
        // Stopped: what "a" has now goes.
        retire(&mut p, "a");
        assert!(leaves(&p.leaving, "a", 1) && leaves(&p.leaving, "a", 2) && !leaves(&p.leaving, "b", 1));
        // Stopped again, then started again before the sweep (as load does: retire, then the
        // new start): the new start stays, and nothing is listed twice.
        retire(&mut p, "a");
        p.entries.push(entry("a", 3));
        assert!(!leaves(&p.leaving, "a", 3));
        assert_eq!(p.leaving.len(), 2, "{:?}", p.leaving);
    }

    #[test]
    fn neighbours_of_one_model_go_in_turn() {
        let now = Instant::now();
        let spec = |x: f32, model: u64| Spec { model, pos: [x, 0.0, 0.0], rotation: [0.0; 3], solid: true, frozen: true, distance: 100.0 };
        let entry = |x: f32, model: u64, state: State| Entry { state, ..Entry::new("r".into(), Origin::MapFile { generation: 1 }, spec(x, model)) };
        // Two loading side by side: whichever is nearest can dispatch first.
        let e = vec![entry(0.0, 7, State::Loading(now)), entry(1.0, 7, State::Loading(now))];
        assert!(!crowded_in(&e, &(0..e.len()).collect::<Vec<_>>(), &[], 0, 2.0));
        assert!(!crowded_in(&e, &(0..e.len()).collect::<Vec<_>>(), &[], 1, 2.0));
        // An asked one holds back every neighbour; another model or a far one doesn't.
        let e = vec![
            entry(0.0, 7, State::Away),
            entry(1.0, 7, State::Asked(Pending::new(now, 2.0, [1.0, 0.0, 0.0]))),
            entry(1.0, 8, State::Away),
            entry(9.0, 7, State::Away),
        ];
        assert!(crowded_in(&e, &(0..e.len()).collect::<Vec<_>>(), &[], 0, 2.0));
        assert!(!crowded_in(&e, &(0..e.len()).collect::<Vec<_>>(), &[], 2, 2.0));
        assert!(!crowded_in(&e, &(0..e.len()).collect::<Vec<_>>(), &[], 3, 2.0));
        // An asked script prop moved away still crowds its original creation site (`Pending.pos`).
        let moved_asked = vec![
            entry(0.0, 7, State::Away),
            entry(50.0, 7, State::Asked(Pending::new(now, 2.0, [1.0, 0.0, 0.0]))),
        ];
        assert!(crowded_in(&moved_asked, &[0, 1], &[], 0, 2.0));
        // A given-up request may still bring its object: it holds back too.
        let e = vec![entry(0.0, 7, State::Away)];
        assert!(crowded_in(&e, &(0..e.len()).collect::<Vec<_>>(), &[(spec(0.5, 7), now)], 0, 2.0));
        assert!(!crowded_in(&e, &(0..e.len()).collect::<Vec<_>>(), &[(spec(0.5, 8), now)], 0, 2.0));
    }

    #[test]
    fn due_work_is_the_ground_then_the_far_layers_then_what_the_player_comes_close_to() {
        let me = v3([0.0, 0.0, 0.0]);
        // 40 m/s east: what is left behind counts by its distance, what is ahead by how near it gets.
        let way = [40.0 * DUE_AHEAD, 0.0];
        let from = |x: f32, y: f32| from_way([x, y, 0.0], me, way).0;
        assert_eq!((from(100.0, 0.0), from(50.0, 30.0), from(-30.0, 40.0)), (20.0, 30.0, 50.0));
        assert_eq!(from_way([3.0, 4.0, 0.0], me, [0.0; 2]), (5.0, 0.0), "standing still, the distance");
        let mut work = [(9, from(150.0, 0.0), 2), (4, from(-60.0, 0.0), 2), (3, from(900.0, 0.0), 1),
            (1, from(100.0, 0.0), 0), (2, from(-30.0, 0.0), 0), (5, from(50.0, 30.0), 2)];
        order_due(&mut work);
        assert_eq!(work.map(|x| x.0), [1, 2, 3, 5, 4, 9], "the ground, the farthest layers, then by the way");
    }

    #[test]
    fn a_far_placement_is_read_with_what_it_stands_in_for() {
        let far = |rest: &str| format!(r#"{{"version":1,"objects":[{{"model":"0x29d36e3922988b3d","pos":[10,20,30],"rotation":[0,0,0],"solid":false,"frozen":true{rest}}}]}}"#);
        let (objects, _) = parse_far(&far(r#","lod_distance":900,"lod_of":[[1,2,3],[4,5,6]]"#)).unwrap();
        assert_eq!(objects[0].0.distance, 900.0);
        let text = far(r#","lod_distance":600,"lod_of":[[1,2,3]]"#);
        let files = read_files([(&String::from("view.map.json"), &text)]);
        assert_eq!(files.specs[0].0.distance, crate::area_reach::far_distance(600.));
        assert_eq!(objects[0].1.as_deref(), Some(&[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]][..]));
        // An ordinary row has no lod_of; parse() reads far rows as their objects.
        assert_eq!(parse_far(ONE).unwrap().0[0].1, None);
        assert_eq!(parse(&far(r#","lod_distance":900,"lod_of":[[1,2,3]]"#)).unwrap().0.len(), 1);
        for bad in [r#","lod_distance":900"#, r#","lod_of":[[1,2,3]]"#, r#","distance":900,"lod_of":[[1,2,3]]"#,
                    r#","lod_distance":900,"lod_of":[]"#, r#","lod_distance":900,"lod_of":[[1,2]]"#,
                    r#","lod_distance":6001,"lod_of":[[1,2,3]]"#] {
            assert_eq!(parse_far(&far(bad)), None, "{bad}");
        }
        assert_eq!(parse_far(&far(r#","lod_distance":6000,"lod_of":[[1,2,3]]"#)).unwrap().0[0].0.distance, 6000.0);
        assert_eq!(parse_far(&far(r#","distance":1001"#)), None, "only a far one is seen from past 1000 m");
        let solid = far(r#","lod_distance":900,"lod_of":[[1,2,3]]"#).replace(r#""solid":false"#, r#""solid":true"#);
        assert_eq!(parse_far(&solid), None, "a far placement is never solid");
    }

    #[test]
    fn null_keys_are_as_absent_ones_as_the_server_takes_them() {
        let row = |rest: &str| format!(r#"{{"version":1,"objects":[{{"model":"0x29d36e3922988b3d","pos":[10,20,30],"rotation":[0,0,0],"solid":false,"frozen":true{rest}}}]}}"#);
        let plain = parse_far(&row(r#","distance":150"#)).unwrap();
        for nulls in [r#","distance":150,"lod_of":null"#, r#","distance":150,"lod_distance":null,"lod_of":null"#] {
            assert_eq!(parse_far(&row(nulls)), Some(plain.clone()), "{nulls}");
        }
        let far = parse_far(&row(r#","lod_distance":900,"lod_of":[[1,2,3],[1,2,3]]"#)).unwrap();
        assert_eq!(parse_far(&row(r#","distance":null,"lod_distance":900,"lod_of":[[1,2,3]]"#)), Some(far.clone()));
        assert_eq!(far.0[0].1.as_deref(), Some(&[[1.0, 2.0, 3.0]][..]), "a position named twice is one");
        assert_eq!(parse_far(&row(r#","distance":null"#)), None, "no distance at all");
    }

    /// Two near cells, a far one standing in for both, and a farther one standing in for it.
    fn far_placer() -> Placer {
        let spec = |x: f32, distance: f32| Spec { model: 1 + x as u64, pos: [x, 0.0, 0.0], rotation: [0.0; 3], solid: false, frozen: true, distance };
        let mut p = Placer::default();
        for x in [0.0, 100.0] {
            p.entries.push(Entry::new("near".into(), Origin::MapFile { generation: 1 }, spec(x, 150.0)));
        }
        let far = |x: f32, of: &[[f32; 3]]| Entry { lod_of: Some(of.into()), ..Entry::new("far".into(), Origin::MapFile { generation: 1 }, spec(x, 900.0)) };
        p.entries.push(far(50.0, &[[0.0, 0.0, 0.0], [100.0, 0.0, 0.0]]));
        p.entries.push(far(60.0, &[[50.0, 0.0, 0.0]]));
        index(&mut p);
        p
    }

    /// A server's map whose far placements all name each other: each is weighed once a pass
    /// (200^4 visits without that would hang the game).
    #[test]
    fn far_placements_naming_each_other_are_weighed_once() {
        let spec = |x: f32| Spec { model: 1, pos: [x, 0.0, 0.0], rotation: [0.0; 3], solid: false, frozen: true, distance: 900.0 };
        let all: Vec<[f32; 3]> = (0..200).map(|k| [k as f32, 0.0, 0.0]).collect();
        let mut p = Placer::default();
        for k in 0..200 {
            p.entries.push(Entry { lod_of: Some(all.clone().into()), ..Entry::new("far".into(), Origin::MapFile { generation: 1 }, spec(k as f32)) });
        }
        index(&mut p);
        let t = Instant::now();
        mark_far(&mut p, Vector3::new(0.0, 0.0, 0.0), 0.0);
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
        assert!(p.entries.iter().all(|e| !e.lod_hidden), "none of them is in the game");
    }

    /// Far placements whose links lead back to themselves (also across resources) are never
    /// hidden for being covered, in any state: a cycle can't hide and bring back its members by
    /// turns. One above the cycle is hidden only while the cycle member it names is in the game
    /// (that one never goes, so nothing alternates); the rest of the map is as before.
    #[test]
    fn far_placements_on_a_cycle_stay_drawn_whatever_their_state() {
        let spec = |x: f32| Spec { model: 1, pos: [x, 0.0, 0.0], rotation: [0.0; 3], solid: false, frozen: true, distance: 900.0 };
        let far = |owner: &str, x: f32, of: &[f32]| Entry { lod_of: Some(of.iter().map(|&q| [q, 0.0, 0.0]).collect()),
            ..Entry::new(owner.into(), Origin::MapFile { generation: 1 }, spec(x)) };
        let mut p = Placer::default();
        p.entries.push(far("a", 1.0, &[2.0]));
        p.entries.push(far("b", 2.0, &[1.0])); // another resource closes the loop
        p.entries.push(far("a", 3.0, &[3.0])); // names itself
        p.entries.push(far("a", 4.0, &[1.0])); // above the cycle
        p.entries.push(Entry::new("a".into(), Origin::MapFile { generation: 1 }, spec(5.0)));
        p.entries.push(far("a", 6.0, &[5.0])); // an ordinary one
        index(&mut p);
        assert_eq!(p.lod_cycles, [0, 1, 2].into_iter().collect());
        let me = Vector3::new(0.0, 0.0, 0.0);
        let shown = State::Shown { guid: Guid::NONE, frozen: None, solid: None };
        for states in [[State::Away, State::Away], [shown, shown], [shown, State::Away]] {
            p.entries[0].state = states[0];
            p.entries[1].state = states[1];
            p.entries[2].state = states[0];
            p.entries[4].state = shown;
            for _ in 0..3 {
                mark_far(&mut p, me, 0.0);
                assert!(!p.entries[..3].iter().any(|e| e.lod_hidden), "a cycle's members stay drawn");
                let below_in = matches!(states[0], State::Shown { .. });
                assert_eq!(p.entries[3].lod_hidden, below_in, "above the cycle: covered only by a member in the game");
                assert!(p.entries[5].lod_hidden, "the ordinary far one still goes once its cell is in");
            }
        }
    }

    /// Many placements at one position, each far one naming it many times: the work of a pass is
    /// bounded, whatever is in the game.
    #[test]
    fn dense_far_links_cost_a_bounded_pass() {
        let spec = |x: f32| Spec { model: 1, pos: [x, 0.0, 0.0], rotation: [0.0; 3], solid: false, frozen: true, distance: 900.0 };
        let mut p = Placer::default();
        let shown = State::Shown { guid: Guid::NONE, frozen: None, solid: None };
        for _ in 0..2000 {
            p.entries.push(Entry { state: shown, ..Entry::new("near".into(), Origin::MapFile { generation: 1 }, spec(0.0)) });
        }
        let level1: Vec<[f32; 3]> = (1..=500).map(|k| [k as f32, 0.0, 0.0]).collect();
        for k in 1..=500 {
            p.entries.push(Entry { lod_of: Some(vec![[0.0, 0.0, 0.0]; 1].into()), ..Entry::new("far".into(), Origin::MapFile { generation: 1 }, spec(k as f32)) });
        }
        for k in 0..500 {
            p.entries.push(Entry { lod_of: Some(level1.clone().into()), ..Entry::new("far".into(), Origin::MapFile { generation: 1 }, spec(600.0 + k as f32 * 0.5)) });
        }
        index(&mut p);
        let t = Instant::now();
        mark_far(&mut p, Vector3::new(0.0, 0.0, 0.0), 0.0);
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        assert!(p.entries[2000..].iter().all(|e| e.lod_hidden), "everything is covered");
    }

    #[test]
    fn a_far_placement_goes_once_every_one_it_stands_in_for_is_in_the_game() {
        let mut p = far_placer();
        let me = Vector3::new(0.0, 0.0, 0.0);
        assert_eq!(p.lods, [2, 3]);
        assert!(p.reach < 200.0, "far placements stay out of the grid's reach");
        let shown = State::Shown { guid: Guid::NONE, frozen: None, solid: None };
        mark_far(&mut p, me, 0.0);
        assert!(!p.entries[2].lod_hidden && !p.entries[3].lod_hidden, "nothing near in: both far ones wanted");
        // One near cell in: the far one stays; the farther one goes, as the far one is in.
        p.entries[0].state = shown;
        p.entries[2].state = shown;
        mark_far(&mut p, me, 0.0);
        assert!(!p.entries[2].lod_hidden);
        assert!(p.entries[3].lod_hidden && deferred(&p.entries[3], &[]));
        // Both near cells in: the far one goes too. Once it is gone, the farther one stays gone,
        // as what the far one stands in for is in.
        p.entries[1].state = State::Released { guid: Guid::NONE, leaving: None, row_free: true };
        mark_far(&mut p, me, 0.0);
        assert!(p.entries[2].lod_hidden);
        p.entries[2].state = State::Away;
        mark_far(&mut p, me, 0.0);
        assert!(p.entries[2].lod_hidden && p.entries[3].lod_hidden);
        // A near cell the game doesn't have never keeps the far one up.
        p.entries[1].state = State::Refused;
        mark_far(&mut p, me, 0.0);
        assert!(p.entries[2].lod_hidden);
        // A near cell that goes (the player left): the far one comes back first.
        p.entries[0].state = State::Away;
        mark_far(&mut p, me, 0.0);
        assert!(!p.entries[2].lod_hidden && !deferred(&p.entries[2], &[]));
        assert!(!p.entries[3].lod_hidden, "the far one isn't in yet: the farther one is wanted meanwhile");
    }

    /// A skyline piece stays made behind what covers it, undrawn, and is drawn at the very look that
    /// finds some of that gone; one with a plainer one behind it, or seen no farther than near things, goes.
    #[test]
    fn a_skyline_piece_stays_made_while_it_is_covered() {
        let shown = State::Shown { guid: Guid::NONE, frozen: None, solid: None };
        let me = Vector3::new(0.0, 0.0, 0.0);
        let mut p = far_placer();
        for i in 2..4 { p.entries[i].spec.distance = 6000.0; }
        for i in 0..3 { p.entries[i].state = shown; }
        let look = |p: &mut Placer| {
            mark_far(p, me, 0.0);
            [2, 3].map(|i| (p.entries[i].lod_hidden, p.entries[i].lod_covered))
        };
        assert_eq!(look(&mut p), [(true, true), (false, true)]);
        // The far one lost its row and what it stood for goes too: drawn at once.
        p.entries[0].state = State::Away;
        p.entries[2].state = State::Away;
        assert_eq!(look(&mut p)[1], (false, false));
        p.entries[2].state = shown;
        p.entries[3].spec.distance = 1000.0;
        assert_eq!(look(&mut p)[1], (true, true), "no farther than near things may be seen");
    }

    /// Driving off: the far shape is made again, undrawn, while everything it stands for is still
    /// there, and is drawn before the first of that goes.
    #[test]
    fn a_far_placement_is_back_before_what_it_stands_in_for_goes() {
        let mut p = far_placer();
        let shown = State::Shown { guid: Guid::NONE, frozen: None, solid: None };
        for i in 0..2 { p.entries[i].state = shown; }
        let mut look = |x: f32, speed: f32| {
            mark_far(&mut p, Vector3::new(x, 0.0, 0.0), speed);
            (p.entries[2].lod_hidden, p.entries[2].lod_covered)
        };
        assert_eq!(look(50.0, 40.0), (true, true), "between them: not wanted");
        // The one at 100 goes past its 150 m at -50; 60 m before that the far one is made.
        assert_eq!(look(15.0, 40.0), (true, true));
        assert_eq!(look(-15.0, 40.0), (false, true), "made, not drawn");
        assert_eq!(look(5.0, 100.0), (false, true), "sooner when faster");
        // Shown to 175 m, and the game may take it before the next look has run.
        assert_eq!(look(-60.0, 40.0), (false, true));
        assert_eq!(look(-70.0, 40.0), (false, false), "drawn before the first goes");
        assert_eq!(look(-60.0, 100.0), (false, false));
    }

    #[test]
    fn view_priority_keeps_the_near_circle_and_respects_physical_slack() {
        let me = Vector3::new(0., 0., 0.);
        let view = Some([0., 1.]);
        let front = side_cost(view, me, [0., 500., 0.]);
        let back = side_cost(view, me, [0., -400., 0.]);
        assert_eq!(far_rank(500., front), 500.);
        assert!(far_rank(400., back) > far_rank(500., front));
        assert_eq!(far_rank(235., back), 235.);
        assert_eq!(far_limit(f32::INFINITY, back), f32::INFINITY);
        assert_eq!(far_limit(300., side_cost(None, me, [0., -500., 0.])), 300.);
        assert!((far_limit(far_rank(400., back) - KEEP_BEYOND, back) + KEEP_BEYOND - 400.).abs() < 0.01);
    }

    #[test]
    fn a_turn_in_place_can_admit_a_distant_object_without_taking_a_ground_row() {
        let mut p = far_placer();
        let me = Vector3::new(0., 0., 0.);
        p.entries[2].spec.pos = [0., -400., 0.];
        p.entries[3].spec.pos = [0., 500., 0.];
        index(&mut p);
        let rows = Some(TrackerCount { used: 259, size: 400, free_empty: false });
        p.far_view = Some([0., 1.]);
        far_room(&mut p, me, rows);
        assert!(p.entries[2].seen_from() < 400. && p.entries[3].seen_from() >= 500.);
        p.rank_at = Some((me, None));
        p.far_view = Some([0., -1.]);
        far_room(&mut p, me, rows);
        assert!(p.entries[2].seen_from() >= 400. && p.entries[3].seen_from() < 500.);
        assert!(p.rank_at.is_none());
    }

    /// Few script-entity rows: the far shapes of near ones draw in to the nearest that fit and leave
    /// room for near placements and for the plainer layer over all of them; with rows free again
    /// they are shown from farther in steps.
    #[test]
    fn far_placements_draw_in_when_rows_run_out() {
        let spec = |x: f32, distance: f32| Spec { model: 1, pos: [x, 0.0, 0.0], rotation: [0.0; 3], solid: false, frozen: true, distance };
        let far = |x: f32, of: Vec<[f32; 3]>, distance: f32| Entry { lod_of: Some(of.into()),
            ..Entry::new("m".into(), Origin::MapFile { generation: 1 }, spec(x, distance)) };
        let mut p = Placer::default();
        for k in 0..60 { p.entries.push(far(k as f32 * 10.0, vec![[k as f32 * 10.0, 5000.0, 0.0]], 600.0)); }
        let all = (0..60).map(|k| [k as f32 * 10.0, 0.0, 0.0]).collect();
        p.entries.push(far(1.0, all, 6000.0));
        index(&mut p);
        assert_eq!((p.entries[0].layer, p.entries[60].layer), (1, 2));
        let me = Vector3::new(0.0, 0.0, 0.0);
        let rows = |used| Some(TrackerCount { used, size: 400, free_empty: false });
        far_room(&mut p, me, rows(40));
        assert_eq!((p.entries[0].seen_from(), p.entries[60].seen_from()), (600.0, 6000.0));
        // 300 usable, 219 used: 81, less 40 for near ones and one for the plainer layer.
        far_room(&mut p, me, rows(219));
        assert_eq!((p.entries[0].seen_from(), p.entries[60].seen_from()), (400.0 - KEEP_BEYOND, 6000.0));
        // Down to 45 usable: 5 past the near ones' 40, one of them the plainer layer's.
        far_room(&mut p, me, rows(255));
        assert_eq!((p.entries[0].seen_from(), p.entries[60].seen_from()), (40.0 - KEEP_BEYOND, 6000.0));
        far_room(&mut p, me, rows(40));
        assert_eq!(p.entries[0].seen_from(), 40.0 - KEEP_BEYOND + FAR_HELD_STEP);
        // The rows are others': none of the far ones keeps one from the ground.
        // The table is 30 past what may be used: that comes out of the far ones too.
        for e in &mut p.entries[..60] { e.state = State::Shown { guid: Guid::NONE, frozen: Some(true), solid: Some(false) }; }
        far_room(&mut p, me, rows(330));
        assert_eq!(p.entries[0].seen_from(), 0.0, "60 are held, 30 too many and 40 to be left free");
        for e in &mut p.entries[..60] { e.state = State::Away; }
        for used in [260, 300, 400] {
            far_room(&mut p, me, rows(used));
            assert_eq!((p.entries[0].seen_from(), p.entries[60].seen_from()), (0.0, 0.0), "{used}");
        }
        for _ in 0..700 { far_room(&mut p, me, rows(40)); }
        assert_eq!((p.entries[0].seen_from(), p.entries[60].seen_from()), (600.0, 6000.0));
    }

    /// Three layers, as a town with a skyline has: few rows cost the mid tiles in front of the skyline,
    /// never the skyline, however far away it is; what no layer stands behind goes as late as that.
    #[test]
    fn what_has_nothing_plainer_behind_it_gets_rows_first() {
        let spec = |x: f32, distance: f32| Spec { model: 1, pos: [x, 0.0, 0.0], rotation: [0.0; 3], solid: false, frozen: true, distance };
        let far = |x: f32, of: Vec<[f32; 3]>, distance: f32| Entry { lod_of: Some(of.into()),
            ..Entry::new("m".into(), Origin::MapFile { generation: 1 }, spec(x, distance)) };
        let mut p = Placer::default();
        // 0..50 far shapes of near ones, 50..100 a mid tile over each, 100 the skyline over all of those,
        // 101 a far shape nothing stands over.
        for k in 1..=50 { p.entries.push(far(k as f32 * 10.0, vec![[k as f32 * 10.0, 5000.0, 0.0]], 600.0)); }
        for k in 1..=50 { p.entries.push(far(k as f32 * 10.0 + 1.0, vec![[k as f32 * 10.0, 0.0, 0.0]], 1500.0)); }
        p.entries.push(far(3000.0, (1..=50).map(|k| [k as f32 * 10.0 + 1.0, 0.0, 0.0]).collect(), 6000.0));
        p.entries.push(far(2500.0, vec![[2500.0, 5000.0, 0.0]], 4000.0));
        index(&mut p);
        assert_eq!([0, 50, 100, 101].map(|i| (p.entries[i].layer, p.entries[i].backed)), [(1, true), (2, true), (3, false), (1, false)]);
        // How many of each would be asked for now (one shown already stays a little farther out).
        let asked = |p: &Placer| {
            let within = |r: std::ops::Range<usize>| r.filter(|&i| {
                let e = &p.entries[i];
                in_reach(e.spec.pos[0], e.seen_from(), false)
            }).count();
            [within(0..50), within(50..100), within(100..101), within(101..102)]
        };
        let me = Vector3::new(0.0, 0.0, 0.0);
        // 300 usable: what is left of them and of the 40 kept for near ones.
        for (room, want) in [(102, [50, 50, 1, 1]), (80, [26, 50, 1, 1]), (30, [0, 26, 1, 1]), (2, [0, 0, 1, 1])] {
            p.far_held_to = Default::default();
            far_room(&mut p, me, Some(TrackerCount { used: 260 - room, size: 400, free_empty: false }));
            assert_eq!(asked(&p), want, "{room} rows");
        }
    }

    #[test]
    fn far_placements_are_looked_at_out_to_their_distance_and_never_cut_to_the_cull() {
        let mut p = far_placer();
        assert!(!near(&p, Vector3::new(800.0, 0.0, 0.0)).contains(&0), "the near cells are out of reach");
        assert!(near(&p, Vector3::new(800.0, 0.0, 0.0)).contains(&2));
        assert!(!near(&p, Vector3::new(2000.0, 0.0, 0.0)).contains(&2));
        keep_inside_cull(&mut p);
        assert_eq!(p.entries[2].spec.distance, 900.0);
        // Its map file names the far placements, and the near ones by their exact position.
        assert_eq!(p.by_pos[&[50.0f32, 0.0, 0.0].map(f32::to_bits)], [2]);
    }

    #[test]
    fn what_lies_ahead_is_made_a_little_earlier_and_stays() {
        let mut p = Placer::default();
        for (x, lod_of) in [(212.0, None), (216.0, None), (-212.0, None), (190.0, None), (212.0, Some(vec![[1.0f32; 3]].into()))] {
            let spec = Spec { model: 1, pos: [x, 0.0, 0.0], rotation: [0.0; 3], solid: true, frozen: true, distance: RELEASED_REACH };
            let mut e = Entry::new("m".into(), Origin::MapFile { generation: 1 }, spec);
            e.lod_of = lod_of;
            p.entries.push(e);
        }
        let due = |p: &Placer| p.entries.iter().map(|e| p.due_at(e, v3([0.0; 3]))).collect::<Vec<_>>();
        assert_eq!(due(&p), [false, false, false, true, false], "standing still");
        p.going = Some([1.0, 0.0]);
        assert_eq!(due(&p), [true, false, false, true, false]);
        // Made there, it isn't taken away again at the next look, nor by the game's own cull.
        const { assert!(EARLY < KEEP_BEYOND && RELEASED_REACH + EARLY < 223.0) };
        // Off to the side it would be gone from reach before it is any nearer.
        p.going = Some([0.6, 0.8]);
        assert!(!due(&p)[0]);
    }

    #[test]
    fn release_mode_keeps_every_object_inside_the_games_cull() {
        let at = |d: f32| Spec { model: 1, pos: [0.0; 3], rotation: [0.0; 3], solid: true, frozen: true, distance: d };
        let mut p = Placer::default();
        for d in [100.0, 195.0, 300.0, 1000.0] {
            p.entries.push(Entry::new("m".into(), Origin::MapFile { generation: 1 }, at(d)));
        }
        index(&mut p);
        assert!(p.reach > 1000.0);
        keep_inside_cull(&mut p);
        let got: Vec<f32> = p.entries.iter().map(|e| e.spec.distance).collect();
        assert_eq!(got, [100.0, 195.0, 195.0, 195.0]);
        // Shown objects are kept KEEP_BEYOND further: the outer edge stays under the ~223 m cull.
        assert!(p.reach <= 220.0 && RELEASED_REACH + KEEP_BEYOND < 223.0);
        // Nearer objects keep their own distance; a second pass changes nothing.
        keep_inside_cull(&mut p);
        assert_eq!(p.entries[0].spec.distance, 100.0);
    }

    #[test]
    fn a_look_goes_through_near_entries_and_those_in_play_only() {
        let at = |x: f32, y: f32| Spec { model: 1, pos: [x, y, 0.0], rotation: [0.0; 3], solid: true, frozen: true, distance: 150.0 };
        let mut p = Placer::default();
        // A 100 km line of entries 50 m apart: 2001 of them.
        for k in 0..=2000 {
            p.entries.push(Entry::new("a".into(), Origin::MapFile { generation: 1 }, at(k as f32 * 50.0, 0.0)));
        }
        // One shown far behind the player: still looked at, to be taken away.
        p.entries[2000].state = State::Shown { guid: Guid::default(), frozen: Some(true), solid: Some(true) };
        index(&mut p);
        let look = near(&p, v3([10_000.0, 0.0, 0.0]));
        assert!(look.contains(&2000), "in play");
        assert!(look.contains(&200) && look.contains(&197) && look.contains(&203), "within reach");
        // Nothing within reach is left out, and far entries are not gone through.
        let reach = |i: usize| (p.entries[i].spec.pos[0] - 10_000.0).abs() <= p.reach;
        assert!((0..p.entries.len()).filter(|&i| reach(i)).all(|i| look.contains(&i)));
        assert!(look.len() < 40, "{}", look.len());
        assert!(look.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn model_hash_accepts_sixteen_hex_with_or_without_prefix() {
        assert_eq!(parse_script_model("0x29d36e3922988b3d"), Some(0x29d3_6e39_2298_8b3d));
        assert_eq!(parse_script_model("0X29D36E3922988B3D"), Some(0x29d3_6e39_2298_8b3d));
        assert_eq!(parse_script_model("29d36e3922988b3d"), Some(0x29d3_6e39_2298_8b3d));
        for bad in ["", "0x", "0x0000000000000000", "0000000000000000", "0x29d36e39", "29d36e3922988b3g", " 29d36e3922988b3d", "+29d36e3922988b3"] {
            assert_eq!(parse_script_model(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn site_classification_defers_doomed_guids_without_treating_as_occupied() {
        let g_shown = Guid { low: 1, high: 0 };
        let g_doomed = Guid { low: 2, high: 0 };
        let g_foreign = Guid { low: 3, high: 0 };
        let pos = [10.0, 20.0, 30.0];
        let near_v = Some(v3([10.5, 20.0, 30.0]));
        let far_v = Some(v3([20.0, 20.0, 30.0]));

        assert_eq!(classify_site(Some(Guid::NONE), |_| None, pos, &[], &[]), Site::Empty);
        assert_eq!(classify_site(Some(g_shown), |_| near_v, pos, &[g_shown], &[]), Site::Empty);
        assert_eq!(classify_site(Some(g_doomed), |_| near_v, pos, &[], &[g_doomed]), Site::Deleting);
        assert_eq!(classify_site(Some(g_doomed), |_| far_v, pos, &[], &[g_doomed]), Site::Empty);
        assert_eq!(classify_site(Some(g_foreign), |_| near_v, pos, &[], &[g_doomed]), Site::Occupied);
        assert_eq!(classify_site(Some(g_foreign), |_| far_v, pos, &[], &[]), Site::Empty);
        assert_eq!(classify_site(None, |_| None, pos, &[], &[]), Site::Occupied);
    }

    #[test]
    fn model_unload_waits_while_sibling_is_loading_or_asked_and_dedups_queue() {
        let now = Instant::now();
        let mut p = Placer::default();
        let s = Spec::new(0x1111, [1.0, 2.0, 3.0], [0.0; 3], true, true, 100.0).unwrap();
        p.set_server_prop("hq", 1, s, now).unwrap();
        p.set_server_prop("hq", 2, s, now).unwrap();
        p.entries[0].state = State::Loading(now);
        p.entries[1].state = State::Asked(Pending::new(now, 2.0, s.pos));
        index(&mut p);

        assert!(model_in_use(&p, 0x1111, Some(0)), "entry 1 is still Asked");
        assert!(model_in_use(&p, 0x1111, Some(1)), "entry 0 is still Loading");
        assert!(!model_in_use(&p, 0x2222, None));

        // Removing entry 0 queues model 0x1111 once, while entry 1 still keeps it in use.
        assert!(p.remove_server_prop(1, now));
        assert_eq!(p.pending_unloads.iter().map(|u| u.model).collect::<Vec<_>>(), vec![0x1111]);
        assert!(model_in_use(&p, 0x1111, None));

        // Removing entry 1 does not duplicate 0x1111 in pending_unloads, and now it is free to unload.
        assert!(p.remove_server_prop(2, now));
        assert_eq!(p.pending_unloads.iter().map(|u| u.model).collect::<Vec<_>>(), vec![0x1111]);
        assert!(!model_in_use(&p, 0x1111, None));
    }

    #[test]
    fn spec_and_hide_validate_bounds_in_f64_before_casting_to_f32() {
        // Values that would round inside the range if truncated to f32 first must be rejected.
        assert!(Spec::new(1, [100_000.003, 0.0, 0.0], [0.0; 3], true, true, 100.0).is_err());
        assert!(Spec::new(1, [0.0; 3], [0.0, 0.0, 360.00001], true, true, 100.0).is_err());
        assert!(Spec::new(1, [0.0; 3], [0.0; 3], true, true, 0.99999998).is_err());
        assert!(Spec::new(1, [0.0; 3], [0.0; 3], true, true, 1000.00003).is_err());
        assert!(Spec::new(1, [f64::NAN, 0.0, 0.0], [0.0; 3], true, true, 100.0).is_err());
        assert!(Spec::new(1, [f64::INFINITY, 0.0, 0.0], [0.0; 3], true, true, 100.0).is_err());
        assert!(HideSpec::new(1, [100_000.003, 0.0, 0.0], 1.0).is_err());
        assert!(HideSpec::new(1, [0.0; 3], 0.099999998).is_err());
        assert!(HideSpec::new(1, [0.0; 3], 25.0000009).is_err());
        // Exact boundary values succeed.
        assert!(Spec::new(1, [-100_000.0, 100_000.0, 0.0], [-360.0, 360.0, 0.0], true, true, 1.0).is_ok());
        assert!(Spec::new(1, [0.0; 3], [0.0; 3], true, true, 1000.0).is_ok());
        assert!(HideSpec::new(1, [100_000.0, -100_000.0, 0.0], 0.1).is_ok());
        assert!(HideSpec::new(1, [0.0; 3], 25.0).is_ok());
    }

    #[test]
    fn script_placed_objects_stay_apart_from_server_props_and_go_with_their_resource() {
        let now = Instant::now();
        let mut p = Placer::default();
        let s1 = Spec::new(0x1111, [1.0, 2.0, 3.0], [0.0; 3], true, true, 80.0).unwrap();
        p.set_server_prop("house", 1, s1, now).unwrap();
        let a = p.place_scripted("house", s1).unwrap();
        let b = p.place_scripted("house", s1).unwrap();
        let c = p.place_scripted("other", s1).unwrap();
        assert!(a != b && b != c);
        assert_eq!(p.entries.iter().filter(|e| e.script_id().is_some()).count(), 3);
        // A shown one leaves through the pending deletes.
        let g = Guid { low: 7, high: 0 };
        let at = p.entries.iter().position(|e| e.script_id() == Some(a)).unwrap();
        p.entries[at].state = State::Shown { guid: g, frozen: Some(true), solid: Some(true) };
        assert!(p.drop_scripted(|e| e.owner == "house" && e.script_id() == Some(a), now));
        assert_eq!(p.pending_deletes.iter().map(|d| d.guid).collect::<Vec<_>>(), vec![g]);
        // Another resource can't take it out, and a server snapshot doesn't either.
        assert!(!p.drop_scripted(|e| e.owner == "other" && e.script_id() == Some(b), now));
        assert!(p.retain_server_props(&std::collections::HashSet::new(), now));
        assert_eq!(p.entries.iter().filter(|e| e.script_id().is_some()).count(), 2);
        // The resource stops: its own go, the other resource's stay.
        retire(&mut p, "house");
        assert!(p.drop_scripted(|e| e.owner == "house", now));
        assert_eq!(p.entries.iter().filter_map(Entry::script_id).collect::<Vec<_>>(), vec![c]);
        // The cap is per resource.
        for _ in 0..SCRIPT_PER_RESOURCE - 1 {
            p.place_scripted("other", s1).unwrap();
        }
        assert!(p.place_scripted("other", s1).is_err());
        assert!(p.place_scripted("house", s1).is_ok());
        assert!(script_spec("0x0000000000001111", [0.0; 3], [0.0; 3], true, true, 80.0).is_ok());
        assert!(script_spec("chair", [0.0; 3], [0.0; 3], true, true, 80.0).is_err());
        assert_eq!(script_spec("0x0000000000001111", [0.0; 3], [0.0; 3], true, true, 0.0).unwrap_err(), "distance must be a number from 1 to 1000");
    }

    #[test]
    fn server_props_stay_isolated_from_map_entries_across_swap_remove_and_snapshots() {
        let now = Instant::now();
        let mut p = Placer::default();
        let s1 = Spec::new(0x1111, [1.0, 2.0, 3.0], [0.0; 3], true, true, 150.0).unwrap();
        let s2 = Spec::new(0x2222, [4.0, 5.0, 6.0], [0.0, 0.0, 45.0], true, true, 150.0).unwrap();

        p.entries.push(Entry::new("hq".into(), Origin::MapFile { generation: 1 }, s1));
        p.set_server_prop("hq", 1, s1, now).unwrap();
        p.set_server_prop("hq", 2, s2, now).unwrap();
        let g_srv1 = Guid { low: 10, high: 0 };
        let g_srv2 = Guid { low: 20, high: 0 };
        p.entries[1].state = State::Shown { guid: g_srv1, frozen: Some(true), solid: Some(true) };
        p.entries[2].state = State::Shown { guid: g_srv2, frozen: Some(true), solid: Some(true) };
        index(&mut p);

        // Identical snapshot re-upsert is a no-op without flickering.
        p.set_server_prop("hq", 2, s2, now).unwrap();
        assert_eq!(p.entries[2].state, State::Shown { guid: g_srv2, frozen: Some(true), solid: Some(true) });
        assert!(p.pending_deletes.is_empty());

        // Map retire never touches server props.
        retire(&mut p, "hq");
        assert_eq!(p.entries.iter().filter(|e| e.is_server_prop()).count(), 2);

        // Single remove patches server_idx and live in place on swap_remove.
        assert!(p.remove_server_prop(1, now));
        assert!(!p.server_dirty);
        assert!(!p.live_dirty);
        assert_eq!(p.server_idx, vec![1]);
        assert_eq!(p.live, vec![1]);
        assert_eq!(p.entries[1].server_id(), Some(2));
        assert_eq!(p.pending_deletes.iter().map(|d| d.guid).collect::<Vec<_>>(), vec![g_srv1]);

        // Snapshot retain prunes missing server prop #2 without touching map file entry.
        let keep = std::collections::HashSet::new();
        assert!(p.retain_server_props(&keep, now));
        assert_eq!(p.pending_deletes.iter().map(|d| d.guid).collect::<Vec<_>>(), vec![g_srv1, g_srv2]);
        assert_eq!(p.entries.iter().filter(|e| e.is_server_prop()).count(), 0);
        assert_eq!(p.entries.iter().filter(|e| e.is_map_file()).count(), 1);
    }

    #[test]
    fn server_props_enforce_caps_and_validate_wire_items() {
        let now = Instant::now();
        let mut p = Placer::default();
        let s = Spec::new(0x1111, [1.0, 2.0, 3.0], [0.0; 3], true, true, 150.0).unwrap();
        for (idx, owner) in ["r0", "r1", "r2", "r3"].into_iter().enumerate() {
            let base = (idx as u64) * 1000;
            for i in 1..=(SERVER_PER_RESOURCE as u64) {
                p.set_server_prop(owner, base + i, s, now).unwrap();
            }
            assert!(p.set_server_prop(owner, base + 999, s, now).is_err());
        }
        // Global SERVER_ALL (2048) cap enforced across resources.
        assert!(p.set_server_prop("r4", 9000, s, now).is_err());
        assert!(p.remove_server_prop(1, now));
        assert!(p.set_server_prop("r4", 9000, s, now).is_ok());

        let good = serde_json::json!({
            "id": 5, "r": "cones", "m": "0x00000000000000b2",
            "p": [1.0, 2.0, 3.0], "rot": [0.0, 0.0, 90.0],
            "s": true, "f": true, "d": 150.0
        });
        assert!(parse_server_item(&good).is_some());
        for bad in [
            serde_json::json!({"id": 0, "r": "cones", "m": "0x00000000000000b2", "p": [0,0,0], "rot": [0,0,0], "s": true, "f": true, "d": 150}),
            serde_json::json!({"id": 1, "r": "", "m": "0x00000000000000b2", "p": [0,0,0], "rot": [0,0,0], "s": true, "f": true, "d": 150}),
            serde_json::json!({"id": 1, "r": "bad\nname", "m": "0x00000000000000b2", "p": [0,0,0], "rot": [0,0,0], "s": true, "f": true, "d": 150}),
            serde_json::json!({"id": 1, "r": "cones", "m": "0x0000000000000000", "p": [0,0,0], "rot": [0,0,0], "s": true, "f": true, "d": 150}),
            serde_json::json!({"id": 1, "r": "cones", "m": "0x00000000000000b2", "p": [200000,0,0], "rot": [0,0,0], "s": true, "f": true, "d": 150}),
        ] {
            assert!(parse_server_item(&bad).is_none(), "{bad}");
        }
        // Reassigning an existing server prop's owner cannot bypass SERVER_PER_RESOURCE.
        assert!(p.set_server_prop("r1", 9000, s, now).is_err());

        // Map files' entries are not counted against server props: 200,000 of them leave room.
        let mut full = Placer::default();
        full.entries.reserve(200_000);
        for _ in 0..200_000 {
            full.entries.push(Entry::new("m".into(), Origin::MapFile { generation: 1 }, s));
        }
        assert!(full.set_server_prop("s", 1, s, now).is_ok());
    }

    #[test]
    fn staged_full_cap_snapshot_prunes_before_inserting_and_spec_change_retires_old() {
        let now = Instant::now();
        let mut p = Placer::default();
        let s = Spec::new(0x1111, [1.0, 2.0, 3.0], [0.0; 3], true, true, 150.0).unwrap();
        // Fill resource to full 512 cap with IDs 1..=512.
        for i in 1..=(SERVER_PER_RESOURCE as u64) {
            p.set_server_prop("roadblocks", i, s, now).unwrap();
        }
        // Stage a replacement snapshot with brand-new IDs 1001..=1512 (full cap replacement).
        let mut staged = std::collections::BTreeMap::new();
        for i in 1001..=(1000 + SERVER_PER_RESOURCE as u64) {
            stage_server_item(&mut staged, i, "roadblocks", s).unwrap();
        }
        // Prune first, then upsert — must end with all 512 new props (never 0!).
        let keep: std::collections::HashSet<u64> = staged.keys().copied().collect();
        p.retain_server_props(&keep, now);
        for (id, (owner, spec)) in staged {
            p.set_server_prop(&owner, id, spec, now).unwrap();
        }
        assert_eq!(p.entries.iter().filter(|e| e.is_server_prop()).count(), SERVER_PER_RESOURCE);
        assert!(p.entries.iter().all(|e| e.server_id().is_some_and(|id| id >= 1001)));

        // Non-solid spawn flipped to solid == true retires old guid so ask() installs collision.
        let mut p2 = Placer::default();
        let ghost = Spec::new(0x1111, [1.0, 2.0, 3.0], [0.0; 3], false, true, 150.0).unwrap();
        p2.set_server_prop("hq", 1, ghost, now).unwrap();
        let g = Guid { low: 77, high: 0 };
        p2.entries[0].state = State::Shown { guid: g, frozen: Some(true), solid: Some(false) };
        p2.entries[0].solid_state = SolidState::NotRequested;
        p2.set_server_prop("hq", 1, s, now).unwrap();
        assert_eq!(p2.entries[0].state, State::Away);
        assert_eq!(p2.pending_deletes.iter().map(|d| d.guid).collect::<Vec<_>>(), vec![g]);
    }

    // --- Mock-Mod integration tests for cleanup confirmation/retry, move durability, and solid receipts ---

    mod native_harness {
        use super::*;
        use std::cell::RefCell;
        use std::collections::{HashMap, HashSet};
        use std::ffi::{c_char, c_void};
        use larp_mod_api::{Api, CommandFn, RawPad, RawRow, ScriptStartFn, TickFn, VERSION};

        #[derive(Clone, Debug)]
        pub(super) struct EntityInfo {
            pub(super) exists: bool,
            pub(super) model: u64,
            pub(super) entity_type: i32,
            pub(super) belongs: bool,
            pub(super) pos: [f32; 3],
        }

        impl EntityInfo {
            pub(super) fn owned(model: u64, pos: [f32; 3]) -> Self {
                Self { exists: true, model, entity_type: 3, belongs: true, pos }
            }
        }

        pub(super) struct MockHost {
            pub(super) player_pos: [f32; 3],
            pub(super) entities: HashMap<(u64, u64), EntityInfo>,
            pub(super) fail_natives: HashSet<u64>,
            pub(super) unloaded_models: HashSet<u64>,
            pub(super) fail_counts: HashMap<u64, usize>,
            pub(super) delete_immediately: bool,
            /// What GET_CLOSEST_OBJECT_OF_TYPE answers (none when unset).
            pub(super) closest: Option<(u64, u64)>,
            /// GET_MODEL_DIMENSIONS' (min z, max z); 0..2 m when unset.
            pub(super) dimensions_z: Option<(f32, f32)>,
            pub(super) calls: Vec<u64>,
            pub(super) logs: Vec<String>,
            /// After SET_ENTITY_AS_MISSION_ENTITY on one, DOES_ENTITY_BELONG_TO_THIS_SCRIPT fails
            /// for it (taken, but unreadable).
            pub(super) owner_unreadable_after_mission: bool,
            pub(super) owner_unreadable: HashSet<(u64, u64)>,
        }

        impl Default for MockHost {
            fn default() -> Self {
                Self {
                    player_pos: [0.0, 0.0, 0.0],
                    entities: HashMap::new(),
                    fail_natives: HashSet::new(),
                    unloaded_models: HashSet::new(),
                    fail_counts: HashMap::new(),
                    delete_immediately: false,
                    closest: None,
                    dimensions_z: None,
                    calls: Vec::new(),
                    logs: Vec::new(),
                    owner_unreadable_after_mission: false,
                    owner_unreadable: HashSet::new(),
                }
            }
        }

        thread_local! {
            pub(super) static HOST: RefCell<MockHost> = RefCell::new(MockHost::default());
        }

        fn guid_key(args: &[u64]) -> (u64, u64) {
            (args[0], args[1])
        }

        extern "C" fn invoke(hash: u64, args: *const u64, count: u32, out: *mut u64) -> bool {
            HOST.with_borrow_mut(|h| {
                h.calls.push(hash);
                let args = unsafe { std::slice::from_raw_parts(args, count as usize) };
                unsafe { std::ptr::write_bytes(out, 0, 4); }
                if h.fail_natives.contains(&hash) {
                    return false;
                }
                if let Some(left) = h.fail_counts.get_mut(&hash)
                    && *left > 0
                {
                    *left -= 1;
                    return false;
                }
                match hash {
                    n::PLAYER_PED_ID => unsafe {
                        out.write(999);
                        out.add(1).write(1);
                    },
                    n::GET_ENTITY_COORDS => {
                        let pos = if args[0] == 999 && args[1] == 1 {
                            h.player_pos
                        } else if let Some(e) = h.entities.get(&guid_key(args)) {
                            e.pos
                        } else {
                            return false;
                        };
                        // As the host returns a vector: x and y packed in one slot, z in the next.
                        unsafe {
                            out.write(u64::from(pos[0].to_bits()) | (u64::from(pos[1].to_bits()) << 32));
                            out.add(1).write(u64::from(pos[2].to_bits()));
                        }
                    }
                    n::IS_SCREEN_FADED_IN | n::IS_MODEL_VALID => unsafe { out.write(1); },
                    n::HAS_MODEL_LOADED => unsafe { out.write(u64::from(!h.unloaded_models.contains(&args[0]))); },
                    n::GET_MODEL_DIMENSIONS => unsafe {
                        let (min, max) = (args[1] as *mut f32, args[2] as *mut f32);
                        let z = h.dimensions_z.unwrap_or((0.0, 2.0));
                        for (k, (lo, hi)) in [(-1.0f32, 1.0f32), (-1.0, 1.0), z].into_iter().enumerate() {
                            min.add(k).write(lo);
                            max.add(k).write(hi);
                        }
                    },
                    n::REQUEST_MODEL => {}
                    n::IS_MODEL_A_PED | n::IS_MODEL_A_VEHICLE => unsafe { out.write(0); },
                    n::GET_CLOSEST_OBJECT_OF_TYPE => {
                        if let Some((low, high)) = h.closest {
                            unsafe {
                                out.write(low);
                                out.add(1).write(high);
                            }
                        }
                    }
                    n::GET_ENTITY_ATTACHED_TO => {}
                    n::DOES_ENTITY_EXIST => {
                        let exists = h.entities.get(&guid_key(args)).is_some_and(|e| e.exists);
                        unsafe { out.write(u64::from(exists)); }
                    }
                    n::GET_ENTITY_MODEL => {
                        let Some(e) = h.entities.get(&guid_key(args)) else { return false };
                        unsafe { out.write(e.model); }
                    }
                    n::GET_ENTITY_TYPE => {
                        let Some(e) = h.entities.get(&guid_key(args)) else { return false };
                        unsafe { out.write(e.entity_type as u64); }
                    }
                    n::DOES_ENTITY_BELONG_TO_THIS_SCRIPT if h.owner_unreadable.contains(&guid_key(args)) => return false,
                    n::IS_ENTITY_A_MISSION_ENTITY | n::DOES_ENTITY_BELONG_TO_THIS_SCRIPT => {
                        let Some(e) = h.entities.get(&guid_key(args)) else { return false };
                        unsafe { out.write(u64::from(e.belongs)); }
                    }
                    n::DELETE_OBJECT => {
                        let ptr = args[0] as *mut Guid;
                        let g = unsafe { *ptr };
                        if h.delete_immediately
                            && let Some(e) = h.entities.get_mut(&(g.low, g.high))
                        {
                            e.exists = false;
                        }
                        unsafe { ptr.write(Guid::NONE); }
                    }
                    n::SET_ENTITY_AS_MISSION_ENTITY => {
                        if let Some(e) = h.entities.get_mut(&guid_key(args)) { e.belongs = true; }
                        if h.owner_unreadable_after_mission { h.owner_unreadable.insert(guid_key(args)); }
                    }
                    n::SET_ENTITY_COORDS_NO_OFFSET => {
                        if let Some(e) = h.entities.get_mut(&guid_key(args)) {
                            e.pos = [f32::from_bits(args[2] as u32), f32::from_bits((args[2] >> 32) as u32), f32::from_bits(args[3] as u32)];
                        }
                    }
                    n::SET_OBJECT_AS_NO_LONGER_NEEDED => {
                        let ptr = args[0] as *mut Guid;
                        let g = unsafe { *ptr };
                        if let Some(e) = h.entities.get_mut(&(g.low, g.high)) { e.belongs = false; }
                        unsafe { ptr.write(Guid::NONE); }
                    }
                    n::SET_MODEL_AS_NO_LONGER_NEEDED
                    | n::REMOVE_MODEL_HIDE
                    | n::CREATE_MODEL_HIDE_EXCLUDING_SCRIPT_OBJECTS
                    | n::CREATE_OBJECT
                    | n::SET_ENTITY_ROTATION
                    | n::FREEZE_ENTITY_POSITION
                    | n::SET_ENTITY_VISIBLE
                    | n::SET_ENTITY_COLLISION => {}
                    _ => return false,
                }
                true
            })
        }

        extern "C" fn log_cb(_module: *const c_char, text: *const c_char) {
            if !text.is_null() {
                let s = unsafe { std::ffi::CStr::from_ptr(text) }.to_string_lossy().into_owned();
                HOST.with_borrow_mut(|h| h.logs.push(s));
            }
        }

        macro_rules! unused {
            ($name:ident($($arg:ident: $ty:ty),*) -> $result:ty) => {
                extern "C" fn $name($($arg: $ty),*) -> $result { unreachable!("unexpected host callback") }
            };
        }
        unused!(register(_tick: TickFn, _user: *mut c_void) -> ());
        unused!(key(_key: u32) -> bool);
        unused!(native(_hash: u64) -> bool);
        unused!(ticks() -> u64);
        unused!(command(_name: *const c_char, _command: CommandFn, _user: *mut c_void) -> ());
        unused!(reply(_text: *const c_char) -> ());
        unused!(panel(_surface: u32, _columns: u16, _rows: *const RawRow, _count: u32) -> bool);
        unused!(hide(_surface: u32) -> ());
        unused!(notify(_text: *const c_char, _ms: u32) -> ());
        unused!(toggle(_on: bool) -> ());
        unused!(pad(_out: *mut RawPad) -> bool);
        unused!(data() -> *const c_char);
        unused!(seconds() -> f64);
        unused!(script(_filter: ScriptStartFn, _user: *mut c_void) -> ());
        unused!(typed(_out: *mut u32, _max: u32) -> u32);

        static API: Api = Api {
            size: std::mem::size_of::<Api>() as u32, version: VERSION, log: log_cb, on_tick: register,
            invoke, key_pressed: key, key_down: key, native_exists: native, tick_count: ticks,
            on_command: command, reply, show_panel: panel, hide_panel: hide, notify, capture_input: toggle,
            pad, pad_pressed: key, data_dir: data, on_unload: register, seconds, on_script_start: script,
            bare_content: toggle, want_text: toggle, typed,
        };

        pub(super) fn with_mock(host: MockHost) -> Mod {
            HOST.set(host);
            Mod::new(&API, "map-objects-test").unwrap()
        }
    }

    struct TestTracker;
    impl TestTracker {
        fn at(used: usize) -> Self {
            TEST_TRACKER.set(Some(TrackerCount { used, size: 400, free_empty: used == 400 }));
            Self
        }
    }
    impl Drop for TestTracker {
        fn drop(&mut self) { TEST_TRACKER.set(None); }
    }

    fn world_prop(p: &mut Placer, id: u64, pos: [f32; 3], guid: Guid, model: u64, now: Instant) {
        let spec = Spec::new(model, pos.map(f64::from), [0.0; 3], false, true, 150.0).unwrap();
        p.set_server_prop("maps", id, spec, now).unwrap();
        p.entries.last_mut().unwrap().state = State::Released { guid, leaving: None, row_free: true };
        native_harness::HOST.with_borrow_mut(|h| {
            let mut e = native_harness::EntityInfo::owned(model, pos);
            e.belongs = false;
            h.entities.insert((guid.low, guid.high), e);
        });
    }

    #[test]
    fn preparation_crossing_deadline_still_dispatches_one_safe_transaction() {
        use native_harness::{HOST, MockHost, with_mock};
        let m = with_mock(MockHost::default());
        let _tracker = TestTracker::at(0);
        let now = Instant::now();
        let mut p = Placer::default();
        for i in 1..=2 {
            let spec = Spec::new(50 + i, [i as f64 * 8.0, 0.0, 0.0], [0.0; 3], false, true, 150.0).unwrap();
            p.set_server_prop("maps", i, spec, now).unwrap();
        }
        index(&mut p);
        p.due.extend([0, 1]);
        let spent = std::cell::Cell::new(false);
        let mut budget = PrepareBudget::new(|| spent.get());
        budget.reserve_first = true;
        advance(&m, &mut p, now, v3([0.0; 3]), &[], &mut budget, &mut |_, _| {
            spent.set(true);
            crate::own_models::SolidStatus::Ready
        });
        assert!(matches!(p.entries[0].state, State::Asked(_)));
        assert_eq!(p.entries[1].state, State::Away);
        assert_eq!(HOST.with_borrow(|h| h.calls.iter().filter(|&&h| h == n::CREATE_OBJECT).count()), 1);
    }

    #[test]
    fn loading_is_not_a_row_reservation_and_a_budget_stop_is_not_row_pressure() {
        use native_harness::{MockHost, with_mock};
        let m = with_mock(MockHost::default());
        let _tracker = TestTracker::at(2);
        let t = Instant::now();
        let mut p = Placer { release_mode: Some(true), ..Default::default() };
        for i in 0..1800 {
            let spec = Spec::new(0x2000 + i as u64, [12.0, 0.0, 0.0], [0.0; 3], true, true, 150.0).unwrap();
            let mut entry = Entry::new("strip".into(), Origin::MapFile { generation: 1 }, spec);
            if i < 128 { entry.state = State::Loading(t); }
            p.entries.push(entry);
        }
        index(&mut p);
        p.due.extend(128..1800);
        advance(&m, &mut p, t, v3([0.0; 3]), &[], &mut PrepareBudget::new(|| true),
            &mut |_, _| panic!("no time slice"));
        assert_eq!(p.loading_models, 128);
        assert_eq!(p.tracker_room_now, Some(298));
        assert_eq!(p.waiting_rows, 0);
        // Only a real tracker ceiling closes this gate, even if it is from other producers.
        TEST_TRACKER.set(Some(TrackerCount { used: 300, size: 400, free_empty: false }));
        advance(&m, &mut p, t, v3([0.0; 3]), &[], &mut PrepareBudget::new(|| true),
            &mut |_, _| panic!("no time slice"));
        assert_eq!(p.waiting_rows, 1800);
        assert_eq!(p.waiting_world_cap, 0);
    }

    struct TestRecords;
    impl TestRecords {
        fn at(used: u32, cap: u32) -> Self {
            TEST_RECORDS.set(Some(PoolReading::Counts(used, cap)));
            Self
        }
    }
    impl Drop for TestRecords {
        fn drop(&mut self) {
            TEST_RECORDS.set(None);
            POOL_CAP.set(0);
        }
    }

    #[test]
    fn an_unreadable_sample_after_a_good_one_pauses_creates() {
        use PoolReading::*;
        // Another build, never read in this process: no limit, as before the gate.
        assert_eq!(gate_sample(None, NotThisTitle), None);
        // This build but unreadable, even before any good reading: shut.
        assert_eq!(pool_room(gate_sample(None, Unreadable), 0), 0);
        // Known, then unreadable or not matching: shut.
        assert_eq!(pool_room(gate_sample(Some(1850), Unreadable), 0), 0);
        assert_eq!(pool_room(gate_sample(Some(1850), NotThisTitle), 0), 0);
        // Counts: the real room.
        assert_eq!(pool_room(gate_sample(Some(1850), Counts(300, 1850)), 0), 1387 - 300 - 16);

        // Through the gate: full -> unreadable -> drained.
        POOL_CAP.set(0);
        let mut gate = PoolGate::default();
        TEST_RECORDS.set(Some(NotThisTitle));
        assert_eq!(gate.read(), None, "never read here: no limit");
        TEST_RECORDS.set(Some(Counts(1850, 1850)));
        assert_eq!(pool_room(gate.read(), 0), 0);
        TEST_RECORDS.set(Some(Unreadable));
        assert_eq!(pool_room(gate.read(), 0), 0, "unreadable after a reading: paused");
        assert_eq!(gate.unreadable, 1);
        TEST_RECORDS.set(Some(Counts(300, 1850)));
        assert_eq!(pool_room(gate.read(), 0), 1387 - 300 - 16);

        // A placer clear (disconnect, rejoin) keeps the pool known: still shut on a failed read.
        TEST_RECORDS.set(Some(Counts(1850, 1850)));
        assert_eq!(pool_room(gate.read(), 0), 0);
        let mut gate = PoolGate::default();
        TEST_RECORDS.set(Some(NotThisTitle));
        assert_eq!(pool_room(gate.read(), 0), 0, "known pool survives the clear");
        TEST_RECORDS.set(Some(Unreadable));
        assert_eq!(pool_room(gate.read(), 0), 0);
        TEST_RECORDS.set(Some(Counts(300, 1850)));
        assert_eq!(pool_room(gate.read(), 0), 1387 - 300 - 16);

        // Supported but unreadable before any good reading in this process: paused.
        POOL_CAP.set(0);
        let mut gate = PoolGate::default();
        TEST_RECORDS.set(Some(Unreadable));
        assert_eq!(pool_room(gate.read(), 0), 0);
        TEST_RECORDS.set(None);
        POOL_CAP.set(0);
    }

    #[test]
    fn creates_stop_at_three_quarters_of_the_side_records() {
        // 3/4 of the measured 1850 is 1387: used + in flight + 16 must stay under it.
        assert_eq!(pool_room(Some((0, 1850)), 0), 1371);
        assert_eq!(pool_room(Some((1370, 1850)), 0), 1);
        assert_eq!(pool_room(Some((1371, 1850)), 0), 0);
        assert_eq!(pool_room(Some((1850, 1850)), 0), 0);
        assert_eq!(pool_room(Some((u32::MAX, 1850)), 0), 0);
        assert_eq!(pool_room(Some((1000, 1850)), 370), 1);
        assert_eq!(pool_room(Some((1000, 1850)), 371), 0);
        assert_eq!(pool_room(Some((0, 1850)), usize::MAX), 0);
        // No reading, or a cap of 0: no limit, as before the gate.
        assert_eq!(pool_room(None, 10_000), usize::MAX);
        assert_eq!(pool_room(Some((5, 0)), 0), usize::MAX);
        assert_eq!([pool_band(None), pool_band(Some((924, 1850))), pool_band(Some((925, 1850))),
            pool_band(Some((1388, 1850))), pool_band(Some((5, 0)))], [0, 0, 1, 2, 0]);
    }

    #[test]
    fn the_pool_caps_live_objects_below_the_world_cap() {
        let t = Instant::now();
        let mut p = Placer { release_mode: Some(true), ..Default::default() };
        for i in 0..3u64 {
            let spec = Spec::new(0x10 + i, [i as f64 * 8.0, 0.0, 0.0], [0.0; 3], false, true, 150.0).unwrap();
            let mut e = Entry::new("strip".into(), Origin::MapFile { generation: 1 }, spec);
            e.state = State::Asked(Pending::new(t, 2.0, spec.pos));
            p.entries.push(e);
        }
        index(&mut p);
        let admission = Admission::new(&p.entries, &p.pending_deletes, &p.live);
        let tracker = Some(TrackerCount { used: 0, size: 8192, free_empty: false });
        let (world, _) = create_room(&p, &admission, tracker, None);
        // The world cap alone would let 4,000 in; the pool, with 3 creates in flight, 368.
        assert!(world > 1000, "{world}");
        assert_eq!(create_room(&p, &admission, tracker, Some((1000, 1850))), (1371 - 1000 - 3, false));
        assert_eq!(create_room(&p, &admission, tracker, Some((1368, 1850))), (0, true));
        // Shut by the world's own rows, it is not a pool hold.
        let full = Some(TrackerCount { used: 8192, size: 8192, free_empty: true });
        assert_eq!(create_room(&p, &admission, full, Some((1368, 1850))), (0, false));
    }

    #[test]
    fn a_held_create_stays_loading_and_is_made_once_the_pool_drains() {
        use native_harness::{HOST, MockHost, with_mock};
        let m = with_mock(MockHost::default());
        let _tracker = TestTracker::at(2);
        let records = TestRecords::at(1500, 1850);
        let t = Instant::now();
        let mut p = Placer { release_mode: Some(true), ..Default::default() };
        let spec = Spec::new(8, [20.0, 0.0, 0.0], [0.0; 3], false, true, 150.0).unwrap();
        p.set_server_prop("maps", 8, spec, t).unwrap();
        index(&mut p);
        p.entries[0].state = State::Loading(t);
        p.live.push(0);
        let creates = || HOST.with_borrow(|h| h.calls.iter().filter(|&&c| c == n::CREATE_OBJECT).count());
        advance(&m, &mut p, t, v3([0.0; 3]), &[], &mut PrepareBudget::new(|| false),
            &mut |_, _| crate::own_models::SolidStatus::Ready);
        // Held: still loading (not refused, not waiting out a time-out), nothing made.
        assert!(matches!(p.entries[0].state, State::Loading(_)), "{:?}", p.entries[0].state);
        assert_eq!(creates(), 0);
        assert_eq!(p.pool_gate.held, 1);
        assert_eq!(p.pool_gate.seen, Some((1500, 1850)));
        // A later frame, long after the load time-out, with the pool drained: made.
        drop(records);
        let _records = TestRecords::at(600, 1850);
        let later = t + LOAD_FOR + Duration::from_secs(1);
        advance(&m, &mut p, later, v3([0.0; 3]), &[], &mut PrepareBudget::new(|| false),
            &mut |_, _| crate::own_models::SolidStatus::Ready);
        assert!(matches!(p.entries[0].state, State::Asked(_)), "{:?}", p.entries[0].state);
        assert_eq!(creates(), 1);
        assert_eq!(p.pool_gate.held, 1);
    }

    #[test]
    fn the_pool_line_comes_on_holds_and_crossings_at_most_every_two_seconds() {
        use native_harness::{HOST, MockHost, with_mock};
        let m = with_mock(MockHost::default());
        let lines = || HOST.with_borrow(|h| h.logs.iter().filter(|l| l.contains("map objects: pool used=")).count());
        let t = Instant::now();
        let mut gate = PoolGate::default();
        let counts = || (12, 3);
        let records = TestRecords::at(100, 1850);
        gate.read();
        gate.log(&m, t, counts);
        assert_eq!(lines(), 0, "quiet below half with nothing held");
        drop(records);
        let records = TestRecords::at(1000, 1850);
        gate.read();
        gate.log(&m, t, counts);
        assert_eq!(lines(), 1, "crossed half");
        assert!(HOST.with_borrow(|h| h.logs.iter().any(|l| l.contains("used=1000/1850 creates-held=0 (+0) live-objects=12 creates-in-flight=3"))));
        gate.held();
        gate.log(&m, t + Duration::from_secs(1), counts);
        assert_eq!(lines(), 1, "rate limited");
        gate.log(&m, t + POOL_LOG_EVERY, counts);
        assert_eq!(lines(), 2, "a hold since the last line");
        gate.log(&m, t + POOL_LOG_EVERY * 2, counts);
        assert_eq!(lines(), 2, "nothing new");
        drop(records);
        let _records = TestRecords::at(1400, 1850);
        gate.read();
        gate.log(&m, t + POOL_LOG_EVERY * 3, counts);
        assert_eq!(lines(), 3, "crossed three quarters");
    }

    #[test]
    fn a_cold_model_does_not_block_an_already_prepared_neighbour() {
        let m = native_harness::with_mock(native_harness::MockHost::default());
        let _tracker = TestTracker::at(2);
        let t = Instant::now();
        let mut p = Placer { release_mode: Some(true), ..Default::default() };
        for (id, x) in [(7u64, 20.0), (8, 30.0)] {
            let spec = Spec::new(id, [x, 0.0, 0.0], [0.0; 3], true, true, 150.0).unwrap();
            p.set_server_prop("maps", id, spec, t).unwrap();
        }
        index(&mut p);
        p.due.extend([0, 1]);
        advance(&m, &mut p, t, v3([0.0; 3]), &[], &mut PrepareBudget::new(|| false), &mut |_, spec| {
            if spec.model == 7 { crate::own_models::SolidStatus::Pending }
            else { crate::own_models::SolidStatus::Ready }
        });
        assert!(matches!(p.entries[0].state, State::Loading(_)));
        assert!(matches!(p.entries[1].state, State::Asked(_)));
    }

    #[test]
    fn what_the_game_took_out_of_reach_is_missed_as_soon_as_the_player_is_back() {
        use native_harness::{MockHost, with_mock};
        let m = with_mock(MockHost::default());
        let now = Instant::now();
        let mut p = Placer { release_mode: Some(true), ..Default::default() };
        for id in 1..=80u64 {
            let at = [(id % 10) as f64 * 12.0, (id / 10) as f64 * 12.0, 0.0];
            p.set_server_prop("maps", id, Spec::new(id, at, [0.0; 3], false, true, 150.0).unwrap(), now).unwrap();
        }
        index(&mut p);
        // Let go when the player left, gone from the game since; nothing told us.
        for (i, e) in p.entries.iter_mut().enumerate() {
            e.state = State::Released { guid: Guid { low: 0x7000 + i as u64, high: 7 }, leaving: Some(now), row_free: true };
        }
        p.live_dirty = true;
        look_with(&m, &mut p, now + LOOK_EVERY, &[], |_, _| crate::own_models::SolidStatus::Pending);
        let still = p.entries.iter().filter(|e| matches!(e.state, State::Released { .. })).count();
        assert_eq!(still, 0);
    }

    #[cfg(windows)]
    #[test]
    fn a_model_let_go_is_asked_for_again_at_once() {
        use native_harness::{MockHost, with_mock};
        let m = with_mock(MockHost { unloaded_models: [7].into_iter().collect(), ..Default::default() });
        let _tracker = TestTracker::at(2);
        let t = Instant::now();
        let mut p = Placer { release_mode: Some(true), ..Default::default() };
        p.set_server_prop("maps", 7, Spec::new(7, [20.0, 0.0, 0.0], [0.0; 3], true, true, 150.0).unwrap(), t).unwrap();
        index(&mut p);
        p.ranks.push(0);
        // Made and prepared a moment ago; the player went on and it was let go; now they are back.
        p.model_prep.insert((7, true), (t + WARM_FOR, true));
        let live = p.live.clone();
        maybe_unload_model(&m, &mut p, &live, 7, 0, t);
        let mut budget = PrepareBudget::new(|| false);
        budget.model_frame = true;
        advance(&m, &mut p, t, v3([0.0; 3]), &[], &mut budget, &mut |_, _| crate::own_models::SolidStatus::Ready);
        assert!(p.warm.contains_key(&7));
    }

    #[test]
    fn a_held_player_has_things_made_where_they_are_held_not_where_the_game_pulls_them() {
        use native_harness::{MockHost, with_mock};
        let m = with_mock(MockHost { player_pos: [535.0, 0.0, 0.0], ..Default::default() });
        let now = Instant::now();
        let mut p = Placer::default();
        p.set_server_prop("maps", 7, Spec::new(7, [10.0, 0.0, 0.0], [0.0; 3], true, true, 150.0).unwrap(), now).unwrap();
        index(&mut p);
        let ready = |_: &Mod, _: &Spec| crate::own_models::SolidStatus::Ready;
        look_with(&m, &mut p, now, &[], ready);
        assert!(matches!(p.entries[0].state, State::Away));
        p.held_at = Some([0.0; 3]);
        look_with(&m, &mut p, now + LOOK_EVERY, &[], ready);
        assert!(matches!(p.entries[0].state, State::Asked(_)));
        // Let go: around the player again.
        p.held_at = None;
        assert_eq!(around(&m, &p).map(|at| at.x), Some(535.0));
    }

    #[cfg(windows)]
    #[test]
    fn what_came_in_and_nobody_needs_any_more_does_not_hold_requests_up() {
        let m = native_harness::with_mock(native_harness::MockHost {
            unloaded_models: [7].into_iter().collect(), ..Default::default()
        });
        let _tracker = TestTracker::at(2);
        let t = Instant::now();
        let mut p = Placer { release_mode: Some(true), ..Default::default() };
        p.set_server_prop("maps", 7, Spec::new(7, [20.0, 0.0, 0.0], [0.0; 3], false, true, 150.0).unwrap(), t).unwrap();
        index(&mut p);
        p.ranks.push(0);
        // Asked for on a way the player has left; the game has them all by now.
        for key in 100..100 + COLD_MOST as u64 {
            assert!(admit_warm(&mut p.warm, key, WarmTicket::test(t + WARM_FOR)));
        }
        let mut frame = |p: &mut Placer, now| {
            let mut budget = PrepareBudget::new(|| false);
            budget.model_frame = true;
            advance(&m, p, now, v3([0.0; 3]), &[], &mut budget, &mut |_, _| crate::own_models::SolidStatus::Ready);
        };
        frame(&mut p, t);
        assert!(!p.warm.contains_key(&7), "just asked for: they are on their way");
        let polls = (COLD_MOST / WARM_POLLS) as u32;
        for n in 0..polls { frame(&mut p, t + WARM_POLL_EVERY + Duration::from_millis(33) * n); }
        assert!(p.warm.contains_key(&7), "{} still cold", p.warm.values().filter(|t| !t.arrived).count());
    }

    #[cfg(windows)]
    #[test]
    fn what_is_not_ready_yet_stays_due_with_the_ground_in_front() {
        let m = native_harness::with_mock(native_harness::MockHost::default());
        let _tracker = TestTracker::at(2);
        let t = Instant::now();
        let mut p = Placer { release_mode: Some(true), ..Default::default() };
        for (id, x) in [(7u64, 20.0), (8, 120.0)] {
            p.set_server_prop("maps", id, Spec::new(id, [x, 0.0, 0.0], [0.0; 3], true, true, 150.0).unwrap(), t).unwrap();
        }
        index(&mut p);
        p.ranks.extend([0, 1]);
        p.rank_ground = 1;
        p.due.extend([0, 1]);
        let mut place = |p: &mut Placer| {
            let mut budget = PrepareBudget::new(|| false);
            budget.reserve_first = true;
            advance(&m, p, t, v3([0.0; 3]), &[], &mut budget, &mut |_, _| crate::own_models::SolidStatus::Ready);
        };
        place(&mut p);
        assert_eq!(p.due, [0, 1], "neither waits for the next look");
        p.due.swap(0, 1);
        place(&mut p);
        assert_eq!(p.due, [0, 1], "the ground goes first again");
        p.model_prep.insert((7, true), (t + WARM_FOR, true));
        place(&mut p);
        assert!(matches!(p.entries[0].state, State::Asked(_)));
    }

    #[cfg(windows)]
    #[test]
    fn saturated_cold_window_can_place_a_ready_neighbour_on_an_idle_prep_frame() {
        let m = native_harness::with_mock(native_harness::MockHost {
            unloaded_models: [7].into_iter().collect(), ..Default::default()
        });
        let _tracker = TestTracker::at(2);
        let t = Instant::now();
        let mut p = Placer { release_mode: Some(true), ..Default::default() };
        for (id, x) in [(7u64, 20.0), (8, 30.0)] {
            let spec = Spec::new(id, [x, 0.0, 0.0], [0.0; 3], true, true, 150.0).unwrap();
            p.set_server_prop("maps", id, spec, t).unwrap();
        }
        index(&mut p);
        p.ranks.push(0); // only the cold model needs speculative probes
        p.due.extend([0, 1]);
        for key in 100..100 + WARM_MAX as u64 {
            assert!(admit_warm(&mut p.warm, key, WarmTicket::test(t + WARM_FOR)));
        }
        p.model_prep.insert((8, true), (t + WARM_FOR, true));
        let mut budget = PrepareBudget::new(|| false);
        budget.model_frame = true;
        budget.reserve_first = true;
        advance(&m, &mut p, t, v3([0.0; 3]), &[], &mut budget, &mut |_, spec| {
            assert_eq!(spec.model, 8);
            crate::own_models::SolidStatus::Ready
        });
        assert!(matches!(p.entries[0].state, State::Away));
        assert!(matches!(p.entries[1].state, State::Asked(_)));
        assert_eq!(p.streaming.current.prep.full, 1);
        assert_eq!(p.streaming.current.prep.yield_place, 1);
        assert_eq!(p.warm.len(), WARM_MAX);
    }

    #[test]
    fn one_acquisition_has_stage_costs_even_when_the_poll_is_late() {
        let t = Instant::now();
        let mut timing = StreamCounters::default();
        timing.rotate(t);
        timing.acquired(Some(50.0), 60.0, true);
        timing.current.stages.add(PlacementStage::Settle, Duration::from_micros(34));
        timing.rotate(t + Duration::from_secs(3));
        timing.current.stages.add(PlacementStage::Prepare, Duration::from_micros(60));
        timing.rotate(t + Duration::from_secs(6));
        let line = timing.stage_status();
        assert!(line.contains("acquired=1") && line.contains("settle=34/1/34"), "{line}");
    }

    #[test]
    fn dense_strip_reuses_rank_at_rest_and_rechecks_current_eligibility() {
        const COUNT: usize = 13_230;
        const LOOKS: u32 = 120;
        let mut p = Placer::default();
        for i in 0..COUNT {
            let model = (i % 3000 + 1) as u64;
            let spec = Spec::new(model, [(i / 63) as f64 * 7.0 - 735.0, (i % 63) as f64 * 7.0 - 217.0, 0.0],
                [0.0; 3], false, true, 195.0).unwrap();
            p.entries.push(Entry::new("strip".into(), Origin::MapFile { generation: 1 }, spec));
        }
        let me = v3([0.0; 3]);
        index(&mut p);
        let look = near(&p, me);
        let full_started = Instant::now();
        for _ in 0..LOOKS {
            p.rank_at = None;
            assert!(refresh_rank(&mut p, &look, me, None, 0.0));
            refill_due(&mut p, me, &[]);
            std::hint::black_box(&p.due);
        }
        let full = full_started.elapsed();
        let saved = p.due.clone();
        assert!(!saved.is_empty());
        let reuse_started = Instant::now();
        for _ in 0..LOOKS {
            assert!(!refresh_rank(&mut p, &look, me, None, 0.0));
            refill_due(&mut p, me, &[]);
            std::hint::black_box(&p.due);
        }
        let reuse = reuse_started.elapsed();
        assert_eq!(saved, p.due);
        let first = p.due[0];
        p.entries[first].state = State::Loading(Instant::now());
        refill_due(&mut p, me, &[]);
        assert!(!p.due.contains(&first));
        p.entries[first].reset_away();
        assert!(refresh_rank(&mut p, &look, me, Some([1.0, 0.0]), 0.0));
        assert!(refresh_rank(&mut p, &look, me, Some([-1.0, 0.0]), 0.0));
        assert!(refresh_rank(&mut p, &look, v3([3.0, 0.0, 0.0]), Some([-1.0, 0.0]), 0.0));
        index(&mut p);
        assert!(refresh_rank(&mut p, &look, me, None, 0.0));
        eprintln!("dense_strip: {COUNT} entries, {} nearby, {} wanted, {LOOKS} looks; rebuild={:.1} us/look cached={:.1} us/look",
            look.len(), saved.len(), full.as_secs_f64() * 1e6 / f64::from(LOOKS), reuse.as_secs_f64() * 1e6 / f64::from(LOOKS));
    }

    #[test]
    fn route_b_releases_only_after_a_complete_settle_and_keeps_the_guid() {
        use native_harness::{EntityInfo, HOST, MockHost, with_mock};
        let now = Instant::now();
        let guid = Guid { low: 0x1434_01, high: 7 };
        let model = 0x1434;
        let spec = Spec::new(model, [8.0, 0.0, 0.0], [0.0; 3], false, true, 150.0).unwrap();
        let mut host = MockHost::default();
        host.entities.insert((guid.low, guid.high), EntityInfo::owned(model, spec.pos));
        host.fail_natives.insert(n::FREEZE_ENTITY_POSITION);
        let m = with_mock(host);
        let mut p = Placer { release_mode: Some(true), ..Default::default() };
        p.set_server_prop("maps", 1, spec, now).unwrap();
        p.entries[0].state = State::Asked(Pending::new(now, 2.0, spec.pos));
        index(&mut p);
        take_found(&m, &mut p, &[0], 0, guid, false, now, None);
        assert!(matches!(p.entries[0].state, State::Shown { .. }));
        HOST.with_borrow_mut(|h| {
            assert!(!h.calls.contains(&n::SET_OBJECT_AS_NO_LONGER_NEEDED));
            h.fail_natives.clear();
        });
        flush_pending(&m, &mut p, now + Duration::from_secs(1));
        assert_eq!(p.entries[0].state, State::Released { guid, leaving: None, row_free: true });
        HOST.with_borrow(|h| {
            assert!(!h.entities[&(guid.low, guid.high)].belongs);
            let release = h.calls.iter().position(|&n| n == n::SET_OBJECT_AS_NO_LONGER_NEEDED).unwrap();
            assert!(h.calls[..release].contains(&n::FREEZE_ENTITY_POSITION));
        });
    }

    const KEPT: u64 = 0x1434;
    const OTHER: u64 = 0x2525;

    fn mock() -> Mod { native_harness::with_mock(native_harness::MockHost::default()) }

    /// Released objects of model [`KEPT`] at x = `released` (registered with the mock host, not
    /// ours), and entries of `waiting_model` waiting at x = `waiting`.
    fn evict_rig(released: &[f32], waiting: &[f32], waiting_model: u64) -> (Placer, Vec<usize>) {
        let mut p = Placer { release_mode: Some(true), ..Default::default() };
        let mut look = Vec::new();
        for (k, &x) in released.iter().chain(waiting).enumerate() {
            let model = if k < released.len() { KEPT } else { waiting_model };
            let spec = Spec::new(model, [f64::from(x), 0.0, 0.0], [0.0; 3], false, true, f64::from(RELEASED_REACH)).unwrap();
            let mut e = Entry::new("maps".into(), Origin::MapFile { generation: 1 }, spec);
            if k < released.len() {
                let guid = Guid { low: 0x5000 + k as u64, high: 7 };
                e.state = State::Released { guid, leaving: None, row_free: true };
                native_harness::HOST.with_borrow_mut(|h| {
                    let mut o = native_harness::EntityInfo::owned(model, [x, 0.0, 0.0]);
                    o.belongs = false;
                    h.entities.insert((guid.low, guid.high), o);
                });
            } else {
                p.due.push_back(k);
            }
            p.entries.push(e);
            look.push(k);
        }
        (p, look)
    }

    const ROOMY: Option<TrackerCount> = Some(TrackerCount { used: 0, size: 4000, free_empty: false });
    const ORIGIN: Vector3 = Vector3::new(0.0, 0.0, 0.0);

    fn evict_now(m: &Mod, p: &mut Placer, look: &[usize], now: Instant, sample: Option<TrackerCount>, records: Option<(u32, u32)>) -> usize {
        let cap = look.iter().filter(|&&i| matches!(p.entries[i].state, State::Released { .. })).count()
            + p.pending_deletes.len();
        evict_far_released(m, p, look, ORIGIN, Some([1.0, 0.0]), now, sample, records, cap, &[])
    }

    fn effects() -> Vec<u64> {
        native_harness::HOST.with_borrow(|h| h.calls.iter().copied().filter(|&c| matches!(c,
            n::CREATE_OBJECT | n::DELETE_OBJECT | n::SET_ENTITY_AS_MISSION_ENTITY
            | n::SET_ENTITY_COORDS_NO_OFFSET | n::SET_OBJECT_AS_NO_LONGER_NEEDED)).collect())
    }

    #[test]
    fn eviction_frees_the_farthest_released_with_hysteresis() {
        let picked = pick_evictions(vec![(0, 160.0, false), (1, 210.0, false), (2, 200.0, false), (3, 180.0, false)],
            vec![190.0, 100.0, 170.0], 10);
        // 210 for 100, 200 for 170; 180 is not 25 m farther than 190.
        assert_eq!(picked, vec![(1, 210.0), (2, 200.0)]);
        assert!(pick_evictions(vec![(0, 190.0, false)], vec![170.0], 10).is_empty(), "20 m is inside the margin");
        assert_eq!(pick_evictions(vec![(0, 195.0, false)], vec![170.0], 10), vec![(0, 195.0)]);
        // A tie (same 5 m band): the one behind the travel direction goes first.
        assert_eq!(pick_evictions(vec![(0, 201.0, false), (1, 200.5, true)], vec![10.0], 1), vec![(1, 200.5)]);
        assert_eq!(pick_evictions(vec![(0, 211.0, false), (1, 200.5, true)], vec![10.0], 1), vec![(0, 211.0)]);
        // Through the placer: the far one goes, the near-enough one stays.
        let m = mock();
        let (mut p, look) = evict_rig(&[210.0, -180.0], &[100.0, 170.0], OTHER);
        assert_eq!(evict_now(&m, &mut p, &look, Instant::now(), ROOMY, None), 1);
        assert_eq!(p.entries[0].state, State::Away);
        assert!(matches!(p.entries[1].state, State::Released { .. }));
        assert_eq!(p.pending_deletes.len(), 1);
        assert_eq!(p.pending_deletes[0].expected, Some([210.0, 0.0, 0.0]));
        assert_eq!(p.streaming.current.evicted, 1);
        assert_eq!(p.streaming.current.nearest_evicted, Some(210.0));
    }

    #[test]
    fn eviction_never_frees_anything_within_150_m() {
        assert!(pick_evictions(vec![(0, 149.0, false), (1, 150.0, false), (2, 120.0, true)], vec![0.0, 1.0, 2.0], 10).is_empty());
        let m = mock();
        for model in [OTHER, KEPT] {
            let (mut p, look) = evict_rig(&[149.0, 150.0, -120.0, 60.0], &[1.0, 2.0, 3.0, 4.0], model);
            assert_eq!(evict_now(&m, &mut p, &look, Instant::now(), ROOMY, None), 0);
            assert!(p.pending_deletes.is_empty());
            assert!(p.entries[..4].iter().all(|e| matches!(e.state, State::Released { .. })));
            assert_eq!(p.far_released, 0);
        }
        assert!(effects().is_empty());
    }

    #[test]
    fn eviction_keeps_to_its_budget_per_look_and_per_second() {
        let m = mock();
        let (mut p, look) = evict_rig(&[200.0; 600], &[10.0; 600], KEPT);
        let now = Instant::now();
        let mut total = 0;
        for k in 0..13 {
            let n = evict_now(&m, &mut p, &look, now + Duration::from_millis(10 * k), ROOMY, None);
            assert!(n <= EVICT_A_LOOK);
            total += n;
        }
        assert_eq!(total, EVICT_A_SECOND, "12 looks of 32 and one of 16");
        assert_eq!(evict_now(&m, &mut p, &look, now + Duration::from_millis(500), ROOMY, None), 0);
        assert_eq!(p.streaming.current.recycled as usize, EVICT_A_SECOND);
        assert_eq!(p.streaming.current.evicted, 0);
        assert!(p.pending_deletes.is_empty());
        assert_eq!(evict_now(&m, &mut p, &look, now + STREAM_SAMPLE, ROOMY, None), EVICT_A_LOOK, "a new second");
        // Deletes: at most REGRAB_IN_FLIGHT regrabs out at once.
        let (mut p, look) = evict_rig(&[200.0; 40], &[10.0; 40], OTHER);
        assert_eq!(evict_now(&m, &mut p, &look, now, ROOMY, None), REGRAB_IN_FLIGHT);
        assert_eq!(evict_now(&m, &mut p, &look, now + LOOK_EVERY, ROOMY, None), 0);
        // Only as many as are waiting beyond the room already coming back.
        let (mut p, look) = evict_rig(&[200.0; 40], &[10.0; 5], OTHER);
        assert_eq!(evict_now(&m, &mut p, &look, now, ROOMY, None), 5);
        assert_eq!(evict_now(&m, &mut p, &look, now + LOOK_EVERY, ROOMY, None), 0, "the five deletes are room on its way");
        assert_eq!(p.far_released, 35);
        // Only when the cap is full.
        let (mut p, look) = evict_rig(&[200.0; 4], &[10.0; 4], OTHER);
        assert_eq!(evict_far_released(&m, &mut p, &look, ORIGIN, None, now, ROOMY, None, 6, &[]), 2);
    }

    #[test]
    fn eviction_waits_for_tracker_rows_and_the_pool_gate() {
        let m = mock();
        let now = Instant::now();
        let full = TrackerCount { used: 300, size: 400, free_empty: false };
        for model in [OTHER, KEPT] {
            for (sample, records) in [
                (None, None),
                (Some(full), None),
                (Some(TrackerCount { used: 0, size: 400, free_empty: true }), None),
                (ROOMY, Some((1850, 1850))),
                (ROOMY, Some((1649, 1850))),
            ] {
                let (mut p, look) = evict_rig(&[200.0; 8], &[10.0; 8], model);
                assert_eq!(evict_now(&m, &mut p, &look, now, sample, records), 0, "{sample:?} {records:?}");
                assert!(p.pending_deletes.is_empty());
            }
        }
        assert!(effects().is_empty());
        // Three rows left: three regrabs; the next look waits for them.
        let (mut p, look) = evict_rig(&[200.0; 8], &[10.0; 8], OTHER);
        assert_eq!(evict_now(&m, &mut p, &look, now, Some(TrackerCount { used: 297, ..full }), None), 3);
        assert_eq!(evict_now(&m, &mut p, &look, now + LOOK_EVERY, Some(TrackerCount { used: 297, ..full }), None), 0);
        // Pool room for two more regrabs under nine tenths (1665 of 1850, margin 16).
        let (mut p, look) = evict_rig(&[200.0; 8], &[10.0; 8], OTHER);
        assert_eq!(evict_now(&m, &mut p, &look, now, ROOMY, Some((1647, 1850))), 2);
        // Script mode never evicts.
        let (mut p, look) = evict_rig(&[200.0; 8], &[10.0; 8], OTHER);
        p.release_mode = Some(false);
        assert_eq!(evict_now(&m, &mut p, &look, now, ROOMY, None), 0);
    }

    #[test]
    fn regrabs_may_use_the_pool_up_to_nine_tenths() {
        // 9/10 of 1850 = 1665: room while used + in flight + 16 stays under it, 16 in flight at most.
        assert_eq!(regrab_room(Some((1600, 1850)), 0), REGRAB_IN_FLIGHT);
        assert_eq!(regrab_room(Some((1600, 1850)), 15), 1);
        assert_eq!(regrab_room(Some((1600, 1850)), 16), 0);
        assert_eq!(regrab_room(Some((1640, 1850)), 0), 9);
        assert_eq!(regrab_room(Some((1640, 1850)), 9), 0);
        assert_eq!(regrab_room(Some((1649, 1850)), 0), 0);
        assert_eq!(regrab_room(Some((1850, 1850)), 0), 0);
        assert_eq!(regrab_room(None, 3), 13);
        // Creates keep the three-quarter line.
        assert_eq!(pool_room(Some((1424, 1850)), 0), 0);
        assert_eq!(regrab_room(Some((1424, 1850)), 0), REGRAB_IN_FLIGHT);
        // Live: the pool at 1,424/1,850 shut eviction; recycling goes on there now.
        let m = mock();
        let (mut p, look) = evict_rig(&[200.0; 4], &[10.0; 4], KEPT);
        assert_eq!(evict_now(&m, &mut p, &look, Instant::now(), ROOMY, Some((1424, 1850))), 4);
        assert_eq!(p.streaming.current.recycled, 4);
    }

    #[test]
    fn recycle_moves_a_same_model_object_and_releases_it_again() {
        use native_harness::HOST;
        let m = mock();
        let now = Instant::now();
        let (mut p, look) = evict_rig(&[200.0], &[10.0], KEPT);
        p.entries[0].solid_state = SolidState::Ready;
        let guid = p.entries[0].state.guid().unwrap();
        assert_eq!(evict_now(&m, &mut p, &look, now, ROOMY, None), 1);
        assert_eq!(p.entries[0].state, State::Away, "the old entry is wanted again");
        assert_eq!(p.entries[1].state, State::Released { guid, leaving: None, row_free: true });
        assert_eq!(p.entries[1].solid_state, SolidState::Ready);
        assert!(p.due.is_empty() && p.pending_deletes.is_empty());
        assert_eq!((p.streaming.current.recycled, p.streaming.current.evicted), (1, 0));
        assert_eq!(p.streaming.current.acquired, 1);
        HOST.with_borrow(|h| {
            let o = &h.entities[&(guid.low, guid.high)];
            assert!(o.exists && !o.belongs);
            assert_eq!(o.pos, [10.0, 0.0, 0.0]);
        });
        let calls = effects();
        assert!(!calls.contains(&n::CREATE_OBJECT) && !calls.contains(&n::DELETE_OBJECT), "{calls:?}");
        let at = |c| calls.iter().position(|&x| x == c).unwrap();
        assert!(at(n::SET_ENTITY_AS_MISSION_ENTITY) < at(n::SET_ENTITY_COORDS_NO_OFFSET));
        assert!(at(n::SET_ENTITY_COORDS_NO_OFFSET) < at(n::SET_OBJECT_AS_NO_LONGER_NEEDED));
        // The identity receipt follows the move: the next look's check matches at the new place.
        assert!(release_identity(&m, guid, KEPT, [10.0, 0.0, 0.0]) == Identity::Match);
        // A reused handle (another model now) is never moved: its entry is dropped.
        let (mut p, look) = evict_rig(&[200.0], &[10.0], KEPT);
        let guid = p.entries[0].state.guid().unwrap();
        HOST.with_borrow_mut(|h| {
            h.calls.clear();
            h.entities.get_mut(&(guid.low, guid.high)).unwrap().model = 0x9999;
        });
        assert_eq!(evict_now(&m, &mut p, &look, now, ROOMY, None), 0);
        assert_eq!((p.entries[0].state, p.entries[1].state), (State::Away, State::Away));
        assert_eq!(p.identity_rejects, 1);
        assert!(effects().is_empty());
    }

    #[test]
    fn eviction_deletes_only_when_no_waiting_entry_shares_the_model() {
        use native_harness::HOST;
        let m = mock();
        let (mut p, look) = evict_rig(&[200.0, 190.0], &[10.0, 20.0], KEPT);
        // The second released object is of a model nothing waits for.
        let lone = p.entries[1].state.guid().unwrap();
        p.entries[1].spec.model = OTHER;
        HOST.with_borrow_mut(|h| h.entities.get_mut(&(lone.low, lone.high)).unwrap().model = OTHER);
        assert_eq!(evict_now(&m, &mut p, &look, Instant::now(), ROOMY, None), 2);
        assert_eq!((p.streaming.current.recycled, p.streaming.current.evicted), (1, 1));
        assert_eq!(p.pending_deletes.len(), 1);
        assert_eq!(p.pending_deletes[0].guid, lone);
        assert!(matches!(p.entries[2].state, State::Released { .. }), "the nearest waiting one got the object");
        assert_eq!(p.entries[3].state, State::Away);
        assert!(!effects().contains(&n::DELETE_OBJECT) && !effects().contains(&n::CREATE_OBJECT), "the delete runs later, exactly");
    }

    #[test]
    fn moves_go_on_while_the_pool_holds_creates_and_the_cap_is_free() {
        let m = mock();
        let now = Instant::now();
        let shut = Some((1424, 1850));
        assert_eq!(pool_room(shut, 0), 0, "the creates' line is shut");
        // Cap far from full: before, nothing counted as held and nothing moved (live 12-21).
        let (mut p, look) = evict_rig(&[200.0; 4], &[10.0; 4], KEPT);
        assert_eq!(evict_far_released(&m, &mut p, &look, ORIGIN, None, now, ROOMY, shut, 4000, &[]), 4);
        assert_eq!((p.streaming.current.recycled, p.streaming.current.evicted), (4, 0));
        assert!(p.pending_deletes.is_empty() && p.due.is_empty());
        assert!(effects().iter().all(|&c| c != n::CREATE_OBJECT && c != n::DELETE_OBJECT));
        // No model match: deletes free records too, so they go while the pool holds creates.
        let (mut p, look) = evict_rig(&[200.0; 4], &[10.0; 4], OTHER);
        assert_eq!(evict_far_released(&m, &mut p, &look, ORIGIN, None, now, ROOMY, shut, 4000, &[]), 4);
        assert_eq!(p.streaming.current.evicted, 4);
        assert_eq!(p.streaming.current.recycle_miss[Miss::NoModelMatch as usize], 4);
        // Pool open and cap free: nothing is held, nothing moves.
        let (mut p, look) = evict_rig(&[200.0; 4], &[10.0; 4], KEPT);
        assert_eq!(evict_far_released(&m, &mut p, &look, ORIGIN, None, now, ROOMY, Some((1000, 1850)), 4000, &[]), 0);
    }

    #[test]
    fn moves_match_any_waiting_entry_not_only_the_front() {
        let m = mock();
        let mut waiting = vec![10.0; 40];
        waiting.extend([30.0, 40.0]);
        let (mut p, look) = evict_rig(&[200.0, 210.0], &waiting, OTHER);
        // Of all 42 waiting, only the last two share the far ones' model; one is loading.
        let (deep, loading) = (2 + 40, 2 + 41);
        p.entries[deep].spec.model = KEPT;
        p.entries[loading].spec.model = KEPT;
        p.entries[loading].state = State::Loading(Instant::now());
        p.due.retain(|&j| j != loading);
        assert_eq!(evict_now(&m, &mut p, &look, Instant::now(), ROOMY, None), 2);
        assert_eq!((p.streaming.current.recycled, p.streaming.current.evicted), (2, 0));
        assert!(matches!(p.entries[deep].state, State::Released { .. }));
        assert!(matches!(p.entries[loading].state, State::Released { .. }));
        assert!(!p.due.contains(&deep));
        // Farthest (210) to the nearest match (30).
        assert_eq!(p.entries[deep].state.guid(), Some(Guid { low: 0x5001, high: 7 }));
    }

    #[test]
    fn a_loading_entry_given_a_moved_object_lets_go_of_its_model() {
        let m = mock();
        let unloads = || native_harness::HOST.with_borrow(|h| h.calls.iter().filter(|&&c| c == n::SET_MODEL_AS_NO_LONGER_NEEDED).count());
        // The only entry asking for the model takes a moved object: its request is released.
        let (mut p, look) = evict_rig(&[200.0], &[10.0], KEPT);
        p.entries[1].state = State::Loading(Instant::now());
        p.due.clear();
        native_harness::HOST.with_borrow_mut(|h| h.calls.clear());
        assert_eq!(evict_now(&m, &mut p, &look, Instant::now(), ROOMY, None), 1);
        assert!(matches!(p.entries[1].state, State::Released { .. }));
        assert_eq!(unloads(), 1, "the loading entry's model request is let go");
        assert!(p.pending_unloads.is_empty());
        // Another entry of the model still loading: the request stays.
        let (mut p, mut look) = evict_rig(&[200.0], &[10.0], KEPT);
        p.entries[1].state = State::Loading(Instant::now());
        p.due.clear();
        // Not a move target itself (not frozen), only another asker of the model.
        let mut other = Entry::new("maps".into(), Origin::MapFile { generation: 1 }, p.entries[1].spec);
        other.spec.frozen = false;
        other.state = State::Loading(Instant::now());
        p.entries.push(other);
        look.push(2);
        native_harness::HOST.with_borrow_mut(|h| h.calls.clear());
        assert_eq!(evict_now(&m, &mut p, &look, Instant::now(), ROOMY, None), 1);
        assert!(matches!(p.entries[1].state, State::Released { .. }));
        assert!(matches!(p.entries[2].state, State::Loading(_)));
        assert_eq!(unloads(), 0, "still asked for by entry 2");
    }

    #[test]
    fn stale_released_entries_are_dropped_and_misses_counted() {
        use native_harness::HOST;
        let m = mock();
        let now = Instant::now();
        // Gone from the game already: its entry goes back to wanted, nothing is moved or deleted.
        let (mut p, look) = evict_rig(&[200.0], &[10.0], KEPT);
        let guid = p.entries[0].state.guid().unwrap();
        HOST.with_borrow_mut(|h| h.entities.get_mut(&(guid.low, guid.high)).unwrap().exists = false);
        assert_eq!(evict_now(&m, &mut p, &look, now, ROOMY, None), 0);
        assert_eq!((p.entries[0].state, p.entries[1].state), (State::Away, State::Away));
        assert_eq!(p.due.iter().copied().collect::<Vec<_>>(), vec![1], "still waiting");
        assert_eq!(p.streaming.current.recycle_miss[Miss::Gone as usize], 1);
        assert!(effects().is_empty());
        // Not nearer, and no waiting one of the model.
        let (mut p, look) = evict_rig(&[200.0], &[190.0], KEPT);
        assert_eq!(evict_now(&m, &mut p, &look, now, ROOMY, None), 0);
        assert_eq!(p.streaming.current.recycle_miss[Miss::NotNearer as usize], 1);
        let (mut p, look) = evict_rig(&[200.0], &[190.0], OTHER);
        assert_eq!(evict_now(&m, &mut p, &look, now, ROOMY, None), 0);
        assert_eq!(p.streaming.current.recycle_miss[Miss::NoModelMatch as usize], 1);
        // Stopped by the regrabs' pool ceiling: the far ones left, as many as are held.
        let (mut p, look) = evict_rig(&[200.0; 5], &[10.0; 3], KEPT);
        assert_eq!(evict_now(&m, &mut p, &look, now, ROOMY, Some((1850, 1850))), 0);
        assert_eq!(p.streaming.current.recycle_miss[Miss::Pool as usize], 3);
        assert_eq!(p.streaming.current.miss_status(), "no-model-match:0,not-nearer:0,budget:0,rows:0,pool:3,gone:0");
    }

    /// Re-releases moved objects whose release was refused, as the per-look check does.
    fn release_held(m: &Mod, p: &mut Placer) {
        for e in &mut p.entries {
            if let State::Released { guid, leaving, row_free: false } = e.state {
                release_row(m, guid);
                e.state = State::Released { guid, leaving, row_free: belongs(m, guid) == Some(false) };
            }
        }
    }

    #[test]
    fn moved_objects_not_released_stay_regrabs_in_flight_across_looks() {
        use native_harness::HOST;
        let m = mock();
        let now = Instant::now();
        HOST.with_borrow_mut(|h| { h.fail_natives.insert(n::SET_OBJECT_AS_NO_LONGER_NEEDED); });
        let (mut p, look) = evict_rig(&[200.0; 40], &[10.0; 40], KEPT);
        assert_eq!(evict_now(&m, &mut p, &look, now, ROOMY, None), REGRAB_IN_FLIGHT);
        let held = p.entries.iter().filter(|e| e.regrab_held).count();
        assert_eq!(held, REGRAB_IN_FLIGHT);
        assert!(p.entries.iter().filter(|e| e.regrab_held)
            .all(|e| matches!(e.state, State::Released { row_free: false, .. })));
        assert_eq!(p.streaming.current.recycle_miss[Miss::Pool as usize], 24, "stopped at the ceiling, 24 still held");
        // The next looks still count them while the release keeps failing.
        for k in 1..=3 {
            release_held(&m, &mut p);
            assert_eq!(evict_now(&m, &mut p, &look, now + LOOK_EVERY * k, ROOMY, None), 0, "look {k}");
        }
        assert_eq!(p.entries.iter().filter(|e| e.regrab_held).count(), REGRAB_IN_FLIGHT);
        // A held one that goes out of reach is deleted: still in flight until that's confirmed.
        let i = p.entries.iter().position(|e| e.regrab_held).unwrap();
        let guid = p.entries[i].state.guid().unwrap();
        push_pending_delete(&mut p.pending_deletes, entry_delete(&p.entries[i], guid, now));
        p.entries[i].reset_away();
        assert!(p.pending_deletes[0].holds_regrab);
        assert_eq!(evict_now(&m, &mut p, &look, now + LOOK_EVERY * 4, ROOMY, None), 0);
        // Released at last: confirmed, so the room comes back.
        HOST.with_borrow_mut(|h| { h.fail_natives.clear(); });
        release_held(&m, &mut p);
        p.pending_deletes.clear();
        assert_eq!(evict_now(&m, &mut p, &look, now + LOOK_EVERY * 5, ROOMY, None), 24, "every one still waiting");
        assert_eq!(p.entries.iter().filter(|e| e.regrab_held).count(), 0);
    }

    #[test]
    fn a_regrab_taken_with_an_unreadable_owner_stays_in_flight_across_looks() {
        use native_harness::HOST;
        let m = mock();
        let now = Instant::now();
        HOST.with_borrow_mut(|h| h.owner_unreadable_after_mission = true);
        let (mut p, look) = evict_rig(&[200.0; 40], &[10.0; 40], KEPT);
        // Each mission call takes the object but the read after it fails: nothing moves, and
        // every one counts from before the call, up to the ceiling.
        assert_eq!(evict_now(&m, &mut p, &look, now, ROOMY, None), 0);
        let marked = |p: &Placer| p.entries.iter().filter(|e| e.regrab_held).count();
        assert_eq!(marked(&p), REGRAB_IN_FLIGHT);
        assert!(p.entries.iter().filter(|e| e.regrab_held)
            .all(|e| matches!(e.state, State::Released { row_free: false, .. })), "maybe holding a row");
        assert!(HOST.with_borrow(|h| h.entities.values().filter(|e| e.belongs).count()) == REGRAB_IN_FLIGHT);
        // Later looks: still unreadable, so still counted; no further regrab.
        for k in 1..=3 {
            release_held(&m, &mut p);
            assert_eq!(evict_now(&m, &mut p, &look, now + LOOK_EVERY * k, ROOMY, None), 0, "look {k}");
            assert_eq!(marked(&p), REGRAB_IN_FLIGHT);
        }
        assert_eq!(HOST.with_borrow(|h| h.calls.iter().filter(|&&c| c == n::SET_ENTITY_AS_MISSION_ENTITY).count()), REGRAB_IN_FLIGHT);
        // Readable again: the per-look check releases them (confirmed), the marks go, moves resume.
        HOST.with_borrow_mut(|h| { h.owner_unreadable_after_mission = false; h.owner_unreadable.clear(); });
        release_held(&m, &mut p);
        assert_eq!(evict_now(&m, &mut p, &look, now + LOOK_EVERY * 4, ROOMY, None), EVICT_A_LOOK);
        assert_eq!(p.streaming.current.recycled as usize, EVICT_A_LOOK);
        assert_eq!(marked(&p), 0);
        // Proof the row wasn't taken (owner read says no after the call): no mark at all.
        let (mut p, look) = evict_rig(&[200.0], &[10.0], KEPT);
        HOST.with_borrow_mut(|h| { h.fail_natives.insert(n::SET_ENTITY_AS_MISSION_ENTITY); });
        assert_eq!(evict_now(&m, &mut p, &look, now, ROOMY, None), 0);
        assert!(!p.entries[0].regrab_held);
        assert_eq!(p.entries[0].state, State::Released { guid: Guid { low: 0x5000, high: 7 }, leaving: None, row_free: true });
    }

    #[test]
    fn a_resource_deferred_mid_load_gets_no_moved_object() {
        let m = mock();
        let now = Instant::now();
        let rig = || {
            let (mut p, look) = evict_rig(&[200.0], &[10.0], KEPT);
            p.entries[1].origin = Origin::ServerProp { id: 9 };
            p.entries[1].state = State::Loading(now);
            p.due.clear();
            (p, look)
        };
        let (mut p, look) = rig();
        let owners = ["maps".to_owned()];
        assert_eq!(evict_far_released(&m, &mut p, &look, ORIGIN, None, now, ROOMY, None, 1, &owners), 0);
        assert!(matches!(p.entries[0].state, State::Released { .. }));
        assert!(matches!(p.entries[1].state, State::Loading(_)));
        assert!(effects().is_empty());
        // The same in the due queue, out of reach, or not frozen: no move either.
        let (mut p, look) = rig();
        p.entries[1].state = State::Away;
        p.due.push_back(1);
        assert_eq!(evict_far_released(&m, &mut p, &look, ORIGIN, None, now, ROOMY, None, 1, &owners), 0);
        let (mut p, look) = rig();
        p.entries[1].spec.distance = 5.0;
        assert_eq!(evict_far_released(&m, &mut p, &look, ORIGIN, None, now, ROOMY, None, 1, &[]), 0);
        let (mut p, look) = rig();
        p.entries[1].spec.frozen = false;
        assert_eq!(evict_far_released(&m, &mut p, &look, ORIGIN, None, now, ROOMY, None, 1, &[]), 0);
        // Not deferred: it gets the object.
        let (mut p, look) = rig();
        assert_eq!(evict_far_released(&m, &mut p, &look, ORIGIN, None, now, ROOMY, None, 1, &[]), 1);
        assert!(matches!(p.entries[1].state, State::Released { .. }));
    }

    #[test]
    fn a_clear_or_unload_deletes_moved_objects_still_held() {
        use native_harness::{HOST, MockHost, with_mock};
        let m = with_mock(MockHost { delete_immediately: true, ..Default::default() });
        let now = Instant::now();
        HOST.with_borrow_mut(|h| { h.fail_natives.insert(n::SET_OBJECT_AS_NO_LONGER_NEEDED); });
        let (mut p, look) = evict_rig(&[200.0, 210.0], &[10.0], KEPT);
        assert_eq!(evict_now(&m, &mut p, &look, now, ROOMY, None), 1);
        let moved = p.entries[2].state.guid().unwrap();
        assert!(p.entries[2].regrab_held);
        let mut left = take_all_for_cleanup(&mut p, now);
        assert_eq!(left.deletes.len(), 2, "the moved one and the released one");
        let pd = left.deletes.iter_mut().find(|d| d.guid == moved).unwrap();
        assert!(pd.holds_regrab && pd.expected.is_some());
        assert!(step_delete(&m, pd, now), "ours already: deleted without a second regrab");
        HOST.with_borrow(|h| assert!(!h.entities[&(moved.low, moved.high)].exists));
    }

    #[test]
    fn an_evicted_entry_is_deleted_exactly_and_wanted_again() {
        use native_harness::{HOST, MockHost, with_mock};
        let m = with_mock(MockHost { delete_immediately: true, ..Default::default() });
        let _rows = TestTracker::at(50);
        let now = Instant::now();
        let (mut p, look) = evict_rig(&[180.0], &[100.0], OTHER);
        let guid = p.entries[0].state.guid().unwrap();
        assert_eq!(evict_now(&m, &mut p, &look, now, tracker_count(), None), 1);
        assert_eq!(p.entries[0].state, State::Away);
        // Back among the wanted: ranked and due again at the same spot, nearest first.
        assert!(refresh_rank(&mut p, &look, ORIGIN, None, 0.0));
        refill_due(&mut p, ORIGIN, &[]);
        assert_eq!(p.due.iter().copied().collect::<Vec<_>>(), vec![1, 0]);
        // Its object goes by the exact delete: regrabbed, then deleted and confirmed.
        flush_pending(&m, &mut p, now);
        assert!(p.pending_deletes.is_empty());
        HOST.with_borrow(|h| assert!(!h.entities[&(guid.low, guid.high)].exists));
        assert_eq!(effects(), [n::SET_ENTITY_AS_MISSION_ENTITY, n::DELETE_OBJECT]);
        // A recycled handle is not ours: the identity check refuses it, nothing is deleted.
        let (mut p, look) = evict_rig(&[180.0], &[100.0], OTHER);
        let guid = p.entries[0].state.guid().unwrap();
        HOST.with_borrow_mut(|h| {
            h.calls.clear();
            h.entities.get_mut(&(guid.low, guid.high)).unwrap().model = 0x9999;
        });
        assert_eq!(evict_now(&m, &mut p, &look, now, tracker_count(), None), 1);
        flush_pending(&m, &mut p, now);
        assert!(p.pending_deletes.is_empty());
        assert_eq!(p.identity_rejects, 1);
        assert!(effects().is_empty());
    }

    #[test]
    fn route_b_resident_cap_is_independent_of_the_row_floor() {
        let sample = TrackerCount { size: 400, used: 50, free_empty: false };
        assert_eq!(released_admission(Some(sample), 401, 10), 240);
        assert_eq!(released_admission(Some(sample), 3990, 8), 2);
        assert_eq!(released_admission(Some(sample), 4000, 0), 0);
        assert_eq!(released_admission(Some(TrackerCount { used: 299, ..sample }), 500, 1), 0);
        assert_eq!(released_admission(None, 0, 0), 0);
    }

    #[test]
    fn route_b_cell_leave_and_return_keep_one_receipt_until_near_cull() {
        use native_harness::{HOST, MockHost, with_mock};
        let _rows = TestTracker::at(50);
        let m = with_mock(MockHost::default());
        let now = Instant::now();
        let guid = Guid { low: 0x1434_02, high: 7 };
        let mut p = Placer { release_mode: Some(true), ..Default::default() };
        world_prop(&mut p, 1, [8.0, 0.0, 0.0], guid, 0x1434, now);
        index(&mut p);
        HOST.with_borrow_mut(|h| h.player_pos = [800.0, 0.0, 0.0]);
        look_with(&m, &mut p, now, &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert_eq!(p.entries[0].state, State::Released { guid, leaving: Some(now), row_free: true });
        assert!(p.pending_deletes.is_empty());
        assert!(in_play_model_keys(&p).contains(&0x1434), "leaving receipt still gates model fits");
        HOST.with_borrow_mut(|h| h.player_pos = [0.0; 3]);
        look_with(&m, &mut p, now + LOOK_EVERY, &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert_eq!(p.entries[0].state, State::Released { guid, leaving: None, row_free: true });
        HOST.with_borrow_mut(|h| {
            assert!(!h.calls.contains(&n::CREATE_OBJECT));
            h.entities.get_mut(&(guid.low, guid.high)).unwrap().exists = false;
        });
        look_with(&m, &mut p, now + LOOK_EVERY * 2, &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert_eq!(p.streaming.current.culled_near, 1);
        assert_eq!(p.streaming.current.nearest_cull, Some(8.0));
        assert!(matches!(p.entries[0].state, State::Loading(_) | State::Asked(_)));
    }

    #[test]
    fn route_b_exact_removal_obeys_floor_and_rejects_recycled_identity() {
        use native_harness::{HOST, MockHost, with_mock};
        let _rows = TestTracker::at(300);
        let m = with_mock(MockHost { delete_immediately: true, ..Default::default() });
        let now = Instant::now();
        let mut p = Placer::default();
        for i in 1..=3 {
            let g = Guid { low: 0x1434_10 + i, high: 7 };
            world_prop(&mut p, i, [i as f32, 0.0, 0.0], g, 0x1434, now);
            assert!(p.remove_server_prop(i, now));
        }
        assert!(in_play_model_keys(&p).contains(&0x1434), "exact cleanup receipts still gate model fits");
        assert!(!step_delete(&m, &mut p.pending_deletes[0], now), "reserve must be preserved");
        HOST.with_borrow_mut(|h| {
            assert!(!h.calls.contains(&n::SET_ENTITY_AS_MISSION_ENTITY));
            h.entities.get_mut(&(0x1434_12, 7)).unwrap().model = 0x9999;
            h.entities.get_mut(&(0x1434_13, 7)).unwrap().pos[0] += 1.1;
        });
        TEST_TRACKER.set(Some(TrackerCount { used: 299, size: 400, free_empty: false }));
        for pd in &mut p.pending_deletes { assert!(step_delete(&m, pd, now)); }
        assert!(!p.pending_deletes[0].identity_rejected);
        assert!(p.pending_deletes[1..].iter().all(|pd| pd.identity_rejected));
        HOST.with_borrow(|h| {
            let effects = h.calls.iter().copied().filter(|&n| matches!(n, n::SET_ENTITY_AS_MISSION_ENTITY | n::DELETE_OBJECT)).collect::<Vec<_>>();
            assert_eq!(effects, [n::SET_ENTITY_AS_MISSION_ENTITY, n::DELETE_OBJECT]);
        });
    }

    #[test]
    fn route_b_unload_waits_for_every_released_receipt_in_batches() {
        use native_harness::{HOST, MockHost, with_mock};
        let _rows = TestTracker::at(300);
        let m = with_mock(MockHost { delete_immediately: true, ..Default::default() });
        let now = Instant::now();
        let mut p = Placer::default();
        for i in 1..=21 {
            let g = Guid { low: 0x1434_100 + i, high: 7 };
            world_prop(&mut p, i, [i as f32, 0.0, 0.0], g, 0x1434, now);
        }
        assert!(!unload_placer(&m, &mut p, None, None, now));
        assert_eq!(p.pending_deletes.len(), 21);
        TEST_TRACKER.set(Some(TrackerCount { used: 10, size: 400, free_empty: false }));
        assert!(!poll_unload_placer(&mut p, now), "no more than eight regrabs per step");
        for _ in 0..32 {
            if poll_unload_placer(&mut p, now) { break; }
        }
        assert!(p.pending_deletes.is_empty());
        assert!(HOST.with_borrow(|h| h.entities.values().all(|e| !e.exists)));
    }

    #[test]
    fn delete_slice_yields_with_receipts_intact_and_resumes() {
        let now = Instant::now();
        let mut pending: Vec<_> = (1..=23).map(|low|
            PendingDelete::new(Guid { low, high: 90 }, 0x123, now)).collect();
        let mut cursor = 0;
        let mut polls = 0;
        assert_eq!(drain_delete_slice(&mut pending, &mut cursor, || {
            polls += 1;
            polls > 2
        }, |_| false), 0);
        assert_eq!(cursor, 2);
        assert_eq!(pending.len(), 23);
        let mut visited = Vec::new();
        assert_eq!(drain_delete_slice(&mut pending, &mut cursor, || false, |p| {
            visited.push(p.guid.low);
            false
        }), 0);
        assert_eq!(visited, (3..=10).collect::<Vec<_>>());
        while !pending.is_empty() {
            assert!(drain_delete_slice(&mut pending, &mut cursor, || false, |_| true) <= DELETE_A_FRAME as u32);
        }
    }

    #[test]
    fn acquisition_window_keeps_threshold_strict_and_expires() {
        let now = Instant::now();
        let mut c = StreamCounters::default();
        c.rotate(now);
        for d in [Some(180.0), Some(150.0), Some(149.0), None, Some(f32::NAN)] {
            c.acquired(d, 200.0, true);
        }
        c.current.retired = 2;
        c.rotate(now + STREAM_SAMPLE);
        assert_eq!(c.last.acquired, 5);
        assert_eq!(c.last.retired, 2);
        assert_eq!(c.last.nearest, Some(149.0));
        assert_eq!(c.last.under_150m, 1);
        assert_eq!(c.last.behind, 0, "149 of 200 m is about when it is due");
        for (d, of) in [(140.0, 200.0), (50.0, 500.0), (70.0, 80.0)] {
            c.acquired(Some(d), of, true);
        }
        c.acquired(Some(20.0), 160.0, false);
        c.rotate(now + STREAM_SAMPLE * 2);
        assert_eq!((c.last.behind, c.last.worst_behind), (2, Some((50.0, 500.0))));
        assert_eq!((c.last.acquired, c.last.under_150m, c.last.undrawn, c.last.nearest), (4, 3, 1, Some(50.0)));
        c.rotate(now + STREAM_SAMPLE * 4);
        assert_eq!(c.last.acquired, 0);
        assert_eq!(c.last.nearest, None);
    }

    #[test]
    fn pending_deletes_retain_until_confirmed_retry_and_verify_identity() {
        use native_harness::{EntityInfo, HOST, MockHost, with_mock};
        let g1 = Guid { low: 0x10_0001, high: 91 };
        let g_recycled = Guid { low: 0x10_0002, high: 91 };
        let g_stubborn = Guid { low: 0x10_0003, high: 91 };
        let model = 0xCAFE_0001;
        let now = Instant::now();

        let mut host = MockHost::default();
        for g in [g1, g_recycled, g_stubborn] {
            host.entities.insert((g.low, g.high), EntityInfo::owned(model, [1.0, 2.0, 3.0]));
        }
        host.fail_natives.insert(n::DELETE_OBJECT);
        let m = with_mock(host);

        let mut p = Placer::default();
        queue_delete(&mut p.pending_deletes, g1, model, now);
        // Attempt 1 fails (`DELETE_OBJECT` returns None): must be retained, not discarded.
        flush_pending(&m, &mut p, now);
        assert_eq!(p.pending_deletes.len(), 1);
        assert_eq!(p.pending_deletes[0].fail_attempts, 1);
        assert_eq!(p.pending_deletes[0].ask_attempts, 0);
        assert!(p.pending_deletes[0].last_ask.is_none());

        // Four rapid Failed retries do NOT exhaust in 1.5 s (fail_attempts has its own budget/backoff).
        for _ in 0..3 {
            let fail_t = p.pending_deletes[0].next_try;
            flush_pending(&m, &mut p, fail_t);
        }
        assert_eq!(p.pending_deletes.len(), 1);
        assert_eq!(p.pending_deletes[0].fail_attempts, 4);

        // Allow DELETE_OBJECT now; next retry succeeds (`Asked`),
        // but entity still exists (deferred teardown), so entry stays retained!
        HOST.with_borrow_mut(|h| {
            h.fail_natives.remove(&n::DELETE_OBJECT);
            h.calls.clear();
        });
        let t1 = p.pending_deletes[0].next_try;
        flush_pending(&m, &mut p, t1);
        assert_eq!(p.pending_deletes.len(), 1);
        assert_eq!(p.pending_deletes[0].ask_attempts, 1);
        assert_eq!(p.pending_deletes[0].last_ask, Some(t1));
        let deadline_after_ask = p.pending_deletes[0].next_try;

        // Transient existence-read failure (None) must NEVER pull `next_try` backwards.
        HOST.with_borrow_mut(|h| {
            h.fail_natives.insert(n::DOES_ENTITY_EXIST);
            h.calls.clear();
        });
        flush_pending(&m, &mut p, t1 + LOOK_EVERY);
        assert_eq!(p.pending_deletes[0].next_try, deadline_after_ask, "transient read None must not pull next_try backwards");
        HOST.with_borrow_mut(|h| {
            h.fail_natives.remove(&n::DOES_ENTITY_EXIST);
            h.calls.clear();
        });

        // Still alive past DeleteLedger::AGAIN_AFTER: the tick drain must retry DELETE_OBJECT.
        let t2 = t1 + world::DeleteLedger::AGAIN_AFTER;
        flush_pending(&m, &mut p, t2);
        assert_eq!(p.pending_deletes.len(), 1);
        assert_eq!(p.pending_deletes[0].ask_attempts, 2);
        assert!(HOST.with_borrow(|h| h.calls.contains(&n::DELETE_OBJECT)));

        // Engine confirms entity is gone -> removed cleanly from pending_deletes.
        HOST.with_borrow_mut(|h| {
            h.entities.get_mut(&(g1.low, g1.high)).unwrap().exists = false;
            h.calls.clear();
        });
        let t3 = t2 + LOOK_EVERY;
        flush_pending(&m, &mut p, t3);
        assert!(p.pending_deletes.is_empty());
        assert!(!HOST.with_borrow(|h| h.calls.contains(&n::DELETE_OBJECT)));

        // Identity check: recycled GUID with different model must NOT be deleted and drops cleanly.
        queue_delete(&mut p.pending_deletes, g_recycled, model, t3);
        HOST.with_borrow_mut(|h| {
            h.entities.get_mut(&(g_recycled.low, g_recycled.high)).unwrap().model = 0xBEEF_9999;
            h.calls.clear();
        });
        flush_pending(&m, &mut p, t3);
        assert!(p.pending_deletes.is_empty());
        assert!(!HOST.with_borrow(|h| h.calls.contains(&n::DELETE_OBJECT)), "recycled guid must never be deleted");

        // Stubborn entity past DELETE_MAX_ATTEMPTS logs once and stays alive until the engine confirms deletion.
        HOST.with_borrow_mut(|h| h.logs.clear());
        queue_delete(&mut p.pending_deletes, g_stubborn, model, t3);
        let mut cursor = t3;
        flush_pending(&m, &mut p, cursor);
        for _ in 0..=DELETE_MAX_ATTEMPTS {
            cursor += world::DeleteLedger::AGAIN_AFTER;
            flush_pending(&m, &mut p, cursor);
        }
        assert_eq!(p.pending_deletes.len(), 1, "unconfirmed delete must never be dropped");
        assert!(p.pending_deletes[0].logged_stuck);
        assert_eq!(HOST.with_borrow(|h| h.logs.iter().filter(|l| l.contains("still unconfirmed")).count()), 1);
        HOST.with_borrow_mut(|h| h.entities.get_mut(&(g_stubborn.low, g_stubborn.high)).unwrap().exists = false);
        flush_pending(&m, &mut p, cursor + LOOK_EVERY);
        assert!(p.pending_deletes.is_empty(), "retires once engine confirms deletion");
    }

    #[test]
    fn pending_unhides_and_unloads_retry_until_native_confirms_without_dropping() {
        use native_harness::{HOST, MockHost, with_mock};
        let now = Instant::now();
        let mut host = MockHost::default();
        host.fail_natives.insert(n::REMOVE_MODEL_HIDE);
        host.fail_natives.insert(n::SET_MODEL_AS_NO_LONGER_NEEDED);
        let m = with_mock(host);

        let mut p = Placer::default();
        let h = HideSpec::new(0x3333, [1.0, 2.0, 3.0], 2.0).unwrap();
        queue_unhide(&mut p.pending_unhides, h, now);
        queue_unload(&mut p.pending_unloads, 0x4444, now);

        // Attempt 1 fails: both retained.
        flush_pending(&m, &mut p, now);
        assert_eq!(p.pending_unhides.len(), 1);
        assert_eq!(p.pending_unhides[0].attempts, 1);
        assert_eq!(p.pending_unloads.len(), 1);
        assert_eq!(p.pending_unloads[0].attempts, 1);

        // Before backoff: not retried yet.
        HOST.with_borrow_mut(|h| h.calls.clear());
        flush_pending(&m, &mut p, now + Duration::from_millis(100));
        assert!(HOST.with_borrow(|h| h.calls.is_empty()));

        // After backoff with natives succeeding: both confirmed and drained.
        HOST.with_borrow_mut(|h| {
            h.fail_natives.remove(&n::REMOVE_MODEL_HIDE);
            h.fail_natives.remove(&n::SET_MODEL_AS_NO_LONGER_NEEDED);
        });
        flush_pending(&m, &mut p, now + CLEANUP_RETRY_AFTER);
        assert!(p.pending_unhides.is_empty());
        assert!(p.pending_unloads.is_empty());

        // Persistent failure past CLEANUP_MAX_ATTEMPTS logs once and stays alive until native recovers.
        HOST.with_borrow_mut(|h| {
            h.fail_natives.insert(n::REMOVE_MODEL_HIDE);
            h.logs.clear();
        });
        let start = now + Duration::from_secs(2);
        queue_unhide(&mut p.pending_unhides, h, start);
        let mut t = start;
        for _ in 0..=CLEANUP_MAX_ATTEMPTS {
            flush_pending(&m, &mut p, t);
            t = p.pending_unhides[0].next_try;
        }
        assert_eq!(p.pending_unhides.len(), 1, "unconfirmed unhide must stay alive");
        assert!(p.pending_unhides[0].logged_stuck);
        assert_eq!(HOST.with_borrow(|h| h.logs.iter().filter(|l| l.contains("still unconfirmed")).count()), 1);
        HOST.with_borrow_mut(|h| h.fail_natives.remove(&n::REMOVE_MODEL_HIDE));
        flush_pending(&m, &mut p, t);
        assert!(p.pending_unhides.is_empty());
    }

    #[test]
    fn pending_unhides_preserve_ownership_across_map_restarts() {
        use native_harness::{HOST, MockHost, with_mock};
        let now = Instant::now();
        let m = with_mock(MockHost::default());
        let h = HideSpec::new(0x3333, [5.0, 0.0, 0.0], 2.0).unwrap();

        // Map restart (gen 1 leaving with made=Some, gen 2 active with made=None) hands off H without unhiding.
        let mut p = Placer::default();
        p.hides.push(Hide { key: None, script_key: None, owner: "map1".into(), generation: 1, spec: h, made: Some(now) });
        p.hides.push(Hide { key: None, script_key: None, owner: "map1".into(), generation: 2, spec: h, made: None });
        p.leaving.push(("map1".into(), 1));
        HOST.with_borrow_mut(|h| h.calls.clear());
        look_with(&m, &mut p, now + Duration::from_millis(50), &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert_eq!(p.hides.len(), 1);
        assert_eq!(p.hides[0].generation, 2);
        assert!(p.hides[0].made.is_some());
        assert!(p.pending_unhides.is_empty());
        assert!(!HOST.with_borrow(|h| h.calls.contains(&n::REMOVE_MODEL_HIDE)), "gen 2 must keep live hide without flicker");

        // Stale PendingUnhide(H) is adopted by an active hide without calling REMOVE_MODEL_HIDE.
        p.hides[0].made = None;
        queue_unhide(&mut p.pending_unhides, h, now);
        HOST.with_borrow_mut(|h| h.calls.clear());
        flush_pending(&m, &mut p, now);
        assert!(p.pending_unhides.is_empty());
        assert!(p.hides[0].made.is_some());
        assert!(!HOST.with_borrow(|h| h.calls.contains(&n::REMOVE_MODEL_HIDE)));

        // Script hide: unhide("a") queues PendingUnhide -> hide("b", H) adopts made=Some -> unhide("b") still removes it.
        let mut ps = Placer::default();
        ps.set_script_hide("hq", IdRef::Text("a"), h, now).unwrap();
        look_with(&m, &mut ps, now, &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert!(ps.hides[0].made.is_some());
        assert!(ps.clear_script_hide("hq", IdRef::Text("a"), now));
        assert_eq!(ps.pending_unhides.len(), 1);
        ps.set_script_hide("hq", IdRef::Text("b"), h, now).unwrap();
        assert!(ps.pending_unhides.is_empty());
        assert!(ps.hides[0].made.is_some(), "re-hiding must adopt engine ownership so teardown cannot leak");
        assert!(ps.clear_script_hide("hq", IdRef::Text("b"), now));
        assert_eq!(ps.pending_unhides.len(), 1);
        HOST.with_borrow_mut(|h| h.calls.clear());
        flush_pending(&m, &mut ps, now);
        assert!(ps.pending_unhides.is_empty());
        assert!(HOST.with_borrow(|h| h.calls.contains(&n::REMOVE_MODEL_HIDE)));
    }

    #[test]
    fn script_prop_updates_in_place_and_model_or_solid_upgrade_retires_old() {
        let now = Instant::now();
        let mut p = Placer::default();
        let s1 = Spec::new(0x1111, [10.0, 20.0, 30.0], [0.0, 0.0, 0.0], true, true, 150.0).unwrap();
        p.set_script_prop("hq", IdRef::Text("gate"), s1, now).unwrap();
        index(&mut p);
        assert_eq!(p.entries.len(), 1);
        let guid = Guid { low: 42, high: 7 };
        p.entries[0].state = State::Shown { guid, frozen: Some(true), solid: Some(true) };
        p.entries[0].solid_state = SolidState::Ready;
        index(&mut p);

        // Identical values are a pure no-op: no dirty flags, no dirty grid rebuild.
        p.set_script_prop("hq", IdRef::Text("gate"), s1, now).unwrap();
        assert!(!p.entries[0].dirty.any());
        assert!(!p.pending_moves);
        assert!(!p.grid_dirty);
        assert!(!p.live_dirty);

        // Moving/rotating/toggling solid with the same model updates in place without retiring guid.
        let s2 = Spec::new(0x1111, [14.0, 20.0, 30.0], [0.0, 0.0, 90.0], false, true, 150.0).unwrap();
        p.set_script_prop("hq", IdRef::Text("gate"), s2, now).unwrap();
        assert_eq!(p.entries[0].state, State::Shown { guid, frozen: Some(true), solid: Some(true) });
        assert_eq!(p.entries[0].spec, s2);
        assert!(p.entries[0].dirty.coords && p.entries[0].dirty.rotation && p.entries[0].dirty.solid);
        assert!(!p.entries[0].dirty.frozen);
        assert!(p.pending_moves);
        assert!(p.pending_deletes.is_empty());
        assert!(!p.grid_dirty, "same 128 m cell keeps grid valid");
        assert!(!p.live_dirty);

        // Moving across a 128 m cell boundary marks grid dirty for look(), never live_dirty.
        let s3 = Spec::new(0x1111, [200.0, 20.0, 30.0], [0.0, 0.0, 90.0], true, true, 150.0).unwrap();
        p.set_script_prop("hq", IdRef::Text("gate"), s3, now).unwrap();
        assert!(p.grid_dirty);
        assert!(!p.live_dirty, "cell crossing must not force per-frame live/grid rebuild");

        // Changing only streaming distance updates grid_dirty without spurious dirty flags.
        p.entries[0].dirty.clear();
        p.pending_moves = false;
        p.grid_dirty = false;
        let s3b = Spec::new(0x1111, [200.0, 20.0, 30.0], [0.0, 0.0, 90.0], true, true, 250.0).unwrap();
        p.set_script_prop("hq", IdRef::Text("gate"), s3b, now).unwrap();
        assert!(p.grid_dirty);
        assert!(!p.entries[0].dirty.any());
        assert!(!p.pending_moves);

        // Changing model retires the old Guid cleanly and resets entry to Away.
        let s4 = Spec::new(0x2222, [200.0, 20.0, 30.0], [0.0, 0.0, 0.0], true, true, 250.0).unwrap();
        p.set_script_prop("hq", IdRef::Text("gate"), s4, now).unwrap();
        assert_eq!(p.entries[0].state, State::Away);
        assert!(!p.entries[0].dirty.any());
        assert!(p.live.is_empty());
        assert_eq!(p.pending_deletes.iter().map(|d| (d.guid, d.model)).collect::<Vec<_>>(), vec![(guid, 0x1111)]);

        // Non-solid spawn flipped to solid == true retires old guid so ask() installs collision.
        let mut p2 = Placer::default();
        let ghost = Spec::new(0x1111, [1.0, 2.0, 3.0], [0.0; 3], false, true, 150.0).unwrap();
        p2.set_script_prop("hq", IdRef::Text("wall"), ghost, now).unwrap();
        let g = Guid { low: 77, high: 0 };
        p2.entries[0].state = State::Shown { guid: g, frozen: Some(true), solid: Some(false) };
        p2.entries[0].solid_state = SolidState::NotRequested;
        p2.set_script_prop("hq", IdRef::Text("wall"), s1, now).unwrap();
        assert_eq!(p2.entries[0].state, State::Away);
        assert_eq!(p2.pending_deletes.iter().map(|d| d.guid).collect::<Vec<_>>(), vec![g]);

        // Lost stays Lost across same-model moves (never repeats an unmatched create),
        // and only resets on a model change.
        let mut p3 = Placer::default();
        p3.set_script_prop("hq", IdRef::Text("lost"), s1, now).unwrap();
        p3.entries[0].state = State::Lost;
        p3.set_script_prop("hq", IdRef::Text("lost"), s3, now).unwrap();
        assert_eq!(p3.entries[0].state, State::Lost);
        p3.set_script_prop("hq", IdRef::Text("lost"), s4, now).unwrap();
        assert_eq!(p3.entries[0].state, State::Away);
    }

    #[test]
    fn moving_asked_script_prop_preserves_original_spawn_pos_for_lookup_and_late_sweep() {
        let now = Instant::now();
        let mut p = Placer::default();
        let origin = [10.0, 20.0, 30.0];
        let s1 = Spec::new(0x1111, [10.0, 20.0, 30.0], [0.0; 3], true, true, 100.0).unwrap();
        p.set_script_prop("hq", IdRef::Number(1), s1, now).unwrap();
        p.entries[0].state = State::Asked(Pending::new(now, 3.0, origin));

        // Script moves the prop before CREATE_OBJECT finishes.
        let moved = Spec::new(0x1111, [50.0, 60.0, 30.0], [0.0, 0.0, 45.0], true, true, 100.0).unwrap();
        p.set_script_prop("hq", IdRef::Number(1), moved, now).unwrap();
        assert_eq!(p.entries[0].state, State::Asked(Pending::new(now, 3.0, origin)));
        assert_eq!(p.entries[0].spec, moved);

        // Clearing while Asked schedules late-object deletion at `origin` with original `since`.
        assert!(p.clear_script_prop("hq", IdRef::Number(1), now + Duration::from_secs(2)));
        assert!(p.entries.is_empty());
        assert_eq!(p.late.len(), 1);
        assert_eq!(p.late[0].0.pos, origin);
        assert_eq!(p.late[0].1, now);
        assert_eq!(p.pending_unloads.iter().map(|u| u.model).collect::<Vec<_>>(), vec![0x1111]);
    }

    #[test]
    fn script_props_and_hides_stay_isolated_from_map_files_world_place_world_hide_and_server_props() {
        let now = Instant::now();
        let mut p = Placer::default();
        let map_spec = Spec::new(0xaaaa, [0.0; 3], [0.0; 3], true, true, 100.0).unwrap();
        let map_hide = HideSpec::new(0xbbbb, [0.0; 3], 2.0).unwrap();
        let wh = HideSpec::new(0xcccc, [2.0, 0.0, 0.0], 0.15).unwrap();
        p.entries.push(Entry::new("hq".into(), Origin::MapFile { generation: 1 }, map_spec));
        p.hides.push(Hide { key: None, script_key: None, owner: "hq".into(), generation: 1, spec: map_hide, made: Some(now) });
        assert!(change_hide(&mut p, "hq", 7, Some(wh)));

        // Adding a client prop, world.place prop, server prop with same numeric id, and prop.hide.
        let s = Spec::new(0x1111, [5.0, 5.0, 5.0], [0.0; 3], true, true, 100.0).unwrap();
        let s2 = Spec::new(0x2222, [6.0, 5.0, 5.0], [0.0; 3], true, true, 100.0).unwrap();
        let h = HideSpec::new(0x2222, [5.0, 5.0, 5.0], 1.5).unwrap();
        p.set_script_prop("hq", IdRef::Number(1), s, now).unwrap();
        let _wp = p.place_scripted("hq", s).unwrap();
        p.set_server_prop("hq", 1, s, now).unwrap();
        p.set_server_prop("hq", 2, s2, now).unwrap();
        p.set_script_hide("hq", IdRef::Text("h"), h, now).unwrap();
        p.hides.last_mut().unwrap().made = Some(now);
        index(&mut p);

        // Removing client script prop #1 never touches server prop #1 or world.place and patches server_idx in place.
        assert!(p.clear_script_prop("hq", IdRef::Number(1), now));
        assert!(!p.server_dirty);
        assert_eq!(p.server_idx.len(), 2);
        assert_eq!(p.entries[p.server_idx[0]].server_id(), Some(1));
        assert_eq!(p.entries[p.server_idx[1]].server_id(), Some(2));

        // Re-add client script prop; map-file retire never touches client props, server props, or prop.hide.
        p.set_script_prop("hq", IdRef::Text("a"), s, now).unwrap();
        retire(&mut p, "hq");
        assert!(leaves(&p.leaving, "hq", 1));
        assert!(!leaves(&p.leaving, "hq", 0));

        // Changing an active script hide queues unhide of the old sphere; re-adding adopts it.
        let h2 = HideSpec::new(0x2222, [6.0, 5.0, 5.0], 2.0).unwrap();
        let rev_before = p.survivors_rev;
        p.set_script_hide("hq", IdRef::Text("h"), h2, now).unwrap();
        assert_eq!(p.pending_unhides.iter().map(|u| u.spec).collect::<Vec<_>>(), vec![h]);
        assert!(p.hides.last().unwrap().made.is_none());
        assert_ne!(p.survivors_rev, rev_before);
        p.set_script_hide("hq", IdRef::Text("h_again"), h, now).unwrap();
        assert!(p.pending_unhides.is_empty(), "re-adding a queued hide adopts ownership and cancels stale unhide");
        assert!(p.hides.last().unwrap().made.is_some());

        // Releasing script state clears only prop.set/prop.hide, keeping map-file, world.place, props.world_hide and server props intact.
        p.release_script("hq", now);
        assert_eq!(p.entries.iter().filter(|e| e.is_client_prop()).count(), 0);
        assert_eq!(p.entries.iter().filter(|e| e.is_map_file()).count(), 1);
        assert_eq!(p.entries.iter().filter(|e| e.script_id().is_some()).count(), 1);
        assert_eq!(p.entries.iter().filter(|e| e.is_server_prop()).count(), 2);
        assert_eq!(p.hides.len(), 2, "map hide and props.world_hide remain");
        assert!(p.hides.iter().all(|h| h.script_key.is_none()));

        // Per-resource script hide cap (64) enforced, updating existing id allowed.
        for i in 0..SCRIPT_HIDES_PER_RESOURCE as i64 {
            p.set_script_hide("r1", IdRef::Number(i), h, now).unwrap();
        }
        assert!(p.set_script_hide("r1", IdRef::Number(999), h, now).is_err());
        assert!(p.set_script_hide("r1", IdRef::Number(0), h2, now).is_ok());
        assert!(p.clear_script_hide("r1", IdRef::Number(0), now));
        assert!(p.set_script_hide("r1", IdRef::Number(999), h, now).is_ok());
    }

    #[test]
    fn script_props_enforce_per_resource_global_and_shared_hide_caps() {
        let now = Instant::now();
        let mut p = Placer::default();
        let s = Spec::new(0x1111, [1.0, 2.0, 3.0], [0.0; 3], true, true, 100.0).unwrap();
        let s2 = Spec::new(0x1111, [2.0, 2.0, 3.0], [0.0; 3], true, true, 100.0).unwrap();
        for owner in ["r0", "r1", "r2", "r3"] {
            for i in 0..CLIENT_PROP_PER_RESOURCE as i64 {
                p.set_script_prop(owner, IdRef::Number(i), s, now).unwrap();
            }
            assert!(p.set_script_prop(owner, IdRef::Number(9999), s, now).is_err());
            assert!(p.set_script_prop(owner, IdRef::Number(0), s2, now).is_ok());
        }
        // Global CLIENT_PROP_ALL (2048) reached; server props and world.place keep their own quotas.
        assert!(p.set_script_prop("r4", IdRef::Number(0), s, now).is_err());
        assert!(p.set_server_prop("r0", 1, s, now).is_ok());
        assert!(p.place_scripted("r0", s).is_ok());
        assert!(p.clear_script_prop("r0", IdRef::Number(0), now));
        assert!(p.set_script_prop("r4", IdRef::Number(0), s, now).is_ok());

        // Shared HIDES_MAX cap (1024) blocks prop.hide when map/world hides fill it.
        let mut full = Placer::default();
        let map_hide = HideSpec::new(0xbbbb, [0.0; 3], 1.0).unwrap();
        full.hides.reserve(HIDES_MAX);
        for _ in 0..HIDES_MAX {
            full.hides.push(Hide { key: None, script_key: None, owner: "m".into(), generation: 1, spec: map_hide, made: None });
        }
        assert!(full.set_script_hide("s", IdRef::Text("h"), map_hide, now).is_err());
        full.hides.pop();
        assert!(full.set_script_hide("s", IdRef::Text("h"), map_hide, now).is_ok());
    }

    #[test]
    fn clear_script_prop_updates_client_prop_idx_and_live_in_place_on_swap_remove() {
        let now = Instant::now();
        let mut p = Placer::default();
        let s = Spec::new(0x1111, [1.0, 2.0, 3.0], [0.0; 3], true, true, 100.0).unwrap();
        p.entries.push(Entry::new("map".into(), Origin::MapFile { generation: 1 }, s));
        p.set_script_prop("hq", IdRef::Text("first"), s, now).unwrap();
        p.set_script_prop("hq", IdRef::Text("second"), s, now).unwrap();
        let g1 = Guid { low: 1, high: 0 };
        let g2 = Guid { low: 2, high: 0 };
        p.entries[1].state = State::Shown { guid: g1, frozen: Some(true), solid: Some(true) };
        p.entries[2].state = State::Shown { guid: g2, frozen: Some(true), solid: Some(true) };
        index(&mut p);

        assert!(p.clear_script_prop("hq", IdRef::Text("first"), now));
        assert!(!p.client_prop_dirty, "single clear must not trigger full rescan");
        assert!(!p.live_dirty, "single clear must keep live indices consistent in place");
        assert_eq!(p.client_prop_idx, vec![1]);
        assert_eq!(p.live, vec![1]);
        assert_eq!(p.entries[1].client_key().map(|k| IdRef::Text("second").is(k)), Some(true));
        assert_eq!(p.pending_deletes.iter().map(|d| d.guid).collect::<Vec<_>>(), vec![g1]);

        assert!(p.clear_script_prop("hq", IdRef::Text("second"), now));
        assert!(p.client_prop_idx.is_empty());
        assert!(p.live.is_empty());
        assert_eq!(p.pending_deletes.iter().map(|d| d.guid).collect::<Vec<_>>(), vec![g1, g2]);
    }

    #[test]
    fn wait_state_resets_only_when_moved_beyond_find_within() {
        let now = Instant::now();
        let mut p = Placer::default();
        let s1 = Spec::new(0x1111, [10.0, 20.0, 30.0], [0.0; 3], true, true, 100.0).unwrap();
        p.set_script_prop("hq", IdRef::Text("a"), s1, now).unwrap();
        let until = now + RETRY_AFTER;
        p.entries[0].state = State::Wait(until);

        // Micro-nudge within FIND_WITHIN (2.0 m) cannot bypass RETRY_AFTER.
        let nudge = Spec::new(0x1111, [10.5, 20.0, 30.0], [0.0; 3], true, true, 100.0).unwrap();
        p.set_script_prop("hq", IdRef::Text("a"), nudge, now).unwrap();
        assert_eq!(p.entries[0].state, State::Wait(until));

        // Moving strictly past FIND_WITHIN resets Wait to Away so the new spot can spawn.
        let far = Spec::new(0x1111, [15.0, 20.0, 30.0], [0.0; 3], true, true, 100.0).unwrap();
        p.set_script_prop("hq", IdRef::Text("a"), far, now).unwrap();
        assert_eq!(p.entries[0].state, State::Away);
    }

    #[test]
    fn in_place_script_moves_keep_only_failed_components_dirty_and_settle_moved_asked_prop() {
        use native_harness::{EntityInfo, HOST, MockHost, with_mock};
        let guid = Guid { low: 0x20_0009, high: 93 };
        let model = 0x5556;
        let now = Instant::now();

        let mut host = MockHost::default();
        host.entities.insert((guid.low, guid.high), EntityInfo::owned(model, [5.0, 0.0, 0.0]));
        host.fail_natives.insert(n::SET_ENTITY_ROTATION);
        host.fail_natives.insert(n::SET_ENTITY_COLLISION);
        let m = with_mock(host);

        let mut p = Placer::default();
        let s1 = Spec::new(model, [5.0, 0.0, 0.0], [0.0, 0.0, 0.0], true, true, 150.0).unwrap();
        p.set_script_prop("hq", IdRef::Text("gate"), s1, now).unwrap();
        p.entries[0].state = State::Shown { guid, frozen: Some(true), solid: Some(true) };
        p.entries[0].solid_state = SolidState::Ready;
        index(&mut p);

        let s2 = Spec::new(model, [8.0, 0.0, 0.0], [0.0, 0.0, 90.0], false, false, 150.0).unwrap();
        p.set_script_prop("hq", IdRef::Text("gate"), s2, now).unwrap();
        flush_pending(&m, &mut p, now);
        assert!(!p.entries[0].dirty.coords && !p.entries[0].dirty.frozen);
        assert!(p.entries[0].dirty.rotation && p.entries[0].dirty.solid);
        assert_eq!(p.entries[0].state, State::Shown { guid, frozen: Some(false), solid: Some(true) });

        HOST.with_borrow_mut(|h| {
            h.fail_natives.remove(&n::SET_ENTITY_ROTATION);
            h.fail_natives.remove(&n::SET_ENTITY_COLLISION);
            h.calls.clear();
        });
        flush_pending(&m, &mut p, now + MOVE_RETRY_BASE);
        assert!(!p.entries[0].dirty.any());
        assert!(!p.pending_moves);
        assert_eq!(p.entries[0].state, State::Shown { guid, frozen: Some(false), solid: Some(false) });

        // Asked script prop moved before engine spawn matches at original `Pending.pos`,
        // then immediately settles at the latest moved `spec.pos`.
        let g_asked = Guid { low: 0x20_0010, high: 94 };
        let origin = [5.0, 0.0, 0.0];
        let moved = [18.0, 0.0, 0.0];
        HOST.with_borrow_mut(|h| {
            h.entities.clear();
            h.entities.insert((g_asked.low, g_asked.high), EntityInfo::owned(model, origin));
            h.closest = Some((g_asked.low, g_asked.high));
            h.calls.clear();
        });
        let mut p_asked = Placer::default();
        p_asked.set_script_prop("hq", IdRef::Text("slider"), s1, now).unwrap();
        p_asked.entries[0].state = State::Asked(Pending::new(now, 2.0, origin));
        index(&mut p_asked);
        let s_moved = Spec::new(model, [18.0, 0.0, 0.0], [0.0, 0.0, 45.0], true, true, 150.0).unwrap();
        p_asked.set_script_prop("hq", IdRef::Text("slider"), s_moved, now).unwrap();
        look_with(&m, &mut p_asked, now + LOOK_EVERY, &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert_eq!(p_asked.entries[0].state, State::Shown { guid: g_asked, frozen: Some(true), solid: Some(true) });
        assert!(HOST.with_borrow(|h| h.calls.contains(&n::SET_ENTITY_COORDS_NO_OFFSET)));
        assert_eq!(HOST.with_borrow(|h| h.entities[&(g_asked.low, g_asked.high)].pos), moved);
    }

    #[test]
    fn released_script_prop_moves_rotates_and_unfreezes_in_place() {
        use native_harness::{EntityInfo, HOST, MockHost, with_mock};
        let guid = Guid { low: 0x20_0011, high: 95 };
        let model = 0x5557;
        let now = Instant::now();

        let mut host = MockHost::default();
        let mut ent = EntityInfo::owned(model, [5.0, 0.0, 0.0]);
        ent.belongs = false;
        host.entities.insert((guid.low, guid.high), ent);
        host.fail_natives.insert(n::SET_ENTITY_ROTATION);
        let m = with_mock(host);
        TEST_TRACKER.set(Some(TrackerCount { used: 10, size: 1024, free_empty: false }));

        let mut p = Placer { release_mode: Some(true), ..Default::default() };
        let s1 = Spec::new(model, [5.0, 0.0, 0.0], [0.0, 0.0, 0.0], true, true, 250.0).unwrap();
        p.set_script_prop("hq", IdRef::Text("door"), s1, now).unwrap();
        assert_eq!(p.entries[0].spec.distance, RELEASED_REACH, "release mode clamps distance");
        p.entries[0].state = State::Released { guid, leaving: None, row_free: true };
        p.entries[0].solid_state = SolidState::Ready;
        index(&mut p);

        // Repeated call with unclamped 250 m is still a pure no-op in release mode.
        p.set_script_prop("hq", IdRef::Text("door"), s1, now).unwrap();
        assert!(!p.entries[0].dirty.any());
        assert!(!p.pending_moves);

        // Move and rotate in place while State::Released; rotation fails first, coords succeed
        // and advance `released_pos` so the retry's identity check matches the moved object.
        let s2 = Spec::new(model, [9.0, 0.0, 0.0], [0.0, 0.0, 90.0], true, true, 150.0).unwrap();
        p.set_script_prop("hq", IdRef::Text("door"), s2, now).unwrap();
        assert_eq!(p.entries[0].released_pos, Some([5.0, 0.0, 0.0]));
        flush_pending(&m, &mut p, now);
        assert_eq!(HOST.with_borrow(|h| h.entities[&(guid.low, guid.high)].pos), [9.0, 0.0, 0.0]);
        assert_eq!(p.entries[0].released_pos, Some([9.0, 0.0, 0.0]));
        assert!(!p.entries[0].dirty.coords && p.entries[0].dirty.rotation);
        assert!(matches!(p.entries[0].state, State::Released { .. }));

        HOST.with_borrow_mut(|h| h.fail_natives.remove(&n::SET_ENTITY_ROTATION));
        flush_pending(&m, &mut p, now + MOVE_RETRY_BASE);
        assert!(!p.entries[0].dirty.any());
        assert_eq!(p.entries[0].released_pos, None);
        assert!(!p.pending_moves);
        assert!(matches!(p.entries[0].state, State::Released { .. }));

        // Unfreezing a released prop re-acquires mission ownership, preserves confirmed `solid`,
        // and transitions to State::Shown without leaking a `regrab_held` slot.
        let s3 = Spec::new(model, [10.0, 0.0, 0.0], [0.0, 0.0, 90.0], true, false, 150.0).unwrap();
        p.set_script_prop("hq", IdRef::Text("door"), s3, now).unwrap();
        flush_pending(&m, &mut p, now + MOVE_RETRY_BASE * 2);
        assert_eq!(
            p.entries[0].state,
            State::Shown { guid, frozen: Some(false), solid: Some(true) }
        );
        assert!(!p.entries[0].regrab_held);
        assert!(HOST.with_borrow(|h| h.entities[&(guid.low, guid.high)].belongs));
        assert_eq!(HOST.with_borrow(|h| h.entities[&(guid.low, guid.high)].pos), [10.0, 0.0, 0.0]);

        // Uncertain owner read after `apply_mission` during unfreeze marks `row_free = false`
        // so reverting back to frozen still lets look_inner release the script-entity row.
        let g_unc = Guid { low: 0x20_0013, high: 97 };
        let s_unc = Spec::new(model, [15.0, 0.0, 0.0], [0.0; 3], true, true, 150.0).unwrap();
        HOST.with_borrow_mut(|h| {
            let mut e = EntityInfo::owned(model, s_unc.pos);
            e.belongs = false;
            h.entities.insert((g_unc.low, g_unc.high), e);
            h.owner_unreadable_after_mission = true;
        });
        p.set_script_prop("hq", IdRef::Text("unc"), s_unc, now).unwrap();
        p.entries[1].state = State::Released { guid: g_unc, leaving: None, row_free: true };
        index(&mut p);
        let s_unc_unfreeze = Spec::new(model, [15.0, 0.0, 0.0], [0.0; 3], true, false, 150.0).unwrap();
        p.set_script_prop("hq", IdRef::Text("unc"), s_unc_unfreeze, now).unwrap();
        flush_pending(&m, &mut p, now + MOVE_RETRY_BASE * 3);
        assert_eq!(p.entries[1].state, State::Released { guid: g_unc, leaving: None, row_free: false });
        assert!(p.entries[1].regrab_held);
        HOST.with_borrow_mut(|h| {
            h.owner_unreadable_after_mission = false;
            h.owner_unreadable.clear();
        });
        assert!(p.clear_script_prop("hq", IdRef::Text("unc"), now));
        assert!(p.pending_deletes.iter().any(|d| d.guid == g_unc && d.holds_regrab));

        // Clearing a released prop with a pending move queues delete at its prior confirmed `released_pos`.
        let g2 = Guid { low: 0x20_0012, high: 96 };
        let s_rel = Spec::new(model, [20.0, 0.0, 0.0], [0.0; 3], false, true, 150.0).unwrap();
        p.set_script_prop("hq", IdRef::Text("ghost"), s_rel, now).unwrap();
        p.entries[1].state = State::Released { guid: g2, leaving: None, row_free: true };
        p.entries[1].solid_state = SolidState::NotRequested;
        let s_rel_moved = Spec::new(model, [24.0, 0.0, 0.0], [0.0; 3], false, true, 150.0).unwrap();
        p.set_script_prop("hq", IdRef::Text("ghost"), s_rel_moved, now).unwrap();
        assert_eq!(p.entries[1].released_pos, Some([20.0, 0.0, 0.0]));
        // Upgrading non-solid Released prop to solid == true retires old guid with expected = prior confirmed pos.
        let s_rel_solid = Spec::new(model, [24.0, 0.0, 0.0], [0.0; 3], true, true, 150.0).unwrap();
        p.set_script_prop("hq", IdRef::Text("ghost"), s_rel_solid, now).unwrap();
        assert_eq!(p.entries[1].state, State::Away);
        let pd = p.pending_deletes.iter().find(|d| d.guid == g2).expect("queued delete");
        assert_eq!(pd.expected, Some([20.0, 0.0, 0.0]));

        // Clearing the last client prop clears stale model_keys / due / ranks immediately.
        p.due.push_back(0);
        p.ranks.push(0);
        p.clear_all_script_props("hq", now);
        assert!(p.entries.is_empty());
        assert!(p.model_keys.is_empty());
        assert!(p.due.is_empty());
        assert!(p.ranks.is_empty());

        TEST_TRACKER.set(None);
    }

    #[cfg(windows)]
    #[test]
    fn a_collision_only_model_is_hidden_and_stays_solid_and_frozen() {
        use native_harness::{EntityInfo, HOST, MockHost, with_mock};
        let guid = Guid { low: 0x20_0002, high: 93 };
        let (hidden, shown) = (0x5A5A_0000_0000_1234u64, 0x5A5A_0000_0000_5678u64);
        crate::own_models::mark_draws_nothing(hidden);
        let mut host = MockHost::default();
        host.entities.insert((guid.low, guid.high), EntityInfo::owned(hidden, [5.0, 0.0, 0.0]));
        let m = with_mock(host);
        let visible_calls = || HOST.with_borrow(|h| h.calls.iter().filter(|&&c| c == n::SET_ENTITY_VISIBLE).count());
        let s = Spec::new(hidden, [5.0, 0.0, 0.0], [0.0; 3], true, true, 150.0).unwrap();
        let (frozen, solid, dirty) = settle(&m, guid, &s);
        assert_eq!((frozen, solid, dirty.any()), (Some(true), Some(true), false));
        assert_eq!(visible_calls(), 1);
        HOST.with_borrow_mut(|h| h.calls.clear());
        let s = Spec::new(shown, [5.0, 0.0, 0.0], [0.0; 3], true, true, 150.0).unwrap();
        settle(&m, guid, &s);
        assert_eq!(visible_calls(), 0, "an ordinary model is left visible");
    }

    #[test]
    fn settle_failures_keep_only_failed_components_dirty_and_retry_safely() {
        use native_harness::{EntityInfo, HOST, MockHost, with_mock};
        let guid = Guid { low: 0x20_0001, high: 92 };
        let model = 0x5555;
        let now = Instant::now();

        let mut host = MockHost::default();
        host.entities.insert((guid.low, guid.high), EntityInfo::owned(model, [5.0, 0.0, 0.0]));
        // Mission, coords, frozen succeed; rotation + collision transiently fail.
        host.fail_natives.insert(n::SET_ENTITY_ROTATION);
        host.fail_natives.insert(n::SET_ENTITY_COLLISION);
        let m = with_mock(host);

        let mut p = Placer::default();
        let s1 = Spec::new(model, [5.0, 0.0, 0.0], [0.0, 0.0, 90.0], true, true, 150.0).unwrap();
        p.set_server_prop("hq", 1, s1, now).unwrap();
        let (frozen, solid, dirty) = settle(&m, guid, &s1);
        assert_eq!(frozen, Some(true));
        assert_eq!(solid, None);
        assert!(dirty.rotation && dirty.solid);
        assert!(!dirty.mission && !dirty.coords && !dirty.frozen);
        p.entries[0].state = State::Shown { guid, frozen, solid };
        p.entries[0].dirty = dirty;
        p.entries[0].dirty_failures = 1;
        p.entries[0].dirty_retry_at = Some(now + MOVE_RETRY_BASE);
        p.pending_moves = true;
        index(&mut p);

        // Before backoff elapses: no native calls hammered at all.
        HOST.with_borrow_mut(|h| h.calls.clear());
        flush_pending(&m, &mut p, now + Duration::from_millis(50));
        assert!(HOST.with_borrow(|h| h.calls.is_empty()));
        assert!(p.pending_moves);

        // After backoff with natives recovered: ONLY rotation and collision are retried.
        HOST.with_borrow_mut(|h| {
            h.fail_natives.remove(&n::SET_ENTITY_ROTATION);
            h.fail_natives.remove(&n::SET_ENTITY_COLLISION);
            h.calls.clear();
        });
        flush_pending(&m, &mut p, now + MOVE_RETRY_BASE);
        assert!(!p.entries[0].dirty.any());
        assert!(!p.pending_moves);
        assert_eq!(p.entries[0].state, State::Shown { guid, frozen: Some(true), solid: Some(true) });
        HOST.with_borrow(|h| {
            assert!(h.calls.contains(&n::SET_ENTITY_ROTATION));
            assert!(h.calls.contains(&n::SET_ENTITY_COLLISION));
            assert!(!h.calls.contains(&n::SET_ENTITY_COORDS_NO_OFFSET), "succeeded coords must not be re-sent");
            assert!(!h.calls.contains(&n::FREEZE_ENTITY_POSITION), "succeeded frozen must not be re-sent");
        });

        // Recycled GUID during retry transitions to Away without mutating the foreign entity.
        p.entries[0].dirty.coords = true;
        p.entries[0].dirty_retry_at = None;
        p.pending_moves = true;
        HOST.with_borrow_mut(|h| {
            h.entities.get_mut(&(guid.low, guid.high)).unwrap().model = 0xDEAD;
            h.calls.clear();
        });
        flush_pending(&m, &mut p, now + Duration::from_secs(1));
        assert_eq!(p.entries[0].state, State::Away);
        assert!(!p.entries[0].dirty.any());
        assert!(!HOST.with_borrow(|h| h.calls.contains(&n::SET_ENTITY_COORDS_NO_OFFSET)));

        // Permanently refused settle native stops retrying after MOVE_MAX_ATTEMPTS without falsifying state.
        let mut p_cap = Placer::default();
        p_cap.set_server_prop("hq", 2, s1, now).unwrap();
        p_cap.entries[0].state = State::Shown { guid, frozen: None, solid: Some(true) };
        p_cap.entries[0].dirty.frozen = true;
        p_cap.pending_moves = true;
        index(&mut p_cap);
        HOST.with_borrow_mut(|h| {
            h.entities.get_mut(&(guid.low, guid.high)).unwrap().model = model;
            h.fail_natives.clear();
            h.fail_natives.insert(n::FREEZE_ENTITY_POSITION);
        });
        let mut t = now;
        for _ in 0..MOVE_MAX_ATTEMPTS {
            flush_pending(&m, &mut p_cap, t);
            t += MOVE_RETRY_MAX;
        }
        assert!(!p_cap.pending_moves, "retries must be bounded after MOVE_MAX_ATTEMPTS");
        assert!(p_cap.entries[0].dirty.frozen, "unconfirmed component stays dirty");
        assert_eq!(p_cap.entries[0].state, State::Shown { guid, frozen: None, solid: Some(true) });
    }

    #[test]
    fn solid_readiness_requires_confirmed_receipt_retries_pending_and_exposes_refused() {
        use native_harness::{HOST, MockHost, with_mock};
        let now = Instant::now();
        let m = with_mock(MockHost::default());

        let mut p = Placer::default();
        let solid_spec = Spec::new(0x7777, [5.0, 0.0, 0.0], [0.0; 3], true, true, 150.0).unwrap();
        p.set_server_prop("roadblocks", 1, solid_spec, now).unwrap();
        index(&mut p);

        // Look 1: collision installation reports Pending -> must NOT call CREATE_OBJECT; stays Loading + SolidState::Pending.
        look_with(&m, &mut p, now, &[], |_, _| crate::own_models::SolidStatus::Pending);
        assert!(matches!(p.entries[0].state, State::Loading(_)));
        assert_eq!(p.entries[0].solid_state, SolidState::Pending);
        assert!(!HOST.with_borrow(|h| h.calls.contains(&n::CREATE_OBJECT)));
        assert!(format_status(&p).contains("1 solid pending, 0 solid refused"));

        // Look 2: collision installation confirms Ready -> CREATE_OBJECT runs and SolidState::Ready is recorded.
        let t2 = now + LOOK_EVERY;
        look_with(&m, &mut p, t2, &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert!(matches!(p.entries[0].state, State::Asked(_)));
        assert_eq!(p.entries[0].solid_state, SolidState::Ready);
        assert!(HOST.with_borrow(|h| h.calls.contains(&n::CREATE_OBJECT)));
        assert!(!format_status(&p).contains("solid pending"));

        // Separate entry whose collision installation is permanently Refused -> spawns visually
        // while honestly exposing SolidState::Refused (never inferred as Ready).
        let mut p_ref = Placer::default();
        p_ref.set_server_prop("roadblocks", 2, solid_spec, now).unwrap();
        index(&mut p_ref);
        HOST.with_borrow_mut(|h| h.calls.clear());
        look_with(&m, &mut p_ref, now, &[], |_, _| crate::own_models::SolidStatus::Refused);
        assert!(matches!(p_ref.entries[0].state, State::Asked(_)));
        assert_eq!(p_ref.entries[0].solid_state, SolidState::Refused);
        assert!(HOST.with_borrow(|h| h.calls.contains(&n::CREATE_OBJECT)));
        assert!(format_status(&p_ref).contains("0 solid pending, 1 solid refused"));

        // Updating spec while Asked clears stale SolidState::Refused and resets to Away.
        let non_solid = Spec::new(0x7777, [5.0, 0.0, 0.0], [0.0; 3], false, true, 150.0).unwrap();
        p_ref.set_server_prop("roadblocks", 2, non_solid, now).unwrap();
        assert_eq!(p_ref.entries[0].state, State::Away);
        assert_eq!(p_ref.entries[0].solid_state, SolidState::NotRequested);

        // Updating a Wait entry clears stale SolidState even when solid remains true.
        p_ref.entries[0].spec = solid_spec;
        p_ref.entries[0].state = State::Wait(now + RETRY_AFTER);
        p_ref.entries[0].solid_state = SolidState::Pending;
        let far_solid = Spec::new(0x7777, [50.0, 0.0, 0.0], [0.0; 3], true, true, 150.0).unwrap();
        p_ref.set_server_prop("roadblocks", 2, far_solid, now).unwrap();
        assert_eq!(p_ref.entries[0].state, State::Away);
        assert_eq!(p_ref.entries[0].solid_state, SolidState::NotRequested);

        // CREATE_OBJECT without a reply may have made the object: it is looked for as asked
        // (SolidState::Ready kept) and never sent a second time.
        HOST.with_borrow_mut(|h| h.fail_natives.insert(n::CREATE_OBJECT));
        let mut p_create_fail = Placer::default();
        p_create_fail.set_server_prop("roadblocks", 3, solid_spec, now).unwrap();
        index(&mut p_create_fail);
        look_with(&m, &mut p_create_fail, now, &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert!(matches!(p_create_fail.entries[0].state, State::Asked(_)));
        assert_eq!(p_create_fail.entries[0].solid_state, SolidState::Ready);
        assert_eq!(p_create_fail.lifecycle.uncertain, 1);
        HOST.with_borrow_mut(|h| {
            h.fail_natives.remove(&n::CREATE_OBJECT);
            h.calls.clear();
        });
        look_with(&m, &mut p_create_fail, now + LOAD_FOR + LOOK_EVERY, &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert!(matches!(p_create_fail.entries[0].state, State::Asked(_)));
        assert!(!HOST.with_borrow(|h| h.calls.contains(&n::CREATE_OBJECT)), "never created twice");
    }

    #[test]
    fn ground_that_is_never_ready_does_not_hold_the_others_up() {
        use native_harness::{MockHost, with_mock};
        let now = Instant::now();
        let m = with_mock(MockHost::default());

        let mut p = Placer::default();
        // Eight solids beside the player that are never ready, and a drawn thing further off.
        for id in 1..=9u64 {
            let solid = id != 9;
            let spec = Spec::new(0x8000 + id, [if solid { id as f64 * 8.0 } else { 140.0 }, 0.0, 0.0], [0.0; 3], solid, true, 150.0).unwrap();
            p.set_server_prop("res", id, spec, now).unwrap();
            p.entries[(id - 1) as usize].state = State::Loading(now);
        }
        index(&mut p);
        for step in 0..4 {
            look_with(&m, &mut p, now + LOOK_EVERY * step, &[], |_, s| {
                if s.solid { crate::own_models::SolidStatus::Pending } else { crate::own_models::SolidStatus::Ready }
            });
        }
        assert!(matches!(p.entries[8].state, State::Asked(_)), "{:?}", p.entries[8].state);
    }

    #[test]
    fn pending_solid_consumes_ask_budget_and_rotates_loading_entries() {
        use native_harness::{MockHost, with_mock};
        let now = Instant::now();
        let m = with_mock(MockHost::default());

        let mut p = Placer::default();
        // 4 stuck Pending entries + 2 Ready entries, well separated (> 2 * FIND_WITHIN).
        for id in 1..=6u64 {
            let model = 0x8000 + id;
            let spec = Spec::new(model, [id as f64 * 10.0, 0.0, 0.0], [0.0; 3], true, true, 150.0).unwrap();
            p.set_server_prop("res", id, spec, now).unwrap();
            p.entries[(id - 1) as usize].state = State::Loading(now);
        }
        // Four cold Loading entries must not spend the Away entries' entire budget.
        for id in 7..=10u64 {
            let spec = Spec::new(0x9000 + id, [id as f64 * 10.0, 0.0, 0.0], [0.0; 3], true, true, 150.0).unwrap();
            p.set_server_prop("res", id, spec, now).unwrap();
        }
        index(&mut p);

        let mut calls = 0usize;
        look_with(&m, &mut p, now, &[], |_, s| {
            calls += 1;
            if s.model <= 0x8004 {
                crate::own_models::SolidStatus::Pending
            } else {
                crate::own_models::SolidStatus::Ready
            }
        });
        assert_eq!(calls, ASK_A_LOOK, "Pending solid entries must consume ASK_A_LOOK budget");
        assert!(p.entries[6..8].iter().all(|e| matches!(e.state, State::Asked(_))), "ready Away entries get a turn");
        assert!(p.entries[8..10].iter().all(|e| e.state == State::Away), "attempt cap still applies");

        // The Loading lane still rotates past the cold prefix.
        for step in 1..=2 {
            look_with(&m, &mut p, now + LOOK_EVERY * step, &[], |_, s| {
                if s.model <= 0x8004 {
                    crate::own_models::SolidStatus::Pending
                } else {
                    crate::own_models::SolidStatus::Ready
                }
            });
        }
        assert!(matches!(p.entries[4].state, State::Asked(_)));
        assert!(matches!(p.entries[5].state, State::Asked(_)));
    }

    #[test]
    fn defer_server_owners_is_per_owner_and_recreate_refreshes_shown() {
        use native_harness::{MockHost, with_mock};
        let now = Instant::now();
        let m = with_mock(MockHost::default());
        let mut p = Placer::default();
        let s_a = Spec::new(0xA111, [5.0, 0.0, 0.0], [0.0; 3], true, true, 150.0).unwrap();
        let s_b = Spec::new(0xB222, [15.0, 0.0, 0.0], [0.0; 3], true, true, 150.0).unwrap();
        let s_c = Spec::new(0xC333, [25.0, 0.0, 0.0], [0.0; 3], true, true, 150.0).unwrap();
        p.set_server_prop("slow_res", 1, s_a, now).unwrap();
        p.set_server_prop("ready_res", 2, s_b, now).unwrap();
        p.set_server_prop("slow_res", 3, s_c, now).unwrap();
        index(&mut p);

        // Deferring "slow_res" leaves "ready_res" free to spawn immediately.
        let defer = vec!["slow_res".to_owned()];
        look_with(&m, &mut p, now, &defer, |_, _| crate::own_models::SolidStatus::Ready);
        assert_eq!(p.entries[0].state, State::Away);
        assert!(matches!(p.entries[1].state, State::Asked(_)));

        // recreate_server_props_in revives BOTH Shown and Refused entries of the refreshed owner
        // without touching other owners' entries.
        let g_shown = Guid { low: 0x40_0001, high: 97 };
        p.entries[0].state = State::Shown { guid: g_shown, frozen: Some(true), solid: Some(true) };
        p.entries[0].solid_state = SolidState::Ready;
        p.entries[2].state = State::Refused;
        p.entries[2].solid_state = SolidState::Refused;
        recreate_server_props_in(&mut p, &["slow_res".to_owned()], now);
        assert_eq!((p.entries[0].state, p.entries[0].solid_state), (State::Away, SolidState::NotRequested));
        assert_eq!((p.entries[2].state, p.entries[2].solid_state), (State::Away, SolidState::NotRequested));
        assert!(matches!(p.entries[1].state, State::Asked(_)));
        assert_eq!(p.pending_deletes.iter().map(|d| d.guid).collect::<Vec<_>>(), vec![g_shown]);
    }

    struct OwnedTempDir(std::path::PathBuf);
    impl OwnedTempDir {
        fn new(prefix: &str) -> Self {
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let (base, pid) = (std::env::temp_dir(), std::process::id());
            let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
            for _ in 0..64 {
                let path = base.join(format!("{prefix}-{pid}-{ns}-{}", SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
                match std::fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => panic!("create_dir {}: {e}", path.display()),
                }
            }
            panic!("unique temp dir {prefix}");
        }
        fn path(&self) -> &std::path::Path { &self.0 }
    }
    impl Drop for OwnedTempDir {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
    }

    fn run_bg_ledger_step_for_test(m: &Mod, p: &mut Placer, now: Instant) -> LedgerLoadOutcome {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(outcome) = step_ledger_load(m, p, now) {
                return outcome;
            }
            assert!(Instant::now() < deadline, "background ledger read timed out");
            std::thread::yield_now();
        }
    }

    fn load_ledger_bg_for_test(
        m: &Mod,
        p: &mut Placer,
        path: &std::path::Path,
        proc_id: ProcessInstance,
        now: Instant,
    ) -> LedgerLoadOutcome {
        schedule_ledger_load(p, path.to_path_buf(), proc_id, now);
        run_bg_ledger_step_for_test(m, p, now)
    }

    #[test]
    fn unload_retries_immediately_and_persists_unconfirmed_cleanup_across_same_process_reload() {
        use native_harness::{EntityInfo, HOST, MockHost, with_mock};
        let now = Instant::now();
        let proc_id = ProcessInstance { pid: 424242, created: 0x01db_1234_5678_9abc };
        let dir = OwnedTempDir::new("sixm-map-objects-unload");
        let path = dir.path().join(CLEANUP_LEDGER);

        // Phase 1: transient 2x failures recover within UNLOAD_IMMEDIATE_TRIES (3) -> no ledger left behind.
        let g_ok = Guid { low: 0x30_0001, high: 93 };
        let model_ok = 0xCAFE_1001;
        let hide_ok = HideSpec::new(0xCAFE_1002, [1.5, -2.25, 3.75], 2.5).unwrap();
        let mut host = MockHost::default();
        host.delete_immediately = true;
        host.entities.insert((g_ok.low, g_ok.high), EntityInfo::owned(model_ok, [1.0, 2.0, 3.0]));
        host.fail_counts.insert(n::DELETE_OBJECT, 2);
        host.fail_counts.insert(n::REMOVE_MODEL_HIDE, 2);
        host.fail_counts.insert(n::SET_MODEL_AS_NO_LONGER_NEEDED, 2);
        let m = with_mock(host);

        let ledger = unload_drain(
            &m,
            UnloadSurvivors {
                deletes: vec![PendingDelete::new(g_ok, model_ok, now)],
                unhides: vec![PendingUnhide::new(hide_ok, now)],
                unloads: vec![PendingUnload::new(0xCAFE_1003, now)],
                late: Vec::new(),
            },
            Some(&path),
            Some(proc_id),
            now,
        );
        assert!(ledger.is_empty());
        assert!(!path.exists());

        // Phase 2: persistent failures + async Asked delete + late spawn persist across reload.
        let g_asked = Guid { low: 0x30_0002, high: 93 };
        let g_failed = Guid { low: 0x30_0003, high: 93 };
        let g_recycled = Guid { low: 0x30_0004, high: 93 };
        let model_p = 0xCAFE_2001;
        let hide_p = HideSpec::new(0xCAFE_2002, [10.5, 20.25, -4.0], 3.0).unwrap();
        let late_spec = Spec::new(0xCAFE_2004, [4.0, 5.0, 6.0], [0.0; 3], false, true, 150.0).unwrap();
        HOST.with_borrow_mut(|h| {
            h.delete_immediately = false;
            h.fail_counts.clear();
            h.fail_natives.extend([n::DELETE_OBJECT, n::REMOVE_MODEL_HIDE, n::SET_MODEL_AS_NO_LONGER_NEEDED]);
            for g in [g_asked, g_failed, g_recycled] {
                h.entities.insert((g.low, g.high), EntityInfo::owned(model_p, [1.0, 2.0, 3.0]));
            }
            h.calls.clear();
        });
        let mut pd_asked = PendingDelete::new(g_asked, model_p, now);
        pd_asked.last_ask = Some(now);
        pd_asked.ask_attempts = 1;
        pd_asked.next_try = now + world::DeleteLedger::AGAIN_AFTER;
        let pd_failed = PendingDelete::new(g_failed, model_p, now);
        let mut pd_recycled = PendingDelete::new(g_recycled, model_p, now);
        pd_recycled.last_ask = Some(now);
        pd_recycled.ask_attempts = 1;
        pd_recycled.next_try = now + world::DeleteLedger::AGAIN_AFTER;

        let saved = unload_drain(
            &m,
            UnloadSurvivors {
                deletes: vec![pd_asked, pd_failed, pd_recycled],
                unhides: vec![PendingUnhide::new(hide_p, now)],
                unloads: vec![PendingUnload::new(0xCAFE_2003, now)],
                late: vec![(late_spec, now)],
            },
            Some(&path),
            Some(proc_id),
            now,
        );
        assert_eq!(saved.deletes.len(), 3);
        assert_eq!(saved.deletes[0].4, world::DeleteLedger::AGAIN_AFTER.as_millis() as u64);
        assert_eq!((saved.deletes[1].4, saved.deletes[1].3), (0, 1));
        assert_eq!(saved.unhides, vec![(hide_p, 1)]);
        assert_eq!(saved.unloads, vec![(0xCAFE_2003, 1)]);
        assert_eq!(saved.late.len(), 1);
        assert!(path.exists());

        let text = read_cleanup_ledger_bounded(&path).unwrap();
        let reused_pid = ProcessInstance { pid: proc_id.pid, created: proc_id.created + 1 };
        let mut reused_placer = Placer::default();
        assert_eq!(load_ledger_bg_for_test(&m, &mut reused_placer, &path, reused_pid, now), LedgerLoadOutcome::Done(0));
        assert!(!path.exists());
        let parsed = parse_cleanup_ledger(&text, proc_id);
        assert_eq!(parsed, saved);

        let mut reloaded = Placer::default();
        apply_leftovers(&mut reloaded, parsed, now);
        assert_eq!((reloaded.pending_deletes.len(), reloaded.pending_unhides.len(), reloaded.pending_unloads.len(), reloaded.late.len()), (3, 1, 1, 1));

        HOST.with_borrow_mut(|h| {
            h.delete_immediately = true;
            h.fail_natives.clear();
            h.entities.get_mut(&(g_recycled.low, g_recycled.high)).unwrap().model = 0xDEAD_BEEF;
            h.calls.clear();
        });
        flush_pending(&m, &mut reloaded, now);
        assert!(reloaded.pending_unhides.is_empty() && reloaded.pending_unloads.is_empty());
        assert!(!HOST.with_borrow(|h| h.entities[&(g_failed.low, g_failed.high)].exists));
        assert!(HOST.with_borrow(|h| h.entities[&(g_asked.low, g_asked.high)].exists));
        assert_eq!(HOST.with_borrow(|h| h.calls.iter().filter(|&&c| c == n::DELETE_OBJECT).count()), 1);

        flush_pending(&m, &mut reloaded, now + LOOK_EVERY);
        assert!(HOST.with_borrow(|h| h.entities[&(g_recycled.low, g_recycled.high)].exists));
        assert_eq!(reloaded.pending_deletes.len(), 1);
        assert_eq!(reloaded.pending_deletes[0].guid, g_asked);

        flush_pending(&m, &mut reloaded, now + world::DeleteLedger::AGAIN_AFTER);
        assert!(reloaded.pending_deletes.is_empty());
        assert!(!HOST.with_borrow(|h| h.entities[&(g_asked.low, g_asked.high)].exists));
    }

    #[test]
    fn cleanup_ledger_enforces_process_identity_atomic_replace_and_bounded_read() {
        use native_harness::{MockHost, with_mock};
        let now = Instant::now();
        let m = with_mock(MockHost::default());

        // Real OS process-instance identity is non-zero and stable across calls.
        let real = current_process_instance().expect("OS process-instance identity must be available");
        assert_eq!(real.pid, std::process::id());
        assert_ne!(real.created, 0);
        assert_eq!(current_process_instance(), Some(real));

        // Linux /proc/self/stat parser handles spaces and nested parens in comm.
        let stat = "1234 (game (v2) main) R 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 987654321 0 0";
        assert_eq!(parse_linux_proc_stat_starttime(stat), Some(987_654_321));
        assert_eq!(parse_linux_proc_stat_starttime("1234 (bad) R 1 2"), None);

        // Parser rejects legacy `pid` header, PID reuse, trailing junk, NaN, zero GUID/model,
        // while preserving valid receipts even with high attempt counts.
        let proc_id = ProcessInstance { pid: 7777, created: 0xABCD_EF01_2345_6789 };
        let good_hide = HideSpec::new(0x1111, [1.0, 2.0, 3.0], 2.0).unwrap();
        let legacy_header = format!("pid {}\nunload 2222 1\n", proc_id.pid);
        assert!(parse_cleanup_ledger(&legacy_header, proc_id).is_empty());

        let ledger_text = format!(
            "proc {} {:x}\n\
             del 0 0 1111 0 0 0\n\
             del 1 2 0 0 0 0\n\
             del 1 2 1111 99 0 0\n\
             del 1 2 1111 0 0 0 extra\n\
             del 1 2 1111 0 0\n\
             unhide 1111 {:x} {:x} {:x} {:x} 0\n\
             unhide 1111 {:x} {:x} {:x} {:x} 0\n\
             unhide 1111 {:x} {:x} {:x} {:x} 99\n\
             unload 0 0\n\
             unload 2222 42\n\
             unload 3333 1 extra\n\
             late 3333 {:x} {:x} {:x} 0\n\
             garbage line\n",
            proc_id.pid,
            proc_id.created,
            f32::NAN.to_bits(), 0.0f32.to_bits(), 0.0f32.to_bits(), 2.0f32.to_bits(),
            good_hide.pos[0].to_bits(), good_hide.pos[1].to_bits(), good_hide.pos[2].to_bits(), good_hide.radius.to_bits(),
            good_hide.pos[0].to_bits(), good_hide.pos[1].to_bits(), good_hide.pos[2].to_bits(), good_hide.radius.to_bits(),
            1.0f32.to_bits(), 2.0f32.to_bits(), 3.0f32.to_bits(),
        );
        let parsed = parse_cleanup_ledger(&ledger_text, proc_id);
        assert_eq!(parsed.deletes, vec![(Guid { low: 1, high: 2 }, 0x1111, 99, 0, 0)]);
        assert_eq!(parsed.unhides, vec![(good_hide, 0)]);
        assert_eq!(parsed.unloads, vec![(0x2222, 42)]);
        assert!(parsed.late.is_empty());
        assert!(
            parse_cleanup_ledger(&ledger_text, ProcessInstance { pid: proc_id.pid, created: proc_id.created ^ 1 }).is_empty(),
            "same PID with different creation stamp must be rejected"
        );

        // Atomic replacement overwrites an existing ledger without leaving temp files behind.
        let dir = OwnedTempDir::new("sixm-map-objects-atomic");
        let file = dir.path().join(CLEANUP_LEDGER);
        let first = CleanupLedger { unloads: vec![(0xAAAA, 1)], ..CleanupLedger::default() };
        let second = CleanupLedger { unloads: vec![(0xBBBB, 9)], ..CleanupLedger::default() };
        write_cleanup_ledger(&file, proc_id, &first).unwrap();
        write_cleanup_ledger(&file, proc_id, &second).unwrap();
        let read_back = read_cleanup_ledger_bounded(&file).unwrap();
        assert_eq!(parse_cleanup_ledger(&read_back, proc_id), second);
        let dir_entries: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name())
            .collect();
        assert_eq!(dir_entries.len(), 1, "no temp files may remain after atomic replace: {dir_entries:?}");

        // Bounded read rejects and removes oversized and invalid-UTF-8 ledgers as Corrupt.
        let mut p_corrupt = Placer::default();
        let big = dir.path().join("oversized.txt");
        std::fs::write(&big, vec![b'a'; CLEANUP_LEDGER_MAX_BYTES + 1024]).unwrap();
        assert!(matches!(read_cleanup_ledger_bounded(&big), Err(LedgerReadError::Corrupt(_))));
        assert_eq!(
            load_ledger_bg_for_test(&m, &mut p_corrupt, &big, proc_id, now),
            LedgerLoadOutcome::Corrupt
        );
        assert!(!big.exists(), "oversized ledger must be discarded cleanly");
        assert!(p_corrupt.pending_ledger_load.is_none());

        let bad_utf8 = dir.path().join("bad_utf8.txt");
        std::fs::write(&bad_utf8, [0xFFu8, 0xFE, 0xFD]).unwrap();
        assert!(matches!(read_cleanup_ledger_bounded(&bad_utf8), Err(LedgerReadError::Corrupt(_))));
        assert_eq!(
            load_ledger_bg_for_test(&m, &mut p_corrupt, &bad_utf8, proc_id, now),
            LedgerLoadOutcome::Corrupt
        );
        assert!(!bad_utf8.exists());
        assert!(p_corrupt.pending_ledger_load.is_none());

        // Writer also enforces CLEANUP_LEDGER_MAX_BYTES without clobbering existing ledger.
        let huge = CleanupLedger {
            unloads: (1..=35_000u64).map(|k| (0x1000_0000_0000_0000 + k, 1)).collect(),
            ..CleanupLedger::default()
        };
        assert!(write_cleanup_ledger(&file, proc_id, &huge).is_err());
        assert_eq!(parse_cleanup_ledger(&read_cleanup_ledger_bounded(&file).unwrap(), proc_id), second);
    }

    #[test]
    fn unload_single_pass_cooldown_throttled_and_stuck_receipt_roundtrip() {
        use native_harness::{EntityInfo, HOST, MockHost, with_mock};
        let now = Instant::now();
        let proc_id = ProcessInstance { pid: 8888, created: 0x1122_3344_5566_7788 };
        let model = 0xCAFE_3001;
        let hide_spec = HideSpec::new(0xCAFE_3002, [2.0, 3.0, 4.0], 2.0).unwrap();

        let g_prior_fail = Guid { low: 0x31_0001, high: 94 };
        let g_throttled = Guid { low: 0x31_0002, high: 94 };
        let g_final_ask = Guid { low: 0x31_0003, high: 94 };
        let g_partial = Guid { low: 0x31_0004, high: 94 };

        let mut host = MockHost::default();
        host.delete_immediately = false;
        host.fail_natives.insert(n::REMOVE_MODEL_HIDE);
        for g in [g_prior_fail, g_throttled, g_final_ask, g_partial] {
            host.entities.insert((g.low, g.high), EntityInfo::owned(model, [0.0; 3]));
        }
        let m = with_mock(host);

        // 1) Single-pass take_all_for_cleanup + unload_drain preserves stuck unhide even at/past CLEANUP_MAX_ATTEMPTS.
        let mut placer = Placer::default();
        let mut uh_near_cap = PendingUnhide::new(hide_spec, now);
        uh_near_cap.attempts = CLEANUP_MAX_ATTEMPTS;
        placer.pending_unhides.push(uh_near_cap);
        let taken = take_all_for_cleanup(&mut placer, now);
        assert!(placer.entries.is_empty() && placer.pending_unhides.is_empty());
        let saved_uh = unload_drain(&m, taken, None, Some(proc_id), now);
        assert_eq!(saved_uh.unhides, vec![(hide_spec, CLEANUP_MAX_ATTEMPTS + 1)]);

        // 2) Previously asked (>= AGAIN_AFTER ago) delete whose retries all fail increments fail_attempts and writes wait_ms = 0.
        let t_later = now + world::DeleteLedger::AGAIN_AFTER + Duration::from_secs(1);
        let mut pd_prior = PendingDelete::new(g_prior_fail, model, now);
        pd_prior.last_ask = Some(now);
        pd_prior.cooldown_until = Some(now + world::DeleteLedger::AGAIN_AFTER);
        pd_prior.ask_attempts = 1;
        pd_prior.next_try = t_later + Duration::from_secs(2);
        HOST.with_borrow_mut(|h| {
            h.fail_natives.insert(n::DELETE_OBJECT);
        });
        let saved_prior = unload_drain(
            &m,
            UnloadSurvivors { deletes: vec![pd_prior], ..UnloadSurvivors::default() },
            None,
            Some(proc_id),
            t_later,
        );
        assert_eq!(saved_prior.deletes, vec![(g_prior_fail, model, 1, 1, 0)]);

        // 3) Throttled delete preserves full AGAIN_AFTER across reload; ask past DELETE_MAX_ATTEMPTS also persists.
        HOST.with_borrow_mut(|h| {
            h.fail_natives.remove(&n::DELETE_OBJECT);
            h.calls.clear();
        });
        assert_eq!(
            world::try_delete_object(&m, g_throttled, t_later),
            world::DeleteObjectOutcome::Asked
        );
        let pd_throttled = PendingDelete::new(g_throttled, model, t_later);
        let mut pd_final = PendingDelete::new(g_final_ask, model, t_later);
        pd_final.ask_attempts = DELETE_MAX_ATTEMPTS;

        let saved_cd = unload_drain(
            &m,
            UnloadSurvivors { deletes: vec![pd_throttled, pd_final], ..UnloadSurvivors::default() },
            None,
            Some(proc_id),
            t_later,
        );
        let full_wait_ms = world::DeleteLedger::AGAIN_AFTER.as_millis() as u64;
        assert_eq!(
            saved_cd.deletes,
            vec![
                (g_throttled, model, 0, 0, full_wait_ms),
                (g_final_ask, model, DELETE_MAX_ATTEMPTS + 1, 0, full_wait_ms),
            ]
        );
        let rendered = render_cleanup_ledger(proc_id, &saved_cd);
        let reparsed = parse_cleanup_ledger(&rendered, proc_id);
        assert_eq!(reparsed, saved_cd);
        let mut reloaded_final = Placer::default();
        apply_leftovers(&mut reloaded_final, reparsed, t_later);
        assert_eq!(reloaded_final.pending_deletes.len(), 2);
        HOST.with_borrow_mut(|h| {
            h.entities.get_mut(&(g_final_ask.low, g_final_ask.high)).unwrap().exists = false;
            h.calls.clear();
        });
        flush_pending(&m, &mut reloaded_final, t_later + LOOK_EVERY);
        assert!(
            !reloaded_final.pending_deletes.iter().any(|d| d.guid == g_final_ask),
            "stuck delete must retire cleanly once engine finishes teardown after reload"
        );
        assert_eq!(
            HOST.with_borrow(|h| h.calls.iter().filter(|&&c| c == n::DELETE_OBJECT).count()),
            0,
            "confirmation probe must not re-issue DELETE_OBJECT"
        );

        // 4) Reloaded partial cooldown (2s) unloaded again at +3s is no longer in cooldown and retries immediately.
        let mut partial_placer = Placer::default();
        apply_leftovers(
            &mut partial_placer,
            CleanupLedger {
                deletes: vec![(g_partial, model, 1, 0, 2000)],
                ..CleanupLedger::default()
            },
            t_later,
        );
        let t_after_partial = t_later + Duration::from_secs(3);
        HOST.with_borrow_mut(|h| {
            h.delete_immediately = true;
            h.calls.clear();
        });
        let saved_partial = unload_drain(
            &m,
            UnloadSurvivors { deletes: partial_placer.pending_deletes, ..UnloadSurvivors::default() },
            None,
            Some(proc_id),
            t_after_partial,
        );
        assert!(saved_partial.deletes.is_empty(), "expired partial cooldown must retry and retire during unload");
        assert!(!HOST.with_borrow(|h| h.entities[&(g_partial.low, g_partial.high)].exists));
    }

    fn poll_unload_until_ready(p: &mut Placer, at: Instant) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !poll_unload_placer(p, at) {
            assert!(Instant::now() < deadline, "deferred unload worker timed out");
            std::thread::yield_now();
        }
    }

    fn wait_unload_worker_idle(p: &mut Placer, at: Instant) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while p.active_ledger_job.is_some() {
            assert!(!poll_unload_placer(p, at));
            assert!(Instant::now() < deadline, "unload worker stayed busy");
            std::thread::yield_now();
        }
    }

    #[test]
    fn unload_defers_and_preserves_receipts_until_confirmed_cleanup_or_handoff() {
        use native_harness::{EntityInfo, HOST, MockHost, with_mock};
        let now = Instant::now();
        let proc_id = ProcessInstance { pid: 9991, created: 0x01db_abcd_0000_0001 };
        let model = 0xCAFE_4001;
        let hide_spec = HideSpec::new(0xCAFE_4002, [5.0, 6.0, 7.0], 2.0).unwrap();

        // 1) No data_dir (path = None): receipts stay alive and unload is deferred until cleanup settles.
        let g_no_dir = Guid { low: 0x32_0001, high: 95 };
        let mut host = MockHost::default();
        host.delete_immediately = false;
        host.fail_natives.insert(n::REMOVE_MODEL_HIDE);
        host.entities.insert((g_no_dir.low, g_no_dir.high), EntityInfo::owned(model, [0.0; 3]));
        let m = with_mock(host);

        let mut p = Placer::default();
        p.pending_deletes.push(PendingDelete::new(g_no_dir, model, now));
        p.pending_unhides.push(PendingUnhide::new(hide_spec, now));
        assert!(!unload_placer(&m, &mut p, None, Some(proc_id), now));
        assert_eq!((p.pending_deletes.len(), p.pending_unhides.len(), p.pending_unhides[0].attempts), (1, 1, 1));
        assert!(p.unload_handoff.is_some());
        assert!(!poll_unload_placer(&mut p, now));
        assert_eq!(p.pending_unhides[0].attempts, 1);

        HOST.with_borrow_mut(|h| {
            h.entities.get_mut(&(g_no_dir.low, g_no_dir.high)).unwrap().exists = false;
            h.fail_natives.clear();
        });
        assert!(poll_unload_placer(&mut p, now + CLEANUP_RETRY_AFTER));
        assert!(p.pending_deletes.is_empty() && p.pending_unhides.is_empty() && p.unload_handoff.is_none());

        HOST.with_borrow_mut(|h| h.fail_natives.insert(n::REMOVE_MODEL_HIDE));
        let tmp = OwnedTempDir::new("sixm-map-objects-unload-defer");
        let unverified_path = tmp.path().join("noproc.txt");
        let mut p_noproc = Placer::default();
        p_noproc.pending_unhides.push(PendingUnhide::new(hide_spec, now));
        assert!(!unload_placer(&m, &mut p_noproc, Some(unverified_path.clone()), None, now));
        assert!(!unverified_path.exists() && p_noproc.pending_unhides.len() == 1);
        HOST.with_borrow_mut(|h| h.fail_natives.clear());
        assert!(poll_unload_placer(&mut p_noproc, now + CLEANUP_RETRY_AFTER) && p_noproc.unload_handoff.is_none());

        // 2) Failed background write retains receipts, retries natives & writes, and commits only on ACK.
        let g_stuck = Guid { low: 0x32_0002, high: 95 };
        let blocked_path = tmp.path().join("blocked");
        std::fs::create_dir(&blocked_path).unwrap();
        HOST.with_borrow_mut(|h| {
            h.delete_immediately = false;
            h.fail_natives.extend([n::DELETE_OBJECT, n::REMOVE_MODEL_HIDE, n::SET_MODEL_AS_NO_LONGER_NEEDED]);
            h.entities.insert((g_stuck.low, g_stuck.high), EntityInfo::owned(model, [0.0; 3]));
            h.logs.clear();
        });
        let mut p_stuck = Placer::default();
        p_stuck.pending_deletes.push(PendingDelete::new(g_stuck, model, now));
        p_stuck.pending_unhides.push(PendingUnhide::new(hide_spec, now));
        p_stuck.pending_unloads.push(PendingUnload::new(0xCAFE_4003, now));
        assert!(!unload_placer(&m, &mut p_stuck, Some(blocked_path.clone()), Some(proc_id), now));
        assert!(!unload_placer(&m, &mut p_stuck, Some(blocked_path.clone()), Some(proc_id), now));
        wait_unload_worker_idle(&mut p_stuck, now);
        let fail_logs = || HOST.with_borrow(|h| h.logs.iter().filter(|l| l.contains("failed to persist reload cleanup ledger")).count());
        assert_eq!((fail_logs(), p_stuck.pending_unhides[0].attempts), (1, 1));

        let mut t = now;
        for _ in 0..(DELETE_FAIL_MAX_ATTEMPTS as usize + 5) {
            t += DELETE_FAIL_RETRY_MAX + Duration::from_secs(1);
            assert!(!poll_unload_placer(&mut p_stuck, t));
            wait_unload_worker_idle(&mut p_stuck, t);
        }
        assert_eq!((p_stuck.pending_deletes.len(), p_stuck.pending_unhides.len(), p_stuck.pending_unloads.len()), (1, 1, 1));
        assert!(p_stuck.unload_handoff.is_some());
        assert_eq!(HOST.with_borrow(|h| h.logs.iter().filter(|l| l.contains("still unconfirmed")).count()), 3);

        std::fs::remove_dir(&blocked_path).unwrap();
        t += DELETE_FAIL_RETRY_MAX + Duration::from_secs(1);
        poll_unload_until_ready(&mut p_stuck, t);
        assert!(p_stuck.pending_deletes.is_empty() && p_stuck.pending_unhides.is_empty() && p_stuck.pending_unloads.is_empty());
        assert!(p_stuck.unload_handoff.is_none() && p_stuck.ledger_handed_off);

        assert!(unload_placer(&m, &mut p_stuck, Some(blocked_path.clone()), Some(proc_id), t) && blocked_path.exists());
        let mut p_empty = Placer::default();
        assert!(unload_placer(&m, &mut p_empty, Some(blocked_path.clone()), None, t) && blocked_path.exists());

        let parsed = parse_cleanup_ledger(&read_cleanup_ledger_bounded(&blocked_path).unwrap(), proc_id);
        assert_eq!((parsed.deletes.len(), parsed.unhides.len(), parsed.unloads.len()), (1, 1, 1));

        let mut reloaded = Placer::default();
        apply_leftovers(&mut reloaded, parsed, t);
        assert_eq!((reloaded.pending_deletes.len(), reloaded.pending_unhides.len(), reloaded.pending_unloads.len()), (1, 1, 1));
        assert!(!poll_unload_placer(&mut reloaded, t));
        HOST.with_borrow_mut(|h| {
            h.delete_immediately = true;
            h.fail_natives.clear();
        });
        flush_pending(&m, &mut reloaded, t);
        assert!(reloaded.pending_deletes.is_empty() && reloaded.pending_unhides.is_empty() && reloaded.pending_unloads.is_empty());
        assert!(poll_unload_placer(&mut reloaded, t));

        // 3) In-flight background Write retains receipts until ACK, pauses native mutation while writing,
        // rejects stale Written revisions if new entries arrive mid-write, and Unlink runs in worker too.
        HOST.with_borrow_mut(|h| h.fail_natives.insert(n::SET_MODEL_AS_NO_LONGER_NEEDED));
        let w_path = tmp.path().join("async_write.txt");
        let gate_w = std::sync::Arc::new(std::sync::Barrier::new(2));
        let (tx_w, rx_w) = std::sync::mpsc::sync_channel::<BgLedgerReply>(1);
        let mut p_w = Placer::default();
        p_w.pending_unloads.push(PendingUnload::new(0xCAFE_6001, t));
        let rev_old = 7u64;
        p_w.survivors_rev = rev_old;
        let gen_w = next_ledger_gen(&mut p_w);
        let mut handoff_w = UnloadHandoff::new(m.clone(), Some(w_path.clone()), Some(proc_id), None, t);
        handoff_w.write_gen = Some(gen_w);
        p_w.unload_handoff = Some(handoff_w);
        let (gate_w_bg, w_path_bg) = (std::sync::Arc::clone(&gate_w), w_path.clone());
        p_w.active_ledger_job = Some(LedgerJob {
            generation: gen_w,
            kind: LedgerJobKind::Write,
            path: w_path.clone(),
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            rx: rx_w,
            thread: Some(std::thread::spawn(move || {
                gate_w_bg.wait();
                let _ = tx_w.send(BgLedgerReply {
                    generation: gen_w,
                    kind: LedgerJobKind::Write,
                    path: w_path_bg,
                    outcome: BgLedgerOutcome::Written { revision: rev_old },
                });
            })),
        });
        HOST.with_borrow_mut(|h| h.calls.clear());
        assert!(!poll_unload_placer(&mut p_w, t + DELETE_FAIL_RETRY_MAX));
        assert_eq!(p_w.pending_unloads.len(), 1, "receipts must stay retained while Write is in flight");
        assert!(HOST.with_borrow(|h| h.calls.is_empty()), "natives pause while Write is in flight");

        // Adding a new entry mid-write bumps survivors_rev so the stale Written ACK triggers a fresh Write.
        let mut e_mid = Entry::new("res".into(), Origin::ServerProp { id: 9 }, Spec::new(0xCAFE_6002, [0.0; 3], [0.0; 3], false, true, 150.0).unwrap());
        e_mid.state = State::Loading(t);
        p_w.entries.push(e_mid);
        assert!(!unload_placer(&m, &mut p_w, Some(w_path.clone()), Some(proc_id), t));
        assert_eq!(p_w.pending_unloads.len(), 2);
        gate_w.wait();
        poll_unload_until_ready(&mut p_w, t + DELETE_FAIL_RETRY_MAX);
        assert!(p_w.ledger_handed_off && p_w.pending_unloads.is_empty());
        let saved_w = parse_cleanup_ledger(&read_cleanup_ledger_bounded(&w_path).unwrap(), proc_id);
        assert!(saved_w.unloads.iter().any(|&(id, _)| id == 0xCAFE_6001));
        assert!(saved_w.unloads.iter().any(|&(id, _)| id == 0xCAFE_6002));

        // Empty settle unlinks stale ledger in worker, then caches known_absent_path to skip redundant I/O.
        HOST.with_borrow_mut(|h| h.fail_natives.clear());
        let mut p_u = Placer::default();
        assert!(!unload_placer(&m, &mut p_u, Some(w_path.clone()), Some(proc_id), t));
        assert_eq!(p_u.active_ledger_job.as_ref().map(|j| j.kind), Some(LedgerJobKind::Unlink));
        poll_unload_until_ready(&mut p_u, t);
        assert!(!w_path.exists() && p_u.known_absent_path.as_deref() == Some(w_path.as_path()));
        assert!(unload_placer(&m, &mut p_u, Some(w_path), Some(proc_id), t) && p_u.active_ledger_job.is_none());
    }

    #[test]
    fn recoverable_ledger_read_io_error_preserves_and_retries_across_ticks_and_unload() {
        use native_harness::{EntityInfo, HOST, MockHost, with_mock};
        let now = Instant::now();
        let proc_id = ProcessInstance { pid: 9992, created: 0x01db_cafe_0000_0002 };
        let model = 0xCAFE_5001;
        let hide_prev = HideSpec::new(0xCAFE_5002, [8.0, 9.0, 10.0], 2.5).unwrap();
        let g_prev = Guid { low: 0x33_0001, high: 96 };

        let mut host = MockHost::default();
        host.delete_immediately = true;
        host.entities.insert((g_prev.low, g_prev.high), EntityInfo::owned(model, [1.0; 3]));
        let m = with_mock(host);

        let dir = OwnedTempDir::new("sixm-map-objects-io-retry");
        let ledger_path = dir.path().join(CLEANUP_LEDGER);

        // 1) Cross-platform Io error (directory at ledger path) preserves file, retries off-frame, and rejects stale gens.
        std::fs::create_dir(&ledger_path).unwrap();
        assert!(matches!(read_cleanup_ledger_bounded(&ledger_path), Err(LedgerReadError::Io(_))));
        let mut p = Placer::default();
        assert_eq!(load_ledger_bg_for_test(&m, &mut p, &ledger_path, proc_id, now), LedgerLoadOutcome::RetryLater);
        assert!(ledger_path.exists() && p.pending_ledger_load.is_some() && !poll_unload_placer(&mut p, now));
        assert_eq!(HOST.with_borrow(|h| h.logs.iter().filter(|l| l.contains("preserving file and retrying")).count()), 1);

        let active_gen = p.pending_ledger_load.as_ref().unwrap().generation;
        assert_eq!(
            apply_bg_ledger_reply(&m, &mut p, BgLedgerReply {
                generation: active_gen + 99,
                kind: LedgerJobKind::Read,
                path: ledger_path.clone(),
                outcome: BgLedgerOutcome::Loaded { ledger: CleanupLedger { unloads: vec![(0xBAD0, 1)], ..CleanupLedger::default() }, unlinked: true },
            }, now),
            LedgerLoadOutcome::Stale
        );
        assert!(p.pending_unloads.is_empty() && p.pending_ledger_load.is_some());

        flush_pending(&m, &mut p, now + Duration::from_millis(100));
        assert_eq!(p.pending_ledger_load.as_ref().unwrap().attempts, 1);
        assert!(p.active_ledger_job.is_none());
        let _ = take_all_for_cleanup(&mut p, now);
        assert_eq!(p.pending_ledger_load.as_ref().unwrap().generation, active_gen);

        std::fs::remove_dir(&ledger_path).unwrap();
        write_cleanup_ledger(&ledger_path, proc_id, &CleanupLedger {
            deletes: vec![(g_prev, model, 0, 1, 0)],
            unhides: vec![(hide_prev, 1)],
            unloads: vec![(0xCAFE_5003, 1)],
            late: Vec::new(),
        }).unwrap();
        assert_eq!(run_bg_ledger_step_for_test(&m, &mut p, now + CLEANUP_RETRY_AFTER), LedgerLoadOutcome::Done(3));
        flush_pending(&m, &mut p, now + CLEANUP_RETRY_AFTER);
        assert!(p.pending_ledger_load.is_none() && !ledger_path.exists());
        assert!(p.pending_deletes.is_empty() && p.pending_unhides.is_empty() && p.pending_unloads.is_empty());
        assert!(!HOST.with_borrow(|h| h.entities[&(g_prev.low, g_prev.high)].exists));

        // 1b) In-flight & retired background workers never block the frame, prevent a 2nd concurrent worker,
        // and defer unload without racing disk until joined (merging any Loaded receipts).
        let (gate, cancel_bg) = (std::sync::Arc::new(std::sync::Barrier::new(2)), std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let (tx_bg, rx_bg) = std::sync::mpsc::sync_channel::<BgLedgerReply>(1);
        let mut p_bg = Placer::default();
        let in_flight_path = dir.path().join("in_flight.txt");
        let g_bg = schedule_ledger_load(&mut p_bg, in_flight_path.clone(), proc_id, now);
        let (gate_bg, bg_path_copy) = (std::sync::Arc::clone(&gate), in_flight_path.clone());
        let t_bg = std::thread::spawn(move || {
            gate_bg.wait();
            let _ = tx_bg.send(BgLedgerReply {
                generation: g_bg,
                kind: LedgerJobKind::Read,
                path: bg_path_copy,
                outcome: BgLedgerOutcome::Loaded { ledger: CleanupLedger { unloads: vec![(0xCAFE_5055, 1)], ..CleanupLedger::default() }, unlinked: true },
            });
        });
        p_bg.active_ledger_job = Some(LedgerJob {
            generation: g_bg, kind: LedgerJobKind::Read, path: in_flight_path.clone(),
            cancel: std::sync::Arc::clone(&cancel_bg), rx: rx_bg, thread: Some(t_bg),
        });
        assert_eq!(step_ledger_load(&m, &mut p_bg, now), None);
        assert!(p_bg.active_ledger_job.is_some());
        HOST.with_borrow_mut(|h| h.fail_natives.insert(n::SET_MODEL_AS_NO_LONGER_NEEDED));
        assert!(!unload_placer(&m, &mut p_bg, Some(in_flight_path.clone()), Some(proc_id), now));
        assert!(!cancel_bg.load(std::sync::atomic::Ordering::Acquire) && !poll_unload_placer(&mut p_bg, now));
        gate.wait();
        poll_unload_until_ready(&mut p_bg, now);
        assert!(parse_cleanup_ledger(&read_cleanup_ledger_bounded(&in_flight_path).unwrap(), proc_id).unloads.iter().any(|&(id, _)| id == 0xCAFE_5055));

        // Superseded retired job blocks spawning a 2nd worker AND defers unload until joined.
        let gate2 = std::sync::Arc::new(std::sync::Barrier::new(2));
        let (tx2, rx2) = std::sync::mpsc::sync_channel::<BgLedgerReply>(1);
        let mut p_ret = Placer::default();
        let ret_path = dir.path().join("retired.txt");
        let g1 = schedule_ledger_load(&mut p_ret, ret_path.clone(), proc_id, now);
        let (gate2_bg, ret_path_copy) = (std::sync::Arc::clone(&gate2), ret_path.clone());
        p_ret.active_ledger_job = Some(LedgerJob {
            generation: g1,
            kind: LedgerJobKind::Read,
            path: ret_path.clone(),
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            rx: rx2,
            thread: Some(std::thread::spawn(move || {
                gate2_bg.wait();
                let _ = tx2.send(BgLedgerReply { generation: g1, kind: LedgerJobKind::Read, path: ret_path_copy, outcome: BgLedgerOutcome::NotFound });
            })),
        });
        let g2 = schedule_ledger_load(&mut p_ret, ret_path.clone(), proc_id, now);
        assert_ne!(g1, g2);
        assert_eq!(step_ledger_load(&m, &mut p_ret, now), None);
        assert!(p_ret.active_ledger_job.is_none() && p_ret.retired_ledger_jobs.len() == 1);
        assert!(!unload_placer(&m, &mut p_ret, Some(ret_path), Some(proc_id), now));
        gate2.wait();
        poll_unload_until_ready(&mut p_ret, now);
        assert!(p_ret.retired_ledger_jobs.is_empty());
        HOST.with_borrow_mut(|h| h.fail_natives.clear());

        // 2) Cross-platform unload while prior ledger is unreadable: empty, merge+re-unload, local-settle, settle-all.
        let path_empty = dir.path().join("unload_empty_io.txt");
        std::fs::create_dir(&path_empty).unwrap();
        let mut p_empty = Placer::default();
        assert_eq!(load_ledger_bg_for_test(&m, &mut p_empty, &path_empty, proc_id, now), LedgerLoadOutcome::RetryLater);
        assert!(unload_placer(&m, &mut p_empty, Some(path_empty.clone()), Some(proc_id), now));
        assert!(p_empty.ledger_handed_off && path_empty.exists());
        assert!(unload_placer(&m, &mut p_empty, Some(path_empty.clone()), Some(proc_id), now) && path_empty.exists());

        HOST.with_borrow_mut(|h| h.fail_natives.insert(n::SET_MODEL_AS_NO_LONGER_NEEDED));
        let path_merge = dir.path().join("unload_merge_io.txt");
        std::fs::create_dir(&path_merge).unwrap();
        let mut p_merge = Placer::default();
        assert_eq!(load_ledger_bg_for_test(&m, &mut p_merge, &path_merge, proc_id, now), LedgerLoadOutcome::RetryLater);
        p_merge.pending_unloads.push(PendingUnload::new(0xCAFE_5099, now));
        assert!(!unload_placer(&m, &mut p_merge, Some(path_merge.clone()), Some(proc_id), now));
        assert!(p_merge.unload_handoff.as_ref().unwrap().pending_load.is_some() && p_merge.pending_unloads.len() == 1);

        let mut e_merge = Entry::new("res".to_owned(), Origin::ServerProp { id: 1 }, Spec::new(0xCAFE_5098, [0.0; 3], [0.0; 3], false, true, 150.0).unwrap());
        e_merge.state = State::Loading(now);
        p_merge.entries.push(e_merge);
        assert!(!unload_placer(&m, &mut p_merge, Some(path_merge.clone()), Some(proc_id), now));
        assert!(p_merge.unload_handoff.as_ref().unwrap().pending_load.is_some());
        wait_unload_worker_idle(&mut p_merge, now);

        std::fs::remove_dir(&path_merge).unwrap();
        write_cleanup_ledger(&path_merge, proc_id, &CleanupLedger { unloads: vec![(0xCAFE_5088, 2)], ..CleanupLedger::default() }).unwrap();
        let retry_at = p_merge.unload_handoff.as_ref().unwrap().pending_load.as_ref().unwrap().next_try;
        poll_unload_until_ready(&mut p_merge, retry_at);
        assert!(p_merge.ledger_handed_off);
        let merged = parse_cleanup_ledger(&read_cleanup_ledger_bounded(&path_merge).unwrap(), proc_id);
        for id in [0xCAFE_5088, 0xCAFE_5099, 0xCAFE_5098] {
            assert!(merged.unloads.iter().any(|&(m_id, _)| m_id == id), "missing {id:x} in {merged:?}");
        }

        let path_still_locked = dir.path().join("unload_settle_local_io.txt");
        std::fs::create_dir(&path_still_locked).unwrap();
        let mut p_settle_local = Placer::default();
        assert_eq!(load_ledger_bg_for_test(&m, &mut p_settle_local, &path_still_locked, proc_id, now), LedgerLoadOutcome::RetryLater);
        p_settle_local.pending_unloads.push(PendingUnload::new(0xCAFE_5097, now));
        assert!(!unload_placer(&m, &mut p_settle_local, Some(path_still_locked.clone()), Some(proc_id), now));
        wait_unload_worker_idle(&mut p_settle_local, now);
        HOST.with_borrow_mut(|h| h.fail_natives.clear());
        let local_retry = p_settle_local.pending_unloads[0].next_try;
        assert!(poll_unload_placer(&mut p_settle_local, local_retry) && p_settle_local.ledger_handed_off && path_still_locked.exists());

        for pass_proc_id in [Some(proc_id), None] {
            HOST.with_borrow_mut(|h| h.fail_natives.insert(n::SET_MODEL_AS_NO_LONGER_NEEDED));
            let path_all = dir.path().join(if pass_proc_id.is_some() { "all_some.txt" } else { "all_none.txt" });
            std::fs::create_dir(&path_all).unwrap();
            let mut p_all = Placer::default();
            assert_eq!(load_ledger_bg_for_test(&m, &mut p_all, &path_all, proc_id, now), LedgerLoadOutcome::RetryLater);
            p_all.pending_unloads.push(PendingUnload::new(0xCAFE_5096, now));
            assert!(!unload_placer(&m, &mut p_all, Some(path_all.clone()), pass_proc_id, now));
            wait_unload_worker_idle(&mut p_all, now);
            std::fs::remove_dir(&path_all).unwrap();
            write_cleanup_ledger(&path_all, proc_id, &CleanupLedger { unloads: vec![(0xCAFE_5095, 1)], ..CleanupLedger::default() }).unwrap();
            let retry_at = p_all.unload_handoff.as_ref().unwrap().pending_load.as_ref().unwrap().next_try;
            assert!(!poll_unload_placer(&mut p_all, retry_at));
            let deadline = Instant::now() + Duration::from_secs(3);
            while p_all.active_ledger_job.as_ref().and_then(|j| j.thread.as_ref()).is_some_and(|t| !t.is_finished()) {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            HOST.with_borrow_mut(|h| h.fail_natives.clear());
            poll_unload_until_ready(&mut p_all, retry_at + DELETE_FAIL_RETRY_MAX);
            assert!(!path_all.exists());
        }
        HOST.with_borrow_mut(|h| h.fail_natives.insert(n::SET_MODEL_AS_NO_LONGER_NEEDED));

        // 3) Windows exclusive sharing lock (ERROR_SHARING_VIOLATION on a readable ledger):
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let locked_path = dir.path().join("locked_real.txt");
            write_cleanup_ledger(&locked_path, proc_id, &CleanupLedger { unloads: vec![(0xCAFE_5077, 1)], ..CleanupLedger::default() }).unwrap();
            let lock = std::fs::OpenOptions::new().read(true).write(true).share_mode(0).open(&locked_path).unwrap();
            let mut p_win = Placer::default();
            assert_eq!(load_ledger_bg_for_test(&m, &mut p_win, &locked_path, proc_id, now), LedgerLoadOutcome::RetryLater);
            assert!(locked_path.exists());
            p_win.pending_unloads.push(PendingUnload::new(0xCAFE_5066, now));
            assert!(!unload_placer(&m, &mut p_win, Some(locked_path.clone()), Some(proc_id), now));
            wait_unload_worker_idle(&mut p_win, now);
            let win_retry = p_win.unload_handoff.as_ref().unwrap().pending_load.as_ref().unwrap().next_try;
            drop(lock);
            poll_unload_until_ready(&mut p_win, win_retry);
            let merged_win = parse_cleanup_ledger(&read_cleanup_ledger_bounded(&locked_path).unwrap(), proc_id);
            assert!(merged_win.unloads.iter().any(|&(id, _)| id == 0xCAFE_5077) && merged_win.unloads.iter().any(|&(id, _)| id == 0xCAFE_5066));

            HOST.with_borrow_mut(|h| h.fail_natives.clear());
            let lock2 = std::fs::OpenOptions::new().read(true).write(true).share_mode(0).open(&locked_path).unwrap();
            let mut p_tick = Placer::default();
            assert_eq!(load_ledger_bg_for_test(&m, &mut p_tick, &locked_path, proc_id, now), LedgerLoadOutcome::RetryLater);
            drop(lock2);
            assert_eq!(run_bg_ledger_step_for_test(&m, &mut p_tick, now + CLEANUP_RETRY_AFTER), LedgerLoadOutcome::Done(2));
            flush_pending(&m, &mut p_tick, now + CLEANUP_RETRY_AFTER);
            assert!(p_tick.pending_ledger_load.is_none() && !locked_path.exists() && p_tick.pending_unloads.is_empty());
        }
    }

    #[test]
    fn released_offset_prop_is_culled_where_it_was_moved_and_forgets_the_offset() {
        use native_harness::{HOST, MockHost, with_mock};
        let _rows = TestTracker::at(50);
        let m = with_mock(MockHost::default());
        let now = Instant::now();
        let guid = Guid { low: 0x1156_01, high: 7 };
        let mut p = Placer { release_mode: Some(true), ..Default::default() };
        // The game's entity sits 5 m under its base spot, moved there by `prop.offset`.
        world_prop(&mut p, 1, [8.0, 0.0, -5.0], guid, 0x1156, now);
        p.entries[0].spec.pos = [8.0, 0.0, 0.0];
        p.visual_offsets.insert(1, VisualOffset { owner: "maps".into(), pos: [0.0, 0.0, -5.0], rot: [0.0; 3], solid: None });
        index(&mut p);
        HOST.with_borrow_mut(|h| h.player_pos = [800.0, 0.0, 0.0]);
        look_with(&m, &mut p, now, &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert_eq!(p.entries[0].state, State::Released { guid, leaving: Some(now), row_free: true });
        look_with(&m, &mut p, now + CULL_GRACE + LOOK_EVERY, &[], |_, _| crate::own_models::SolidStatus::Ready);
        assert_eq!(p.pending_deletes.last().and_then(|d| d.expected), Some([8.0, 0.0, -5.0]));
        assert!(!p.visual_offsets.contains_key(&1), "a later prop.offset must apply to the next instance");
    }

    /// A released server prop at (300, 0, 0) that `prop.offset` moved 5 m down, and a waiting
    /// one of `waiting` at (20, 0, 0).
    fn moved_prop(waiting: u64, now: Instant) -> (Placer, Guid) {
        let guid = Guid { low: 0x1157_01, high: 7 };
        let mut p = Placer { release_mode: Some(true), ..Default::default() };
        world_prop(&mut p, 1, [300.0, 0.0, -5.0], guid, 0x1157, now);
        p.entries[0].spec.pos = [300.0, 0.0, 0.0];
        p.visual_offsets.insert(1, VisualOffset { owner: "maps".into(), pos: [0.0, 0.0, -5.0], rot: [0.0; 3], solid: None });
        let mut near = p.entries[0].spec;
        (near.model, near.pos) = (waiting, [20.0, 0.0, 0.0]);
        p.entries.push(Entry::new("maps".into(), Origin::ServerProp { id: 2 }, near));
        p.entries[1].state = State::Loading(now);
        index(&mut p);
        (p, guid)
    }

    #[test]
    fn a_moved_prop_the_server_changes_is_deleted_where_it_stands() {
        use native_harness::{MockHost, with_mock};
        let _m = with_mock(MockHost::default());
        let now = Instant::now();
        let (mut p, guid) = moved_prop(0x9999, now);
        let mut spec = p.entries[0].spec;
        spec.rotation = [0.0, 0.0, 90.0];
        p.set_server_prop(&p.entries[0].owner.clone(), 1, spec, now).unwrap();
        let del = p.pending_deletes.last().unwrap();
        assert_eq!((del.guid, del.expected), (guid, Some([300.0, 0.0, -5.0])));
        assert!(!p.visual_offsets.contains_key(&1), "the next object starts at the server's place");
    }

    #[test]
    fn a_moved_prop_is_cleaned_up_where_it_stands() {
        use native_harness::{MockHost, with_mock};
        let _m = with_mock(MockHost::default());
        let now = Instant::now();
        let (mut p, guid) = moved_prop(0x9999, now);
        let q = take_all_for_cleanup(&mut p, now);
        let del = q.deletes.iter().find(|d| d.guid == guid).unwrap();
        assert_eq!(del.expected, Some([300.0, 0.0, -5.0]));
    }

    #[test]
    fn a_moved_prop_making_room_is_found_where_it_stands() {
        use native_harness::{MockHost, with_mock};
        for waiting in [0x9999, 0x1157] {
            let _rows = TestTracker::at(50);
            let m = with_mock(MockHost::default());
            let now = Instant::now();
            let (mut p, guid) = moved_prop(waiting, now);
            let look = vec![0, 1];
            assert_eq!(evict_far_released(&m, &mut p, &look, ORIGIN, None, now, ROOMY, None, 1, &[]), 1, "{waiting:x}");
            assert_eq!(p.identity_rejects, 0);
            if waiting == 0x1157 {
                assert_eq!(p.entries[1].state.guid(), Some(guid), "moved to the nearer one");
            } else {
                assert_eq!(p.pending_deletes.last().unwrap().expected, Some([300.0, 0.0, -5.0]));
            }
            assert!(!p.visual_offsets.contains_key(&1));
        }
    }

    #[test]
    fn prop_offset_supports_shown_and_released_props_and_tracks_expected_pos() {
        use native_harness::{EntityInfo, HOST, MockHost, with_mock};
        let now = Instant::now();
        let model = 0xCAFE_9001u64;
        let base_pos = [10.0f32, 20.0, 30.0];
        let guid_shown = Guid { low: 901, high: 0 };
        let guid_rel = Guid { low: 902, high: 0 };
        let mut host = MockHost::default();
        host.entities.insert((guid_shown.low, guid_shown.high), EntityInfo::owned(model, base_pos));
        let mut rel_ent = EntityInfo::owned(model, [50.0, 20.0, 30.0]);
        rel_ent.belongs = false;
        host.entities.insert((guid_rel.low, guid_rel.high), rel_ent);
        let m = with_mock(host);

        // Reset global PLACER state for isolated deterministic test.
        with(|p| {
            *p = Placer::default();
            let s1 = Spec::new(model, [10.0, 20.0, 30.0], [0.0; 3], true, true, 150.0).unwrap();
            let s2 = Spec::new(model, [50.0, 20.0, 30.0], [0.0; 3], true, true, 150.0).unwrap();
            p.set_server_prop("fallout", 701, s1, now).unwrap();
            p.set_server_prop("fallout", 702, s2, now).unwrap();
            p.entries[0].state = State::Shown { guid: guid_shown, frozen: Some(true), solid: Some(true) };
            p.entries[1].state = State::Released { guid: guid_rel, leaving: None, row_free: true };
            p.server_dirty = true;
            ensure_server_idx(p);
        });

        // Reject invalid id and out-of-range offsets.
        assert!(set_prop_offset(&m, "fallout", 0, Some(([0.0; 3], [0.0; 3], None))).is_err());
        assert!(set_prop_offset(&m, "fallout", 701, Some(([201.0, 0.0, 0.0], [0.0; 3], None))).is_err());
        assert!(set_prop_offset(&m, "fallout", 701, Some(([0.0; 3], [3601.0, 0.0, 0.0], None))).is_err());

        // Move + rotate + toggle solid on State::Shown prop.
        assert_eq!(set_prop_offset(&m, "fallout", 701, Some(([0.0, 0.0, -2.0], [3.0, -3.0, 0.0], Some(false)))), Ok(true));
        HOST.with_borrow(|h| {
            assert!(h.calls.contains(&n::SET_ENTITY_COORDS_NO_OFFSET));
            assert!(h.calls.contains(&n::SET_ENTITY_ROTATION));
            assert!(h.calls.contains(&n::SET_ENTITY_COLLISION));
        });
        with(|p| {
            let off = p.visual_offsets.get(&701).expect("offset committed");
            assert_eq!(off.pos, [0.0, 0.0, -2.0]);
            assert_eq!(off.rot, [3.0, -3.0, 0.0]);
            assert_eq!(off.solid, Some(false));
        });
        HOST.with_borrow_mut(|h| h.calls.clear());
        // Identical repeat is a no-op with zero native calls.
        assert_eq!(set_prop_offset(&m, "fallout", 701, Some(([0.0, 0.0, -2.0], [3.0, -3.0, 0.0], Some(false)))), Ok(true));
        assert!(HOST.with_borrow(|h| h.calls.is_empty()));

        // Move State::Released prop (belongs == false) using release_identity.
        assert_eq!(set_prop_offset(&m, "fallout", 702, Some(([0.0, 0.0, -10.0], [45.0, 0.0, 0.0], Some(false)))), Ok(true));
        HOST.with_borrow(|h| {
            assert!(h.calls.contains(&n::SET_ENTITY_COORDS_NO_OFFSET));
            assert!(h.calls.contains(&n::SET_ENTITY_ROTATION));
            assert!(h.calls.contains(&n::SET_ENTITY_COLLISION));
        });

        // Removing the dropped State::Released prop preserves its offset pos in pd.expected.
        with(|p| {
            assert!(p.remove_server_prop(702, now));
            assert_eq!(p.pending_deletes.last().and_then(|d| d.expected), Some([50.0, 20.0, 20.0]));
            assert!(!p.visual_offsets.contains_key(&702));
        });

        // Clearing another resource's offsets leaves fallout's offset intact; clearing fallout restores it.
        HOST.with_borrow_mut(|h| h.calls.clear());
        clear_prop_offsets(&m, "other");
        assert!(HOST.with_borrow(|h| h.calls.is_empty()));
        with(|p| assert!(p.visual_offsets.contains_key(&701)));
        // Another resource can neither take fallout's offset over nor clear it.
        assert_eq!(set_prop_offset(&m, "other", 701, Some(([0.0, 0.0, 5.0], [0.0; 3], Some(true)))), Ok(false));
        assert_eq!(set_prop_offset(&m, "other", 701, None), Ok(false));
        assert!(HOST.with_borrow(|h| h.calls.is_empty()));
        with(|p| {
            let off = p.visual_offsets.get(&701).expect("still fallout's");
            assert_eq!((off.owner.as_str(), off.pos, off.solid), ("fallout", [0.0, 0.0, -2.0], Some(false)));
        });
        clear_prop_offsets(&m, "fallout");
        HOST.with_borrow(|h| {
            assert!(h.calls.contains(&n::SET_ENTITY_COORDS_NO_OFFSET));
            assert!(h.calls.contains(&n::SET_ENTITY_ROTATION));
            assert!(h.calls.contains(&n::SET_ENTITY_COLLISION));
        });
        // Once fallout cleared its offset, another resource may set its own.
        assert_eq!(set_prop_offset(&m, "other", 701, Some(([0.0, 0.0, 5.0], [0.0; 3], None))), Ok(true));
        with(|p| assert_eq!(p.visual_offsets.get(&701).map(|v| v.owner.as_str()), Some("other")));
        clear_prop_offsets(&m, "other");
        with(|p| {
            assert!(p.visual_offsets.is_empty());
            *p = Placer::default();
        });
    }
}
