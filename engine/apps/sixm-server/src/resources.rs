//! The server's resources: what makes its game, like FiveM's. A resource
//! is a folder in `--resources` (default `resources/`) with a
//! `resource.toml`:
//!
//! ```toml
//! description = "Text chat"
//! version = "1.0"
//! server_scripts = ["server.luau"]   # run here
//! client_scripts = ["client.luau"]   # sent to every player and run in their game
//! files = ["colours.json"]           # more files for the client scripts (`files.read`)
//! ```
//!
//! Every resource in the folder starts with the server (in name order;
//! `autostart = false` keeps one off). The console starts, stops and
//! restarts them (`resources`, `start <name>`, `stop <name>`, `restart
//! <name>`, `refresh` to look for new ones); a restart sends players the
//! new client scripts at once.
//!
//! Server scripts run in `sixm-script`'s sandbox (no files, no network, a
//! time and memory limit) on a thread of their own, with these besides the
//! common ones (`docs/resources.md` has them all):
//! - `net.emit(target, name, ...)`: an event to player `target`'s client
//!   scripts (-1: everyone's);
//! - `net.limit(name, count, ms)`: each player may send event `name` at
//!   most `count` times in any `ms`; more are dropped and the resources
//!   hear `net_limited(player, name)` ([`event_limits`]);
//! - `players()`, `player(id)` (`{id, name, key, pos}`), `notice(id, text)`,
//!   `kick(id, reason)`, `is_admin(id)` (the console, id 0, is);
//! - `store.get(key)`, `store.set(key, value)`: kept between runs.
//! - `player_data.set(id, key, value)`, `player_data.get(id, key)`,
//!   `player_data.private(id, key, on)`: values on a player that every
//!   game gets, or only the player's own for a private key ([`player_data`]);
//! - `entity_data.set(obj, key, value)`, `entity_data.get(obj, key)`:
//!   values on a shared object (a car's owner, keys, fuel) that every game
//!   gets, gone with the object ([`entity_data`]);
//! - `props.attach(id, model, bone, offset, rotation)`, `props.detach(prop)`:
//!   an object hung on a bone of a player, seen by every game ([`props`]);
//! - `set_zone(id, n)`: moves a player to zone `n`, a separate copy of the
//!   world (players and cars are seen only within one); `player(id).zone`;
//! - `set_join_zone(n, own)`: new players start in zone `n` (`n` + their
//!   number with `own`), not zone 0; false if `own` finds no zone free. One
//!   setting for the server, held by the last resource to set it and given
//!   up when that resource stops; 0 is the default. A player coming back
//!   keeps their zone;
//! - `set_zone_ambient(n, on)`: whether the games in zone `n` share their
//!   own people, traffic and parked cars with each other (they do until
//!   told otherwise); off, a zone shows only what players and scripts put
//!   there, as a race's track wants;
//! - `set_object_zone(obj, n)`: moves a shared car to zone `n`, where a player
//!   there runs it, or the first who comes; false for no such car;
//! - `set_zone_lockdown(n, mode)`: what the games in zone `n` may make:
//!   `"inactive"` anything, `"relaxed"` their own people and cars but none a
//!   tool or script in them spawns, `"strict"` nothing. The server refuses
//!   the rest. False for another word. `zone_lockdown(n)` is the mode now;
//! - `world.get()`, `world.set_time("21:30")`, `world.set_minute_ms(ms)`,
//!   `world.set_weather(name, instant)`: the time and weather, for everyone;
//! - `station.set(name, url, volume)`, `station.clear()`, `station.get()`:
//!   the server's own radio station (`crate::station`);
//! - `commands()`: every resource's commands (`{name, help, restricted,
//!   resource, usage, details}`), for suggestions and `/help <command>`;
//! - `execute(line)`: runs a command as the console;
//! - `permission.allowed(id, object)`, `permission.principal_allowed(principal,
//!   object)`: `permissions.txt`'s answer ([`crate::permissions`]);
//! - `emit(name, ...)` reaches every resource (after the running handler);
//! - events `player_joined(player)`, `player_left(player, reason)`,
//!   `player_died(player, death)`, `player_respawned(player)`,
//!   `player_fired(player, shot)`,
//!   `resource_started(name)`, and `impact(from, impact)` when a player hits,
//!   shoots or shoves someone else's entity (returning `false` cancels it),
//!   and `command(from, name, args)` when a player runs a command (`return
//!   false, "why"` refuses it, and they are shown why; the console is never
//!   asked).
//!
//! A command line from a player (`/name args` they typed that no client
//! script took) runs the resource command `name` with the player as the
//! source; a `restricted` one only for the console and admins
//! (`admins.txt`, `--admin <key>` or the console's `admin add`: a player's
//! public key, or on a server that requires Fluxer their account,
//! `fluxer:<id>`), and for whoever `permissions.txt` allows
//! `command.<name>`.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use larp_net::server::{Handle, Held, Joining, Scripts, Shot, Target, VOICE_RESOURCE, VoiceHow, VoicePolicy, VoiceRoute};
use larp_net::{Bundle, Impact, PlayerInfo};
use mlua::{Lua, LuaSerdeExt, Value, Variadic};
use serde::Deserialize;
use sixm_script::{Json, Limits, Vm, to_json};

mod fivem;
pub(crate) mod folders;
mod maps;
mod models;
mod names;

mod registry;
mod places;
mod scope;
mod seats;
mod spawns;
mod areas;
mod projection;
mod doors;
mod props;
mod player_data;
mod entity_data;
mod state_asks;
mod fuel_follow;
mod event_limits;
mod world_systems;
mod npcs;
mod spectate;
mod attached;
mod player_attach;
mod targets;
mod connecting;
mod world_cars;
mod fire;
mod world_peds;
mod world_file;
mod roads;
mod minimap;
mod down;
mod lent;
mod parts;
mod explosions;
mod drain;

#[derive(Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
struct Manifest {
    #[serde(default)]
    stream: bool,
    #[serde(default)]
    stream_required: bool,
    #[serde(default)]
    description: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    server_scripts: Vec<String>,
    #[serde(default)]
    client_scripts: Vec<String>,
    #[serde(default)]
    files: Vec<String>,
    #[serde(default)]
    maps: Vec<String>,
    #[serde(default)]
    models: Vec<String>,
    /// Its pictures that area resources beside it may wear (`"@town/models/walls.png"`): sent
    /// once, however many wear them ([`lent`]). Nothing else of it can be named from outside.
    #[serde(default)]
    pictures: Vec<String>,
    /// This server runs on another map: its world file ([`sixm_script::world_file`]).
    #[serde(default)]
    world: Option<String>,
    /// The roads of its map ([`roads`]).
    #[serde(default)]
    roads: Option<String>,
    /// The players' minimap where this resource's map is ([`sixm_script::minimap`]).
    #[serde(default)]
    minimap: Option<String>,
    #[serde(default)]
    ui_page: Option<String>,
    #[serde(default = "yes")]
    autostart: bool,
    #[serde(default)]
    dependencies: Vec<String>,
    #[serde(default)]
    voice: Option<VoiceManifest>,
    /// `false`: no wanted levels while this resource runs, for everyone,
    /// whatever server.toml says. `true` (or no line) leaves it to the host.
    #[serde(default)]
    wanted: Option<bool>,
    /// The language its words fall back to (`locales/<code>.json`); `en` if none.
    #[serde(default)]
    default_locale: Option<String>,
    /// An area resource: only maps and named models. Games take it only while the player is
    /// near its map ([`sixm_script::content::Area`], worked out from the maps), so a server may run
    /// any number of them: each game takes the nearest ones its room allows.
    #[serde(default)]
    area: bool,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct VoiceManifest { whisper_m: f32, normal_m: f32, shout_m: f32 }

impl Manifest {
    /// Its default language, checked: `en` when it names none.
    fn default_locale(&self) -> Result<String, String> {
        match &self.default_locale {
            None => Ok(sixm_script::locale::FALLBACK.into()),
            Some(code) => sixm_script::locale::normalize(code)
                .ok_or_else(|| format!("default_locale: `{code}` is no language code (as en, fr or pt-BR)")),
        }
    }

    fn voice_policy(&self, name: &str) -> Result<Option<VoicePolicy>, String> {
        match (name == VOICE_RESOURCE, &self.voice) {
            (true, Some(v)) if !self.client_scripts.is_empty() => {
                VoicePolicy::new(v.whisper_m, v.normal_m, v.shout_m).map(Some)
                    .ok_or_else(|| "voice distances must be ordered and between 1 and 120 m".into())
            }
            (true, _) => Err("voice needs a [voice] policy and a client script".into()),
            (false, Some(_)) => Err("[voice] is reserved for the voice resource".into()),
            (false, None) => Ok(None),
        }
    }
}

/// How many characters of a handler's reason for refusing a command the player is shown.
const MOST_REASON: usize = 200;

#[derive(Default)]
struct RefusalLog {
    since: Option<Instant>,
    logged: u8,
    suppressed: u64,
}
impl RefusalLog {
    fn note(&mut self, now: Instant) -> (bool, u64) {
        let mut summary = 0;
        if self.since.is_none_or(|start| now.saturating_duration_since(start) >= Duration::from_secs(1)) {
            self.since = Some(now);
            self.logged = 0;
            summary = std::mem::take(&mut self.suppressed);
        }
        let allowed = self.logged < 8;
        if allowed {
            self.logged += 1;
        } else {
            self.suppressed = self.suppressed.saturating_add(1);
        }
        (allowed, summary)
    }
}

fn refusal_text(s: &str, max: usize) -> String {
    larp_net::one_line(s).take(max).collect()
}

fn yes() -> bool {
    true
}

/// Player-originated work retained for the resource thread, including a
/// fixed charge for each queue entry's allocation and channel bookkeeping.
const PLAYER_QUEUE_BYTES: usize = 4 * 1024 * 1024;
const PLAYER_QUEUE_ITEM_BYTES: usize = 256;

// Verified players keep their numeric id across reconnects. A guest can
// get a new number, so also bound all guest work together. Never refund
// on leave: the channel can still own items from the old connection.
const PLAYER_SHARE: usize = 256 * 1024;
const GUEST_QUEUE_BYTES: usize = PLAYER_QUEUE_BYTES / 2;
// Keep the final 256 KiB (128 KiB in the guest pool) for small first
// items from players with no pending work. This is admission, not priority.
const FIRST_ITEM: usize = 1024;
const FIRST_RESERVE: usize = 256 * 1024;

#[derive(Default)]
struct Charges {
    total: usize,
    guests: HashSet<u32>,
    guest_bytes: usize,
    players: BTreeMap<u32, usize>,
    warned: BTreeMap<u32, Instant>,
}

struct PlayerQueueBudget {
    charges: Mutex<Charges>,
    warnings: mpsc::SyncSender<u32>,
}

impl PlayerQueueBudget {
    fn new() -> (Arc<Self>, mpsc::Receiver<u32>) {
        let (warnings, rx) = mpsc::sync_channel(256);
        (Arc::new(Self { charges: Mutex::default(), warnings }), rx)
    }

    fn charges(&self) -> std::sync::MutexGuard<'_, Charges> {
        self.charges.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn reserve(self: &Arc<Self>, from: u32, bytes: usize) -> Option<PlayerQueuePermit> {
        let bytes = bytes.max(PLAYER_QUEUE_ITEM_BYTES);
        let mut c = self.charges();
        let used = c.players.get(&from).copied().unwrap_or_default();
        let guest = c.guests.contains(&from);
        let spare = if used == 0 && bytes <= FIRST_ITEM { 0 } else { FIRST_RESERVE };
        if bytes > PLAYER_SHARE - used || bytes > (PLAYER_QUEUE_BYTES - spare).saturating_sub(c.total)
            || (guest && bytes > (GUEST_QUEUE_BYTES - spare / 2).saturating_sub(c.guest_bytes))
        {
            let now = Instant::now();
            if c.warned.get(&from).is_none_or(|at| now.duration_since(*at) >= UNKNOWN_EVENT_LOG_WINDOW) {
                // Never let diagnostic traffic build another unbounded queue.
                if c.warned.len() >= 1024 {
                    c.warned.retain(|_, at| now.duration_since(*at) < UNKNOWN_EVENT_LOG_WINDOW);
                }
                if c.warned.len() < 1024 {
                    c.warned.insert(from, now);
                    let _ = self.warnings.try_send(from);
                }
            }
            return None;
        }
        c.total += bytes;
        if guest { c.guest_bytes += bytes; }
        c.players.insert(from, used + bytes);
        Some(PlayerQueuePermit { budget: self.clone(), from, guest, bytes })
    }
}

struct PlayerQueuePermit {
    budget: Arc<PlayerQueueBudget>,
    from: u32,
    guest: bool,
    bytes: usize,
}

impl Drop for PlayerQueuePermit {
    fn drop(&mut self) {
        let mut c = self.budget.charges();
        c.total -= self.bytes;
        if self.guest { c.guest_bytes -= self.bytes; }
        if let Some(used) = c.players.get_mut(&self.from) {
            *used -= self.bytes;
            if *used == 0 { c.players.remove(&self.from); }
        }
    }
}

fn event_queue_bytes(name: &str, args: &[Json]) -> usize {
    PLAYER_QUEUE_ITEM_BYTES
        .saturating_add(name.len())
        .saturating_add(serde_json::to_vec(args).map_or(PLAYER_QUEUE_BYTES, |body| body.len()))
}

const UNKNOWN_EVENT_LOG_BURST: u8 = 3;
const UNKNOWN_EVENT_LOG_WINDOW: Duration = Duration::from_secs(5);

struct UnknownEventLog {
    at: Instant,
    left: u8,
    dropped: u32,
}

impl UnknownEventLog {
    fn new(now: Instant) -> Self {
        Self { at: now, left: UNKNOWN_EVENT_LOG_BURST, dropped: 0 }
    }

    /// Whether to log this name, and how many names the previous window omitted.
    fn sample(&mut self, now: Instant) -> (bool, Option<u32>) {
        let summary = if now.duration_since(self.at) >= UNKNOWN_EVENT_LOG_WINDOW {
            let dropped = (self.dropped > 0).then_some(self.dropped);
            self.at = now;
            self.left = UNKNOWN_EVENT_LOG_BURST;
            self.dropped = 0;
            dropped
        } else {
            None
        };
        if self.left > 0 {
            self.left -= 1;
            (true, summary)
        } else {
            self.dropped = self.dropped.saturating_add(1);
            (false, summary)
        }
    }
}

fn log_event_name(name: &str) -> String {
    format!("{name:?}")
}

/// What reaches the scripts' thread.
enum In {
    /// Something is ready for a script: an answer or a message.
    Wake,
    /// A player is in; the join attempt the resources were asked about, if any.
    Joined(PlayerInfo, Option<u32>),
    /// A join attempt the resources were asked about ended without the player.
    ConnectEnded(u32),
    Left(PlayerInfo, &'static str),
    Died { player: PlayerInfo, killer: Option<u32>, weapon: u64 },
    Respawned(PlayerInfo),
    /// A player's game says they fired.
    Fired { player: PlayerInfo, shot: Shot, _queued: PlayerQueuePermit },
    WantedChanged {
        player: PlayerInfo,
        level: u8,
        previous: u8,
        _queued: PlayerQueuePermit,
    },
    /// Bounded O(1)-per-player coalesced wanted reconciliation queued when
    /// `player_queue` is full so committed wanted edges are never lost.
    WantedReconcile(Arc<Mutex<Option<CoalescedWanted>>>),
    /// Atomic accepted arrest batch (`pre_bust` + `player_busted` + clear to 0).
    Arrest {
        player: PlayerInfo,
        pre_bust: Option<(u8, u8)>,
        pos: [f32; 3],
        wanted: u8,
        previous: u8,
        _queued: Option<PlayerQueuePermit>,
    },
    Busted {
        player: PlayerInfo,
        pos: [f32; 3],
        wanted: u8,
        _queued: Option<PlayerQueuePermit>,
    },
    PedKilled {
        player: PlayerInfo,
        model: u64,
        weapon: u64,
        pos: [f32; 3],
        is_law: bool,
        _queued: PlayerQueuePermit,
    },
    ShopRobbery {
        player: PlayerInfo,
        news: larp_net::server::ShopRobbery,
        _queued: PlayerQueuePermit,
    },
    Event {
        from: u32,
        name: String,
        args: Vec<Json>,
        _queued: PlayerQueuePermit,
    },
    Command {
        from: u32,
        session: u64,
        queued: Instant,
        line: String,
        _queued: PlayerQueuePermit,
    },
    /// A console line, and where its answer goes.
    Console(String, Instant, mpsc::Sender<String>),
    /// Answered once everything sent before it has been handled.
    Settle(mpsc::Sender<()>),
    /// An event of the server's own for every resource, and where to say it was heard.
    Announce(String, Vec<Json>, mpsc::Sender<()>),
    /// An impact for the resources to pass or cancel, and where the verdict goes.
    Impact {
        from: u32,
        impact: Impact,
        verdict: tokio::sync::oneshot::Sender<bool>,
        _queued: PlayerQueuePermit,
    },
    /// A player's blast, checked: the resources say whether the others see it.
    Explosion {
        from: u32,
        blast: larp_net::blast::Blast,
        verdict: tokio::sync::oneshot::Sender<bool>,
        _queued: PlayerQueuePermit,
    },
    /// A player is joining: the resources say whether they come in.
    Connecting { who: Joining, verdict: connecting::Verdict, _queued: connecting::Queued },
}

struct CoalescedWanted {
    player: PlayerInfo,
    previous: u8,
    level: u8,
}

/// The server's side of [`Scripts`]: hands everything to the scripts'
/// thread.
struct ToThread {
    tx: mpsc::Sender<In>,
    player_queue: Arc<PlayerQueueBudget>,
    /// One active tail reconciliation slot per player when `wanted_changed`
    /// hits the player queue budget, keeping memory O(1) per player while
    /// reconciling final committed wanted state in FIFO channel order.
    pending_wanted: Mutex<BTreeMap<u32, Arc<Mutex<Option<CoalescedWanted>>>>>,
    /// Joining players queued for the scripts' thread, until it takes them.
    connecting: connecting::Queue,
    /// The join attempts sent to the scripts' thread, until they end: only
    /// their end is told there.
    admitted: Mutex<std::collections::BTreeSet<u32>>,
}

impl Scripts for ToThread {
    fn connecting(&self, who: Joining, verdict: connecting::Verdict) {
        // Held until the thread takes it, whether or not the game still
        // waits: a thread that falls behind can't pile up joins.
        let Some(queued) = self.connecting.enter() else {
            let _ = verdict.send(Err(connecting::BUSY.into()));
            return;
        };
        self.admitted.lock().unwrap_or_else(|e| e.into_inner()).insert(who.attempt);
        // A closed thread drops the verdict, which lets the player in:
        // nothing runs to object.
        let _ = self.tx.send(In::Connecting { who, verdict, _queued: queued });
    }
    fn joined_after(&self, player: &PlayerInfo, attempt: Option<u32>) {
        if player.is_guest() { self.player_queue.charges().guests.insert(player.id); }
        let attempt = attempt.filter(|n| self.admitted.lock().unwrap_or_else(|e| e.into_inner()).remove(n));
        let _ = self.tx.send(In::Joined(player.clone(), attempt));
    }
    fn connect_ended(&self, attempt: u32) {
        // One the thread never had (turned away at its queue): nothing to tell.
        if self.admitted.lock().unwrap_or_else(|e| e.into_inner()).remove(&attempt) {
            let _ = self.tx.send(In::ConnectEnded(attempt));
        }
    }
    fn joined(&self, player: &PlayerInfo) {
        self.joined_after(player, None);
    }
    fn left(&self, player: &PlayerInfo, reason: &'static str) {
        self.player_queue.charges().guests.remove(&player.id);
        let mut pending = self.pending_wanted.lock().unwrap_or_else(|e| e.into_inner());
        pending.remove(&player.id);
        let _ = self.tx.send(In::Left(player.clone(), reason));
    }
    fn died(&self, player: &PlayerInfo, killer: Option<u32>, weapon: u64) {
        let _ = self.tx.send(In::Died { player: player.clone(), killer, weapon });
    }
    fn respawned(&self, player: &PlayerInfo) {
        let _ = self.tx.send(In::Respawned(player.clone()));
    }
    fn fired(&self, player: &PlayerInfo, shot: Shot) {
        // A shot over the player's budget is left out: the next one tells it.
        let Some(queued) = self.player_queue.reserve(player.id, PLAYER_QUEUE_ITEM_BYTES) else {
            return;
        };
        let _ = self.tx.send(In::Fired { player: player.clone(), shot, _queued: queued });
    }
    fn wanted_changed(&self, player: &PlayerInfo, level: u8, previous: u8) {
        if let Some(queued) = self
            .player_queue
            .reserve(player.id, PLAYER_QUEUE_ITEM_BYTES)
        {
            // Seal any prior coalesced slot before sending so it stays strictly
            // ahead of this admitted edge in channel order.
            let mut pending = self.pending_wanted.lock().unwrap_or_else(|e| e.into_inner());
            pending.remove(&player.id);
            let _ = self.tx.send(In::WantedChanged {
                player: player.clone(),
                level,
                previous,
                _queued: queued,
            });
            return;
        }
        // Budget full: coalesce into at most one tail reconciliation slot per
        // player so queue memory stays bounded while final state never drifts.
        let mut pending = self.pending_wanted.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = pending.get(&player.id) {
            let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(coalesced) = guard.as_mut() {
                coalesced.player = player.clone();
                coalesced.level = level;
                return;
            }
        }
        let slot = Arc::new(Mutex::new(Some(CoalescedWanted {
            player: player.clone(),
            previous,
            level,
        })));
        pending.insert(player.id, slot.clone());
        let _ = self.tx.send(In::WantedReconcile(slot));
    }
    fn arrest(
        &self,
        player: &PlayerInfo,
        pre_bust: Option<(u8, u8)>,
        pos: [f32; 3],
        wanted: u8,
        previous: u8,
    ) {
        // Charge the player budget when room exists, but keep the entire
        // accepted arrest batch together (never drop or split it; larp-net
        // already bounds accepted arrests via BUSTED_COOLDOWN).
        let queued = self
            .player_queue
            .reserve(player.id, PLAYER_QUEUE_ITEM_BYTES);
        let mut pending = self.pending_wanted.lock().unwrap_or_else(|e| e.into_inner());
        pending.remove(&player.id);
        let _ = self.tx.send(In::Arrest {
            player: player.clone(),
            pre_bust,
            pos,
            wanted,
            previous,
            _queued: queued,
        });
    }
    fn busted(&self, player: &PlayerInfo, pos: [f32; 3], wanted: u8) {
        let queued = self
            .player_queue
            .reserve(player.id, PLAYER_QUEUE_ITEM_BYTES);
        let mut pending = self.pending_wanted.lock().unwrap_or_else(|e| e.into_inner());
        pending.remove(&player.id);
        let _ = self.tx.send(In::Busted {
            player: player.clone(),
            pos,
            wanted,
            _queued: queued,
        });
    }
    fn ped_killed(
        &self,
        player: &PlayerInfo,
        model: u64,
        weapon: u64,
        pos: [f32; 3],
        is_law: bool,
    ) {
        let Some(queued) = self
            .player_queue
            .reserve(player.id, PLAYER_QUEUE_ITEM_BYTES)
        else {
            return;
        };
        let _ = self.tx.send(In::PedKilled {
            player: player.clone(),
            model,
            weapon,
            pos,
            is_law,
            _queued: queued,
        });
    }
    fn shop_robbery(&self, player: &PlayerInfo, news: larp_net::server::ShopRobbery) {
        let Some(queued) = self.player_queue.reserve(player.id, PLAYER_QUEUE_ITEM_BYTES) else {
            return;
        };
        let _ = self.tx.send(In::ShopRobbery { player: player.clone(), news, _queued: queued });
    }
    fn event(&self, from: u32, name: String, args: Vec<Json>) {
        let Some(queued) = self.player_queue.reserve(from, event_queue_bytes(&name, &args)) else {
            return;
        };
        let _ = self.tx.send(In::Event { from, name, args, _queued: queued });
    }
    fn command(&self, _from: u32, _line: String) {} // Require a connection on player commands.
    fn session_command(&self, from: u32, session: u64, line: String) {
        let Some(queued) = self
            .player_queue
            .reserve(from, PLAYER_QUEUE_ITEM_BYTES.saturating_add(line.len()))
        else {
            return;
        };
        let _ = self.tx.send(In::Command { from, session, queued: Instant::now(), line, _queued: queued });
    }
    fn impact(&self, from: u32, impact: Impact, verdict: tokio::sync::oneshot::Sender<bool>) {
        // A full queue is not a vote to allow the impact.
        let Some(queued) = self.player_queue.reserve(from, PLAYER_QUEUE_ITEM_BYTES) else {
            let _ = verdict.send(false);
            return;
        };
        let _ = self.tx.send(In::Impact { from, impact, verdict, _queued: queued });
    }
    fn explosion(&self, from: u32, blast: larp_net::blast::Blast, verdict: tokio::sync::oneshot::Sender<bool>) {
        // A full queue is not a vote to show it.
        let Some(queued) = self.player_queue.reserve(from, PLAYER_QUEUE_ITEM_BYTES) else {
            let _ = verdict.send(false);
            return;
        };
        let _ = self.tx.send(In::Explosion { from, blast, verdict, _queued: queued });
    }
}

/// The players' keys that may run restricted commands, shared with the
/// console (which adds and removes them while the server runs).
pub type Admins = Arc<RwLock<HashSet<String>>>;

/// Whether the player with `key` (and Fluxer account `fluxer`, where this
/// server requires Fluxer) is an admin.
pub fn admin_key(admins: &Admins, key: &str, fluxer: Option<&larp_net::fluxer::Account>) -> bool {
    larp_net::server::is_admin(&admins.read().unwrap_or_else(|e| e.into_inner()), key, fluxer)
}

/// Whether the player with `key` (and Fluxer account `fluxer`) may `object`
/// by `permissions.txt`, an admin being in `group.admin`.
pub fn player_allowed(permissions: &crate::permissions::Shared, admins: &Admins, key: &str, fluxer: Option<&larp_net::fluxer::Account>, object: &str) -> bool {
    let admin = admin_key(admins, key, fluxer);
    let p = permissions.read().unwrap_or_else(|e| e.into_inner());
    p.allowed(&p.principals(&crate::permissions::identifiers(key, fluxer), admin), object)
}

/// The command whose permission lets a player do moderation `action`
/// (`/kick list` is kick's), if a permission can.
fn moderation_command(action: &str) -> Option<&str> {
    match action {
        "kick" | "confirm" | "list" => Some("kick"),
        "ban" | "bans" | "unban" | "whitelist" => Some(action),
        _ => None,
    }
}

/// The data folder of the resources in `dir`. Tests run the shipped ones too: their databases
/// don't belong in the source folder.
fn data_beside(dir: &Path) -> PathBuf {
    if cfg!(test) && dir == Path::new(env!("CARGO_MANIFEST_DIR")).join("resources") {
        return std::env::temp_dir().join(format!("sixm-test-data-{}", std::process::id()));
    }
    dir.join("../data")
}

/// The resources' thread, for the console.
pub struct Resources {
    tx: mpsc::Sender<In>,
}

impl Resources {
    /// Loads the resources in `dir` and starts their thread; the server
    /// tells it of players from now on.
    pub fn start(server: &larp_net::server::Server, dir: PathBuf, admins: Admins, log: impl Fn(String) + Send + 'static) -> Resources {
        Self::configured(
            crate::database::Engine::new(data_beside(&dir), Default::default()),
            Default::default(),
            server,
            dir,
            admins,
            Default::default(),
            false,
            log,
        )
    }
    pub fn configured(
        db: crate::database::Engine,
        net: crate::network::Engine,
        server: &larp_net::server::Server,
        dir: PathBuf,
        admins: Admins,
        settings: (crate::config::AdminTag, crate::config::Convars),
        online: bool,
        log: impl Fn(String) + Send + 'static,
    ) -> Resources {
        Self::with_permissions(db, net, server, dir, (admins, Default::default()), settings, online, log)
    }

    /// As [`Resources::configured`], with `permissions.txt`'s rules: in
    /// force before the first resource starts.
    pub fn with_permissions(
        db: crate::database::Engine,
        net: crate::network::Engine,
        server: &larp_net::server::Server,
        dir: PathBuf,
        (admins, permissions): (Admins, crate::permissions::Shared),
        (admin_tag, convars): (crate::config::AdminTag, crate::config::Convars),
        online: bool,
        log: impl Fn(String) + Send + 'static,
    ) -> Resources {
        let (tx, rx) = mpsc::channel();
        // An answer or a message that is ready wakes the thread.
        let woken = (Woken::default(), Woken::default());
        db.wake().set(woken.0.waker(&tx));
        net.wake().set(woken.1.waker(&tx));
        let (player_queue, warnings) = PlayerQueueBudget::new();
        server.set_scripts(Arc::new(ToThread {
            tx: tx.clone(),
            player_queue,
            pending_wanted: Mutex::default(),
            connecting: Default::default(),
            admitted: Default::default(),
        }));
        let handle = server.handle();
        std::thread::Builder::new()
            .name("sixm-resources".into())
            .spawn(move || {
                let mut host = Host::new(
                    db,
                    net,
                    handle,
                    dir,
                    admins,
                    (admin_tag, convars),
                    online,
                    Box::new(log),
                );
                host.permissions = permissions;
                host.run(rx, warnings, woken)
            })
            .expect("the resources' thread");
        Resources { tx }
    }

    /// Runs a console line that is not the server's own (resources, start,
    /// a resource's command). Waits for the answer (at most 2 s).
    pub fn console(&self, line: &str) -> String {
        let (tx, rx) = mpsc::channel();
        if self.tx.send(In::Console(line.to_owned(), Instant::now(), tx)).is_err() {
            return "the resources' thread is gone".into();
        }
        rx.recv_timeout(Duration::from_secs(2)).unwrap_or_else(|_| "(no answer)".into())
    }

    /// Raises `event` with `args` in every resource, as the server's own: a
    /// FiveM resource hears it with `AddEventHandler`. Waits until they have
    /// handled it, at most `within`, and says whether they did.
    pub fn announce(&self, event: &str, args: Vec<Json>, within: Duration) -> bool {
        let (tx, rx) = mpsc::channel();
        self.tx.send(In::Announce(event.to_owned(), args, tx)).is_ok() && rx.recv_timeout(within).is_ok()
    }

    /// Waits until the resources have handled all they were told so far, such
    /// as `player_left`: what they store in it is asked for by then.
    pub fn settle(&self, within: Duration) -> bool {
        let (tx, rx) = mpsc::channel();
        self.tx.send(In::Settle(tx)).is_ok() && rx.recv_timeout(within).is_ok()
    }
}

/// What scripts asked for that needs every resource: done after the call.
enum Later {
    Local(String, Vec<Json>),
    /// An event for every resource but the one it came from, which had it.
    Others(String, String, Vec<Json>),
    Execute(String),
}

// One token per load, including server-only resources and failed starts.
struct Cars(Handle, Arc<()>);
impl Drop for Cars {
    fn drop(&mut self) {
        self.0.stop_cars(&self.1);
        self.0.stop_world_peds(&self.1);
        self.0.stop_world_cars(&self.1);
        self.0.stop_join_zone(&self.1);
        self.0.stop_spectators(&self.1);
        self.0.stop_anticheat_exempt(&self.1);
    }
}

struct Running {
    /// The roads it brought and the traffic on them.
    _roads: Option<roads::Kept>,
    db: crate::database::Session,
    /// Its web requests: called off when it stops.
    net: crate::network::Session,
    lease: registry::Lease,
    _cars: Cars,
    vm: std::rc::Rc<Vm>,
    manifest: Manifest,
    has_client: bool,
    /// Its named models' donors (name -> key), from its bundle.
    picks: BTreeMap<String, u64>,
    /// The world file it gives, if any ([`world_file`]).
    world_file: Option<Arc<sixm_script::world_file::World>>,
    /// This running copy's number, for what it holds in [`Host::limits`].
    owner: u64,
    /// Its folder as it started: the host may have moved it since.
    dir: PathBuf,
    /// Its scripts' time per second, for `resources`.
    load: std::cell::Cell<sixm_script::Load>,
}

struct Host {
    doors: std::rc::Rc<std::cell::RefCell<doors::Doors>>,
    props: std::rc::Rc<std::cell::RefCell<props::Props>>,
    online: bool,
    db: crate::database::Engine,
    net: crate::network::Engine,
    session: std::rc::Rc<std::cell::Cell<Option<(Option<u64>, Instant)>>>,
    handle: Handle,
    dir: PathBuf,
    admins: Admins,
    /// `permissions.txt`: who may what beyond the admins (none in tests).
    permissions: crate::permissions::Shared,
    /// `[admin_tag]`, for the chat resource (`chat.admin_tag()`).
    admin_tag: crate::config::AdminTag,
    /// `[convars]` and `[convars_players]`, for `GetConvar`: both to the
    /// server's scripts, only `[convars_players]` in each client's copy.
    convars: crate::config::Convars,
    log: Arc<dyn Fn(String) + Send>,
    world: registry::World,
    projection: projection::Projection,
    places: places::Sampler,
    scope: scope::Scope,
    seats: seats::Seats,
    spawns: spawns::Spawns,
    owners: spawns::Owners,
    running: BTreeMap<String, Running>,
    /// The running parts of big maps, which have no scripts: nothing here takes a turn for them.
    map_parts: BTreeMap<String, parts::Part>,
    /// The pictures the running resources lend them.
    lending: Arc<lent::Lending>,
    unknown_events: BTreeMap<u32, UnknownEventLog>,
    /// The running resources, for `call` between them.
    calls: sixm_script::Calls,
    later: std::rc::Rc<std::cell::RefCell<Vec<Later>>>,
    /// Every resource's commands, kept for `commands()`, with the resource
    /// each is from.
    commands: std::rc::Rc<std::cell::RefCell<Vec<(sixm_script::CommandInfo, String)>>>,
    refusal_log: std::cell::RefCell<RefusalLog>,
    /// Shared player data (`player_data`), sent once a turn.
    player_data: std::rc::Rc<std::cell::RefCell<player_data::PlayerData>>,
    /// Shared entity data (`entity_data`), sent once a turn.
    entity_data: std::rc::Rc<std::cell::RefCell<entity_data::EntityData>>,
    /// Each driven car's driver reading already moved to its `tank`, so a
    /// script's later set is not undone by that same old reading.
    followed: std::rc::Rc<std::cell::RefCell<fuel_follow::Follow>>,
    /// The scripts' limits on players' events (`net.limit`).
    limits: std::rc::Rc<std::cell::RefCell<event_limits::EventLimits>>,
    /// The data keys games may ask to change (`player_data.allow`).
    asks: std::rc::Rc<std::cell::RefCell<state_asks::Asks>>,
    /// The world file that runs now ([`Resources::refresh_world_file`]).
    world_file: world_file::Now,
    /// The game's world systems the scripts switch (`world_system.set`).
    systems: std::rc::Rc<std::cell::RefCell<world_systems::Systems>>,
    /// The empty world's parts the scripts change (`world.set_part`).
    parts: std::rc::Rc<std::cell::RefCell<world_systems::Parts>>,
    /// People the scripts stand for everyone (`npc.create`).
    npcs: std::rc::Rc<std::cell::RefCell<npcs::Npcs>>,
    world_peds: std::rc::Rc<std::cell::RefCell<world_peds::SyncState>>,
    /// Staff spectating players (`spectate`).
    watches: std::rc::Rc<std::cell::RefCell<spectate::Watches>>,
    /// Props the scripts hang on players (`props.attach`).
    attached: std::rc::Rc<std::cell::RefCell<attached::Props>>,
    /// Synced server world fires (`fire.start` / `fire.extinguish`).
    fires: std::rc::Rc<std::cell::RefCell<fire::Fires>>,
    /// Players the scripts attach to players (`attach_player`).
    holds: std::rc::Rc<std::cell::RefCell<player_attach::Holds>>,
    /// Players the scripts keep down (`down`).
    downs: std::rc::Rc<std::cell::RefCell<down::Downs>>,
    /// Actions the scripts put on things for players to pick (`target.add`).
    targets: std::rc::Rc<std::cell::RefCell<targets::Targets>>,
    /// Players joining, until the resources let them in or refuse them.
    joins: std::rc::Rc<std::cell::RefCell<connecting::Joins>>,
    /// The last number given to a running copy of a resource.
    last_owner: u64,
    /// Each player's language, as their game said (`sixm:locale`), and when
    /// it last changed.
    locales: std::rc::Rc<std::cell::RefCell<BTreeMap<u32, (String, Instant)>>>,
    /// Where running area resources' built client files are kept ([`HeldFiles`]).
    held: HeldFiles,
    /// The running map's roads.
    roads: roads::Here,
}

/// The event a player's game says its language with: `sixm:locale`, code.
const LOCALE_EVENT: &str = "sixm:locale";
/// A player's language changes at most this often; more are dropped.
const LOCALE_EVERY: Duration = Duration::from_millis(500);

/// The language files in a resource's `locales/` folder, as (path, text):
/// sent to its players' games and read by its server scripts. A file that
/// can't be read is left out, said in `warnings`. `room`: the bytes left in
/// the resource's bundle; a file past it is left out too, and said.
fn locale_files(dir: &Path, warnings: &mut Vec<String>, mut room: usize) -> Vec<(String, String)> {
    use sixm_script::locale;
    let Ok(entries) = std::fs::read_dir(dir.join(locale::DIR.trim_end_matches('/'))) else { return Vec::new() };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .filter(|n| !n.starts_with('.') && n.to_ascii_lowercase().ends_with(".json"))
        .collect();
    names.sort();
    let mut out = Vec::new();
    for n in names {
        let path = format!("{}{n}", locale::DIR);
        if out.len() >= locale::MAX_FILES {
            warnings.push(format!("{path}: more than {} language files: left out", locale::MAX_FILES));
            continue;
        }
        if room <= path.len() {
            warnings.push(format!("{path}: no room left in the resource's client files: left out"));
            continue;
        }
        let most = locale::MAX_FILE_BYTES.min(room - path.len());
        let over = if most < locale::MAX_FILE_BYTES { "more than the room left in the resource's client files" } else { "more than 256 KiB" };
        let read = bounded_file(dir, &path, most, over)
            .and_then(|b| String::from_utf8(b).map_err(|_| "not UTF-8 text".to_owned()));
        match read {
            Ok(text) => {
                room -= path.len() + text.len();
                out.push((path, text));
            }
            Err(e) => warnings.push(format!("{path}: {e}; its keys fall back to the other languages")),
        }
    }
    out
}

/// A path in a manifest: relative, inside the resource.
fn inside(resource: &Path, path: &str) -> Result<PathBuf, String> {
    let p = Path::new(path);
    if path.is_empty() || p.is_absolute() || p.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        return Err(format!("`{path}`: give a path inside the resource (no `..`, not absolute)"));
    }
    Ok(resource.join(p))
}

/// A text file of the resource, for its server scripts or for what every player downloads.
/// Checked as `check` does: its real path must stay inside the resource, so no symlink or
/// junction can bring in a file from elsewhere (`server.toml`, a key).
fn read(resource: &Path, path: &str) -> Result<String, String> {
    use std::io::Read as _;
    let at = |e: String| format!("{path}: {e}");
    let real = checked_asset(resource, path).map_err(at)?;
    let most = larp_net::proto::MAX_BUNDLE;
    let mut bytes = Vec::new();
    std::fs::File::open(real)
        .and_then(|f| f.take(most as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| at(e.to_string()))?;
    if bytes.len() > most {
        return Err(at("file exceeds the bundle limit".into()));
    }
    String::from_utf8(bytes).map_err(|_| at("not UTF-8 text".into()))
}

/// Loads one declared UI asset. No symlink/junction may turn the resource into
/// a mount of a different directory, and an oversized file is not read in full.
fn ui_asset(resource: &Path, path: &str, remaining: usize) -> Result<Vec<u8>, String> {
    if !sixm_script::nui::valid_path(path) {
        return Err(format!("unsupported UI asset: {path}"));
    }
    bounded_file(resource, path, remaining, "NUI resource exceeds bundle limit")
}

fn bounded_file(resource: &Path, path: &str, remaining: usize, limit: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let root = resource.canonicalize().map_err(|e| e.to_string())?;
    let real = inside(resource, path)?
        .canonicalize()
        .map_err(|e| format!("{path}: {e}"))?;
    if !real.starts_with(root) || !real.is_file() {
        return Err("asset outside resource or not a file".into());
    }
    let f = std::fs::File::open(real).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    f.take((remaining + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > remaining {
        return Err(limit.into());
    }
    Ok(bytes)
}

/// A model's picture or collision mesh, sent beside it: games that don't take its models skip it.
/// So is a map's roads file.
/// A model's picture or collision mesh, sent beside it, or a minimap: games that don't take them
/// skip them.
fn is_model_sidecar(path: &str) -> bool {
    path.starts_with(sixm_script::model_picture::SIDECAR_PREFIX)
        || path.starts_with(sixm_script::model_collision::SIDECAR_PREFIX)
        || path.starts_with(sixm_script::model_material::SIDECAR_PREFIX)
        || path.starts_with(sixm_script::model_solid::SIDECAR_PREFIX)
        || path == sixm_script::roads::ENTRY
        || path.starts_with(sixm_script::minimap::PREFIX)
}

/// What an area resource may be: maps and models only. A game runs it only near its map, so
/// nothing else in it may matter anywhere else: no client scripts, no page, no FiveM manifest.
fn area_rules(manifest: &Manifest, fivem: bool) -> Result<(), String> {
    if fivem || !manifest.client_scripts.is_empty() || manifest.ui_page.is_some() {
        return Err("area = true: an area resource has only maps and models (no client scripts, page or FiveM manifest)".into());
    }
    if manifest.world.is_some() {
        return Err("area = true: the world file belongs in a resource every game runs, not an area resource".into());
    }
    if manifest.roads.is_some() {
        return Err("area = true: the roads of a whole map go in a resource every game has, not an area one".into());
    }
    if manifest.minimap.is_some() {
        return Err("area = true: a minimap belongs in a resource every game runs, not an area resource".into());
    }
    if !manifest.pictures.is_empty() {
        return Err("area = true: the pictures other resources wear go in one every game runs, not an area resource".into());
    }
    if manifest.maps.is_empty() || manifest.models.is_empty() {
        return Err("area = true: an area resource needs maps and models".into());
    }
    Ok(())
}

/// An area resource's area, from its maps as players get them. Its models must all be named
/// ones (a key of their own): a stock model changed by a resource only some games take would
/// look different in different games, and two resources changing the same stock part are
/// settled by name order only among the resources every game takes alike.
/// What running area resource `bundle` costs a game ([`larp_net::proto::ResourceRef::cost`]): a
/// model key per named model, its files' bytes, and its pictures (each shared one once).
fn area_cost(bundle: &Bundle, manifest: &Manifest) -> [u64; 3] {
    let pictures = bundle.files.keys().filter(|p| p.starts_with(sixm_script::model_picture::SHARED_PREFIX)).count();
    [manifest.models.len() as u64, bundle.size() as u64, pictures as u64]
}

fn bundle_area(bundle: &Bundle, manifest: &Manifest) -> Result<sixm_script::content::Area, String> {
    for p in &manifest.models {
        let keyed = bundle.files.get(p)
            .and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok())
            .is_some_and(|v| v.get("key").and_then(serde_json::Value::as_str).is_some());
        if !keyed {
            return Err(format!("area = true: {p} changes a stock model; an area resource may only have named models"));
        }
    }
    let maps = manifest.maps.iter().filter_map(|p| bundle.files.get(p)).map(String::as_str);
    sixm_script::content::area_of(maps).ok_or_else(|| "area = true: its maps place nothing".to_owned())
}

/// For games before [`larp_net::world::BIG_BUNDLES`]: the bundle within the limits they had
/// ([`larp_net::proto::LEGACY_BUNDLE`], model files 2 MiB), or `None` when it is within them
/// already. Model files go first, then map files: scripts and pages always stay, as they always
/// fit ([`client_bundle`] keeps them within the old limit).
/// `named`: the resource's maps place named models; without their model files (taken out
/// first) those would be stock props, so the maps go with them.
fn legacy_bundle(bundle: &Bundle, manifest: &Manifest, named: bool) -> Option<Bundle> {
    const OLD_MODEL_BYTES: usize = 2 * 1024 * 1024;
    let models: usize = manifest.models.iter().filter_map(|p| bundle.files.get(p)).map(String::len).sum();
    // Pictures and collision meshes: extra files older games don't read.
    let sidecar = |p: &str| is_model_sidecar(p);
    let has_pictures = bundle.files.keys().any(|p| sidecar(p));
    if bundle.size() <= larp_net::proto::LEGACY_BUNDLE && models <= OLD_MODEL_BYTES && manifest.models.len() <= 8 && !has_pictures {
        return None;
    }
    let mut files = bundle.files.clone();
    files.retain(|p, _| !sidecar(p));
    if has_pictures && models <= OLD_MODEL_BYTES && manifest.models.len() <= 8 {
        let fallback = Bundle::new(&bundle.name, bundle.scripts.clone(), files.clone());
        if fallback.size() <= larp_net::proto::LEGACY_BUNDLE { return Some(fallback); }
    }
    let mut kept = sixm_script::content::Declared { maps: manifest.maps.clone(), models: Vec::new() };
    for p in &manifest.models {
        files.remove(p);
    }
    let size = |f: &BTreeMap<String, String>| f.iter().map(|(p, t)| p.len() + t.len()).sum::<usize>();
    if named || size(&files) > larp_net::proto::LEGACY_BUNDLE {
        for p in &manifest.maps {
            files.remove(p);
        }
        kept.maps.clear();
    }
    files.remove(sixm_script::content::INDEX);
    if let Some(index) = kept.index() {
        files.insert(sixm_script::content::INDEX.into(), index);
    }
    let legacy = Bundle::new(&bundle.name, bundle.scripts.clone(), files);
    (legacy.size() <= larp_net::proto::LEGACY_BUNDLE).then_some(legacy)
}

/// The bundle as a game that doesn't read shared pictures takes it (`None`: the same): each
/// picture inside every sidecar that names it. If that comes to more than such a game was ever
/// given (16 MiB of pictures, or past a bundle's size), it gets no pictures at all: its models
/// stay untextured, as they are in games from before pictures.
pub(crate) fn inline_pictures(bundle: &Bundle) -> Option<Bundle> {
    use sixm_script::model_picture as pic;
    // Bounded before any copy is made (`pic::inline`): a picture worn by many models is a copy
    // per model in this form.
    let files = pic::inline(&bundle.files, models::SIDECAR_BYTES, larp_net::proto::MAX_BUNDLE)?;
    Some(Bundle::new(&bundle.name, bundle.scripts.clone(), files))
}

/// Strip keyed model files and their map rows; keep stock content and scripts.
fn keyless_bundle(bundle: &Bundle, manifest: &Manifest) -> Option<Bundle> {
    use serde_json::Value;
    let keyed: std::collections::HashSet<_> = manifest.models.iter().filter_map(|p| {
        let v: Value = serde_json::from_str(bundle.files.get(p)?).ok()?;
        let key = v.get("key")?.as_str()?.to_ascii_lowercase();
        Some((p.clone(), key))
    }).collect();
    if keyed.is_empty() { return None; }
    let keys: std::collections::HashSet<_> = keyed.iter().map(|(_, key)| key.as_str()).collect();
    let mut files = bundle.files.clone();
    let mut kept = sixm_script::content::Declared { maps: Vec::new(), models: manifest.models.clone() };
    for (p, _) in &keyed {
        files.remove(p);
        files.remove(&sixm_script::model_picture::sidecar_for(p));
        files.remove(&sixm_script::model_collision::sidecar_for(p));
        files.remove(&sixm_script::model_material::sidecar_for(p));
        files.remove(&sixm_script::model_solid::sidecar_for(p));
    }
    kept.models.retain(|p| files.contains_key(p));
    for p in &manifest.maps {
        let Some(text) = files.get(p) else { continue };
        // The full bundle is validated before publication. Omit any map that
        // cannot be read here rather than sending unfiltered data.
        let Ok(mut map) = serde_json::from_str::<Value>(text) else {
            files.remove(p);
            continue;
        };
        let mut count = 0;
        let mut changed = false;
        for group in ["objects", "hide"] {
            if let Some(rows) = map.get_mut(group).and_then(Value::as_array_mut) {
                let before = rows.len();
                rows.retain(|row| !row.get("model").and_then(Value::as_str)
                    .is_some_and(|key| keys.contains(key.to_ascii_lowercase().as_str())));
                count += rows.len();
                changed |= rows.len() != before;
            }
        }
        // Lights have no model to leave out; they count as entries so a map of only lights is kept.
        count += map.get("lights").and_then(Value::as_array).map_or(0, Vec::len);
        if count == 0 { files.remove(p); continue; }
        if changed { files.insert(p.clone(), map.to_string()); }
        kept.maps.push(p.clone());
    }
    files.remove(sixm_script::content::INDEX);
    if let Some(index) = kept.index() {
        files.insert(sixm_script::content::INDEX.into(), index);
    }
    Some(Bundle::new(&bundle.name, bundle.scripts.clone(), files))
}

/// For keyed games that don't read model level distances: the same files and keys, keyed model
/// files without `switch` and `draw` (a game before them refuses a model file with a field it
/// doesn't know; without them its models keep the template's distances). None when no model file
/// has them.
fn levelless_bundle(bundle: &Bundle, manifest: &Manifest) -> Option<Bundle> {
    use serde_json::Value;
    let mut files = bundle.files.clone();
    let mut changed = false;
    for p in &manifest.models {
        let Some(text) = files.get(p) else { continue };
        let Ok(Value::Object(mut v)) = serde_json::from_str::<Value>(text) else { continue };
        if v.remove("switch").is_some() | v.remove("draw").is_some() {
            files.insert(p.clone(), Value::Object(v).to_string());
            changed = true;
        }
    }
    changed.then(|| Bundle::new(&bundle.name, bundle.scripts.clone(), files))
}

fn client_bundle(
    name: &str,
    dir: &Path,
    manifest: &Manifest,
    fx: Option<&fivem::Fx>,
    convars: &BTreeMap<String, String>,
) -> Result<Bundle, String> {
    client_bundle_picked(name, dir, manifest, fx, convars, &mut Vec::new()).map(|(bundle, _, _)| bundle)
}

/// [`client_bundle`], with the donors it picked for named models (name -> key): nothing is
/// taken until a start with them succeeds ([`names::commit`]).
fn client_bundle_picked(
    name: &str,
    dir: &Path,
    manifest: &Manifest,
    fx: Option<&fivem::Fx>,
    convars: &BTreeMap<String, String>,
    warnings: &mut Vec<String>,
) -> Result<(Bundle, BTreeMap<String, u64>, bool), String> {
    client_bundle_net(name, dir, manifest, fx, convars, warnings, &[], &mut Default::default())
}

/// What starting a resource reads, checks and builds before any of it runs: no script, no state
/// of the runtime, so it is made on any thread. At the server's start every resource's is made in
/// parallel ([`Runtime::start_all`]) while the runtime lets players in.
pub(crate) struct Prepared {
    manifest: Manifest,
    fx: Option<fivem::Fx>,
    voice: Option<VoicePolicy>,
    built: Built,
    /// The bundles older games get, when the resource has client files.
    variants: Option<Variants>,
    /// Whether `built` came from the cache ([`cache_key`]).
    cached: bool,
    /// The SHA-256 of the pictures it lends ([`lent`]).
    lends: BTreeSet<String>,
}

/// The client's files as built from the resource's folder: what the cache keeps.
#[derive(serde::Serialize, serde::Deserialize)]
struct Built {
    bundle: Bundle,
    picks: BTreeMap<String, u64>,
    large_models: bool,
    warnings: Vec<String>,
    area: Option<sixm_script::content::Area>,
}

/// What older games get in place of a resource's bundle.
struct Variants {
    inline: Option<Bundle>,
    levelless: Option<Bundle>,
    legacy: Option<Bundle>,
    keyless: Option<Bundle>,
}

impl Variants {
    fn of(bundle: &Bundle, manifest: &Manifest, picks: &BTreeMap<String, u64>) -> Variants {
        // Games that don't read shared pictures (and every older variant) get each
        // picture inside its sidecar again.
        let inline = inline_pictures(bundle);
        let old = inline.as_ref().unwrap_or(bundle);
        // Games without large bundles predate level distances too.
        let levelless = levelless_bundle(old, manifest);
        let legacy = legacy_bundle(levelless.as_ref().unwrap_or(old), manifest, !picks.is_empty());
        let keyless = keyless_bundle(old, manifest);
        Variants { inline, levelless, legacy, keyless }
    }
}

/// Whether the resource in `dir` says `area = true` (a FiveM one never is).
fn is_area(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join("resource.toml")).ok()
        .and_then(|t| toml::from_str::<Manifest>(&t).ok())
        .is_some_and(|m| m.area)
}

fn has_client(manifest: &Manifest) -> bool {
    manifest.ui_page.is_some() || !manifest.client_scripts.is_empty() || !manifest.maps.is_empty() || !manifest.models.is_empty()
        || manifest.world.is_some()
        || manifest.roads.is_some()
        || manifest.minimap.is_some()
        // Each game knows by it whether the pictures it lends may be worn.
        || !manifest.pictures.is_empty()
}

/// Reads, checks and builds resource `name` in `dir` ([`Prepared`]). `cache`: where built client
/// files are kept across restarts ([`cache_key`]); `None`, built every time.
fn prepare(name: &str, dir: &Path, convars: &BTreeMap<String, String>, page_net: &[String], cache: Option<&Path>) -> Result<Prepared, String> {
    let (manifest, fx) = match fivem::file(dir) {
        Some(file) => fivem::load(dir, file).map(|(m, fx)| (m, Some(fx)))?,
        None => {
            let text = std::fs::read_to_string(dir.join("resource.toml")).map_err(|e| format!("resource.toml: {e}"))?;
            (toml::from_str(&text).map_err(|e| format!("resource.toml: {e}"))?, None)
        }
    };
    let voice = manifest.voice_policy(name)?;
    if manifest.area {
        area_rules(&manifest, fx.is_some())?;
    }
    let lends = lent::lends(dir, &manifest)?;
    let key = cache.and_then(|_| cache_key(dir, convars, page_net));
    let kept = cache.zip(key.as_deref()).and_then(|(c, k)| cache_read(c, name, k));
    let cached = kept.is_some();
    let built = match kept {
        Some(b) => b,
        None => {
            let mut warnings = Vec::new();
            let (bundle, picks, large_models) = client_bundle_net(name, dir, &manifest, fx.as_ref(), convars, &mut warnings, page_net, &mut Default::default())?;
            let area = if manifest.area { Some(bundle_area(&bundle, &manifest)?) } else { None };
            let built = Built { bundle, picks, large_models, warnings, area };
            if let (Some(c), Some(k)) = (cache, key.as_deref()) {
                cache_write(c, name, k, &built);
            }
            built
        }
    };
    let variants = has_client(&manifest).then(|| Variants::of(&built.bundle, &manifest, &built.picks));
    Ok(Prepared { manifest, fx, voice, built, variants, cached, lends })
}

/// Bumped when what [`Built`] holds, or how it is built, changes without a new server build.
const CACHE_FORMAT: u32 = 1;

/// What a resource's built client files depend on: every file of its folder by path, size and
/// time written (not the scripts' own `store.json`, `kvp.json` and `data/`, which they write
/// while running), the public settings, its page's hosts and this server's build. `None` when a
/// file can't be looked at: then nothing is cached.
fn cache_key(dir: &Path, convars: &BTreeMap<String, String>, page_net: &[String]) -> Option<String> {
    let mut rows = BTreeMap::new();
    let mut stack = vec![(dir.to_path_buf(), String::new())];
    while let Some((at, rel)) = stack.pop() {
        for e in std::fs::read_dir(&at).ok()? {
            let e = e.ok()?;
            let name = e.file_name().to_string_lossy().into_owned();
            let path = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            if rel.is_empty() && matches!(name.as_str(), "store.json" | "kvp.json" | "data") {
                continue;
            }
            let meta = e.metadata().ok()?;
            if meta.is_dir() {
                stack.push((e.path(), path));
            } else {
                let written = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
                rows.insert(path, format!("{} {written}", meta.len()));
            }
        }
    }
    let about = format!("{CACHE_FORMAT} {} {} {}", env!("CARGO_PKG_VERSION"), larp_net::BUILD,
        serde_json::to_string(&(convars, page_net)).ok()?);
    Some(Bundle::hash_of(&about, &[], &rows))
}

fn cache_file(cache: &Path, name: &str) -> PathBuf {
    cache.join(format!("{name}.json"))
}

/// `name`'s built client files, if the cache has them for `key`.
fn cache_read(cache: &Path, name: &str, key: &str) -> Option<Built> {
    #[derive(serde::Deserialize)]
    struct Kept {
        key: String,
        built: Built,
    }
    let text = std::fs::read(cache_file(cache, name)).ok()?;
    let kept: Kept = serde_json::from_slice(&text).ok()?;
    (kept.key == key && kept.built.bundle.name == name).then_some(kept.built)
}

/// Keeps `built` for `name` under `key`; a cache that can't be written is just not used.
fn cache_write(cache: &Path, name: &str, key: &str, built: &Built) {
    #[derive(serde::Serialize)]
    struct Kept<'a> {
        key: &'a str,
        built: &'a Built,
    }
    let Ok(text) = serde_json::to_vec(&Kept { key, built }) else { return };
    let _ = std::fs::create_dir_all(cache);
    let at = cache_file(cache, name);
    let part = at.with_extension(format!("json.{}.part", std::process::id()));
    if std::fs::write(&part, text).is_ok() && std::fs::rename(&part, &at).is_err() {
        let _ = std::fs::remove_file(&part);
    }
}

/// Where a running area resource's built client files are kept: on disk, each set of them
/// ([`Variants`]) in a file of its own, read when a game asks ([`Held::Kept`]). A city of a
/// hundred area parts is many hundred MB of files that most games, far from most parts, never
/// ask for; in memory they were held for the whole run. Other resources' files stay in memory.
///
/// Servers that share a resource folder share its cache: each server process keeps its files in
/// a folder of its own there, beside a lock file it holds while it runs ([`HeldFiles::shared`]),
/// so one never empties or clears another's.
struct HeldFiles {
    /// Made at the first kept file. An error: kept in memory (said once, at the first).
    dir: Result<PathBuf, String>,
    /// A folder of its own: removed with it.
    own: bool,
    told: std::cell::Cell<bool>,
    /// The lock this process holds on its folder in a shared cache, and the lock file's path.
    lock: Option<(std::fs::File, PathBuf)>,
}

/// The shared cache's folder for kept files, beside the older servers' `held` (which they empty
/// at start, and whose files they own: never touched here).
const HELD_CACHE: &str = "held-v2";

#[cfg(test)]
static HELD_DIRS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

impl HeldFiles {
    /// The folder for a server whose resources are in `resources`: this process's own in the
    /// build cache's ([`cache_key`], [`HeldFiles::shared`]); tests, which have no cache, get one
    /// of their own.
    fn for_resources(resources: &Path) -> HeldFiles {
        #[cfg(test)]
        {
            let _ = resources;
            let n = HELD_DIRS.fetch_add(1, Ordering::Relaxed);
            HeldFiles::at((std::env::temp_dir().join(format!("sixm-held-{}-{n}", std::process::id())), true))
        }
        #[cfg(not(test))]
        {
            let started = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
            // `held-v2`, not `held`: servers before folders of their own empty all of `held` when
            // they start, so a new server's folder there could go while it runs.
            HeldFiles::shared(&resources.join(".cache").join(HELD_CACHE), &format!("{}-{started}", std::process::id()))
        }
    }

    /// Kept in `dir`, emptied first: what an earlier run kept there is never read.
    #[cfg(test)]
    fn at((dir, own): (PathBuf, bool)) -> HeldFiles {
        let _ = std::fs::remove_dir_all(&dir);
        HeldFiles { dir: Ok(dir), own, told: std::cell::Cell::new(false), lock: None }
    }

    /// Kept in folder `id` of `cache`, shared with other server processes: `id.lock` beside it is
    /// held locked while this runs. What a process that ended left (its lock file no longer held)
    /// is removed; another's running folder never is. Nothing else in `cache` is touched. Without
    /// a lock: kept in memory.
    fn shared(cache: &Path, id: &str) -> HeldFiles {
        let lock = (|| -> Result<(std::fs::File, PathBuf), String> {
            std::fs::create_dir_all(cache).map_err(|e| e.to_string())?;
            let path = cache.join(format!("{id}.lock"));
            let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).map_err(|e| e.to_string())?;
            file.try_lock().map_err(|e| format!("{}: {e}", path.display()))?;
            Ok((file, path))
        })();
        let lock = match lock {
            Ok(l) => l,
            Err(e) => return HeldFiles { dir: Err(e), own: false, told: std::cell::Cell::new(false), lock: None },
        };
        HeldFiles::sweep(cache, id);
        let dir = cache.join(id);
        let _ = std::fs::remove_dir_all(&dir);
        HeldFiles { dir: Ok(dir), own: true, told: std::cell::Cell::new(false), lock: Some(lock) }
    }

    /// Removes from `cache` the folders no running process holds: those whose lock file can be
    /// locked (their process ended without removing them). Anything else is left alone.
    fn sweep(cache: &Path, me: &str) {
        let Ok(entries) = std::fs::read_dir(cache) else { return };
        for e in entries.flatten() {
            let path = e.path();
            let file = e.file_name().to_string_lossy().into_owned();
            if let Some(other) = file.strip_suffix(".lock") {
                if other == me {
                    continue;
                }
                let Ok(f) = std::fs::OpenOptions::new().write(true).open(&path) else { continue };
                if f.try_lock().is_ok() {
                    let _ = std::fs::remove_dir_all(cache.join(other));
                    drop(f);
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
    }

    /// `bundle` (set `kind` of a resource's files) as held while it runs: written to its own
    /// file, or in memory when it can't be (said once). With the file, if one.
    fn keep(&self, bundle: Bundle, kind: &str, say: &dyn Fn(String)) -> (Held, Option<PathBuf>) {
        match self.write(&bundle, kind) {
            Ok((kept, at)) => (Held::Kept(kept), Some(at)),
            Err(e) => {
                if !self.told.replace(true) {
                    say(format!("area resources' client files are kept in memory: they can't be kept on disk ({e})"));
                }
                (Held::Here(bundle), None)
            }
        }
    }

    fn write(&self, bundle: &Bundle, kind: &str) -> Result<(larp_net::server::Kept, PathBuf), String> {
        let dir = self.dir.as_ref().map_err(Clone::clone)?;
        // What is sent, byte for byte: a game reads the bundle message as this JSON.
        let body = serde_json::to_vec(bundle).map_err(|e| e.to_string())?;
        let (len, sum) = (body.len(), held_sum(&body));
        let at = dir.join(format!("{}.{kind}.{}.json", bundle.name, &bundle.hash[..bundle.hash.len().min(16)]));
        let part = at.with_extension(format!("json.{}.part", std::process::id()));
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        std::fs::write(&part, &body).map_err(|e| e.to_string())?;
        drop(body);
        if let Err(e) = std::fs::rename(&part, &at) {
            let _ = std::fs::remove_file(&part);
            return Err(e.to_string());
        }
        let file = at.clone();
        let read = move || -> Result<Vec<u8>, String> {
            let body = std::fs::read(&file).map_err(|e| format!("its kept files can't be read ({e}): restart it"))?;
            // Changed on disk since (by hand, or a disk fault): never sent as these files.
            if body.len() != len || held_sum(&body) != sum {
                return Err("its kept files changed on disk: restart it".into());
            }
            Ok(body)
        };
        let kept = larp_net::server::Kept { name: bundle.name.clone(), hash: bundle.hash.clone(), size: bundle.size(), body: Arc::new(read), packed: None, compact: None, cost: None };
        Ok((kept, at))
    }

    /// Removes resource `name`'s kept files but those in `keep` (its running ones).
    fn clear(&self, name: &str, keep: &[PathBuf]) {
        let Ok(dir) = &self.dir else { return };
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let prefix = format!("{name}.");
        for e in entries.flatten() {
            let file = e.file_name().to_string_lossy().into_owned();
            // Resource names have no dots: `name.` is this resource's only.
            if file.starts_with(&prefix) && !keep.iter().any(|k| k == &e.path()) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

impl Drop for HeldFiles {
    fn drop(&mut self) {
        if let (true, Ok(dir)) = (self.own, &self.dir) {
            let _ = std::fs::remove_dir_all(dir);
        }
        if let Some((file, path)) = self.lock.take() {
            drop(file);
            let _ = std::fs::remove_file(path);
        }
    }
}

/// A check of a kept file's bytes, within one run: that they are still those written.
fn held_sum(body: &[u8]) -> u64 {
    use std::hash::Hasher;
    let mut h = std::hash::DefaultHasher::new();
    h.write(body);
    h.finish()
}

/// [`client_bundle_picked`], with the public HTTPS hosts its page requests.
/// `worn`: gets the pictures its models wear of other resources ([`lent`]), which the bundle
/// names and doesn't hold; only a map part's do.
/// The bundle carries no authority: a new client intersects the request with
/// its local approvals, and an older client does not recognise the v2 entry.
fn client_bundle_net(
    name: &str,
    dir: &Path,
    manifest: &Manifest,
    fx: Option<&fivem::Fx>,
    convars: &BTreeMap<String, String>,
    warnings: &mut Vec<String>,
    page_net: &[String],
    worn: &mut lent::Worn,
) -> Result<(Bundle, BTreeMap<String, u64>, bool), String> {
    use sixm_script::nui;
    let (models, names, large_models) = models::load_worn(name, dir, manifest, warnings, names::table(), worn)?;
    let mut files = maps::load(dir, manifest, &names)?;
    files.extend(models);
    files.extend(world_file::load(dir, manifest)?);
    files.extend(roads::load(dir, manifest)?.map(|text| (sixm_script::roads::ENTRY.to_owned(), text)));
    files.extend(minimap::load(dir, manifest)?);
    if manifest.files.iter().chain(&manifest.client_scripts).chain(&manifest.ui_page)
        .any(|p| larp_net::streams::reserved(p)) {
        return Err("stream/ is reserved for binary data".into());
    }
    if manifest
        .files
        .iter()
        .chain(&manifest.client_scripts)
        .chain(&manifest.maps)
        .chain(&manifest.models)
        .chain(&manifest.ui_page)
        .any(|s| {
            s.eq_ignore_ascii_case(nui::INDEX)
                || s.eq_ignore_ascii_case(nui::NET_INDEX)
                || s.eq_ignore_ascii_case(nui::NET_REQUEST_INDEX)
                || s.eq_ignore_ascii_case(sixm_script::fivem::INDEX)
                || s.eq_ignore_ascii_case(sixm_script::content::INDEX)
                || s.eq_ignore_ascii_case(sixm_script::roads::ENTRY)
                || s.eq_ignore_ascii_case(sixm_script::locale::INDEX)
                || s.eq_ignore_ascii_case(sixm_script::world_file::INDEX)
                || s.to_ascii_lowercase().starts_with(sixm_script::model_picture::SIDECAR_PREFIX)
                || s.to_ascii_lowercase().starts_with(sixm_script::model_collision::SIDECAR_PREFIX)
                || s.to_ascii_lowercase().starts_with(sixm_script::model_material::SIDECAR_PREFIX)
                || s.to_ascii_lowercase().starts_with(sixm_script::model_solid::SIDECAR_PREFIX)
                || s.to_ascii_lowercase().starts_with(sixm_script::minimap::PREFIX)
        })
    {
        return Err("reserved NUI metadata filename".into());
    }
    for p in &manifest.client_scripts {
        files.insert(p.clone(), read_script(dir, p, true)?);
    }
    if let Some(page) = &manifest.ui_page {
        let mut assets = BTreeMap::new();
        let mut remaining = larp_net::proto::MAX_BUNDLE;
        for p in std::iter::once(page).chain(manifest.files.iter().filter(|p| *p != page)) {
            if assets.len() >= nui::MAX_FILES {
                return Err("too many NUI assets".into());
            }
            let bytes = ui_asset(dir, p, remaining)?;
            remaining -= bytes.len();
            if assets.insert(p.clone(), bytes).is_some() {
                return Err("duplicate NUI asset".into());
            }
        }
        nui::package_with_net_request(page, assets, &mut files, page_net)?;
    } else {
        for p in &manifest.files {
            if p.to_ascii_lowercase().ends_with(".png") {
                use base64::Engine as _;
                let bytes = bounded_file(dir, p, 300 * 1024, "PNG exceeds 300 KiB")?;
                files.insert(p.clone(), base64::engine::general_purpose::STANDARD.encode(bytes));
            } else {
                files.insert(p.clone(), read(dir, p)?);
            }
        }
    }
    if let Some(fx) = fx {
        for p in &fx.texts {
            files.insert(p.clone(), read(dir, p)?);
        }
        let mut info = fx.said.info("client");
        info.convars = convars.clone();
        let info = serde_json::to_string(&info).map_err(|e| e.to_string())?;
        files.insert(sixm_script::fivem::INDEX.into(), info);
    }
    // Its words in every language, with its default: for its client scripts
    // (`locale.t`) and its page (`locale.strings`). Declared ones are there already.
    let default_locale = manifest.default_locale()?;
    // The only files a player's game reads as maps or models: those the manifest declares.
    // Its index depends only on the manifest, so it is counted before the languages.
    let content_index = sixm_script::content::Declared { maps: manifest.maps.clone(), models: manifest.models.clone() }
        .index();
    let content_index_size = content_index.as_ref().map_or(0, |i| sixm_script::content::INDEX.len() + i.len());
    let is_content = |p: &String| manifest.maps.contains(p) || manifest.models.contains(p) || is_model_sidecar(p);
    // Counted against what every game takes, as the final check counts it: every path, and
    // every text but the maps' and models' and what goes beside them.
    let used: usize = files.iter().map(|(p, t)| p.len() + if is_content(p) { 0 } else { t.len() }).sum();
    let total: usize = files.iter().map(|(p, t)| p.len() + t.len()).sum();
    let index = sixm_script::locale::index(&default_locale);
    let added = sixm_script::locale::INDEX.len() + index.len() + content_index_size;
    // Nor may the languages take the whole bundle past what any game takes.
    let room = larp_net::proto::LEGACY_BUNDLE
        .saturating_sub(used + added)
        .min(larp_net::proto::MAX_BUNDLE.saturating_sub(total + added));
    let declared: Vec<String> = files.keys().filter(|p| p.starts_with(sixm_script::locale::DIR)).cloned().collect();
    let room = room + declared.iter().map(|p| p.len() + files[p].len()).sum::<usize>();
    let languages = locale_files(dir, warnings, room);
    if !languages.is_empty() {
        for (path, text) in languages {
            files.entry(path).or_insert(text);
        }
        files.insert(sixm_script::locale::INDEX.into(), index);
    }
    if let Some(index) = content_index {
        files.insert(sixm_script::content::INDEX.into(), index);
    }
    // Pictures and collision meshes of models, and a minimap, count with them: older games get none.
    let sidecars: usize = files.iter().filter(|(p, _)| is_model_sidecar(p)).map(|(p, t)| p.len() + t.len()).sum();
    let content: usize = manifest.maps.iter().chain(&manifest.models).filter_map(|p| files.get(p)).map(|t| t.len()).sum::<usize>()
        + sidecars;
    let bundle = Bundle::new(name, manifest.client_scripts.clone(), files);
    // Scripts, pages and the rest stay within what every game takes: only maps and models (with
    // their pictures and collision) may need games with larger bundles (older ones get the rest
    // without them, `legacy_bundle`).
    if bundle.size() - content > larp_net::proto::LEGACY_BUNDLE {
        return Err(format!(
            "its client files other than maps and models come to {} KiB, more than {} KiB",
            (bundle.size() - content) / 1024,
            larp_net::proto::LEGACY_BUNDLE / 1024
        ));
    }
    if bundle.size() > larp_net::proto::MAX_BUNDLE {
        return Err(format!(
            "its client files come to {} KiB, more than {} KiB",
            bundle.size() / 1024,
            larp_net::proto::MAX_BUNDLE / 1024
        ));
    }
    Ok((bundle, names, large_models))
}

// One reserved name, even on case-insensitive filesystems. A stale folder
// must not start on refresh, direct start/restart, or automatic discovery.
fn enabled(name: &str, online: bool) -> bool {
    !name.eq_ignore_ascii_case("online") || (online && name == "online")
}

pub(crate) fn check_declarations(root: &Path, online: bool) -> Vec<String> {
    let mut out = Vec::new();
    if let Err(e) = std::fs::read_dir(root) {
        return vec![format!("resources: {e}")];
    }
    let real_root = match root.canonicalize() {
        Ok(root) => root,
        Err(e) => return vec![format!("resources: {e}")],
    };
    let scan = folders::scan(root);
    out.extend(scan.problems);
    // No linked ones: they lead out of the folder.
    let dirs = scan.list.into_iter().map(|(_, dir)| dir)
        .filter(|dir| dir.symlink_metadata().is_ok_and(|m| m.is_dir()));
    // The first resource that starts by itself with a world: only one can.
    let mut world: Option<String> = None;
    for dir in dirs {
        let Some(name) = dir.file_name().and_then(|n| n.to_str()) else { continue };
        if !enabled(name, online) { continue; }
        if !dir.canonicalize().is_ok_and(|path| path.starts_with(&real_root)) {
            out.push(format!("{name}: resource directory is outside the configured folder"));
            continue;
        }
        let plain = dir.join("resource.toml");
        let fx_file = fivem::file(&dir);
        if !plain.exists() && fx_file.is_none() { continue; }
        if !good_name(name) {
            out.push(format!("{name}: invalid resource name"));
            continue;
        }
        let loaded = if let Some(file) = fx_file {
            checked_asset(&dir, file).and_then(|_| fivem::load_for_check(&dir, file))
                .map(|(m, fx)| (m, Some(fx)))
        } else {
            checked_asset(&dir, "resource.toml").and_then(|p| {
                let text = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
                toml::from_str::<Manifest>(&text).map_err(|e| e.to_string())
            }).map(|m| (m, None))
        };
        let (manifest, fx) = match loaded {
            Ok(ok) => ok,
            Err(e) => {
                out.push(format!("{name}: {e}"));
                continue;
            }
        };
        out.extend(fx.iter().flat_map(|fx| &fx.notes).map(|s| format!("{name}: {s}")));
        if let Err(e) = manifest.voice_policy(name) {
            out.push(format!("{name}: {e}"));
        }
        if manifest.world.is_some() && manifest.autostart {
            match &world {
                Some(first) => out.push(format!("{name}: {first} gives this server's world too, and a server runs on one: set autostart = false in one of them")),
                None => world = Some(name.to_owned()),
            }
        }
        let declared = out.len();
        if let Err(e) = check_client_declaration(&manifest) {
            out.extend(e.into_iter().map(|s| format!("{name}: {s}")));
        }
        let bundle_paths = manifest.client_scripts.iter().chain(&manifest.files)
            .chain(&manifest.ui_page).chain(fx.iter().flat_map(|fx| &fx.texts))
            .collect::<std::collections::BTreeSet<_>>();
        let mut raw_bytes = 0u64;
        for path in &bundle_paths {
            let check = if manifest.client_scripts.contains(path) {
                checked_script_asset(&dir, path, true)
            } else {
                checked_asset(&dir, path)
            };
            match check.and_then(|p| p.metadata().map_err(|e| e.to_string())) {
                Ok(meta) => raw_bytes = raw_bytes.saturating_add(meta.len()),
                Err(e) => out.push(format!("{name}: {path}: {e}")),
            }
        }
        if raw_bytes > larp_net::proto::MAX_BUNDLE as u64 {
            out.push(format!("{name}: raw client files exceed the bundle limit"));
        }
        // Check the same encoding/aggregate limits and UTF-8 as runtime,
        // without installing resources or running their scripts. Don't
        // allocate for files already known oversized or outside the root.
        if out.len() == declared
            && let Err(e) = client_bundle(name, &dir, &manifest, fx.as_ref(), &BTreeMap::new())
        {
            out.push(format!("{name}: {e}"));
        }
        for path in manifest.server_scripts.iter().collect::<std::collections::BTreeSet<_>>() {
            // NUI files may be binary even when also declared as scripts.
            // Every server script needs its own bounded text validation.
            if let Err(e) = checked_script_asset(&dir, path, false).and_then(|p| {
                let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
                use std::io::Read as _;
                let mut bytes = Vec::new();
                f.take(4 * 1024 * 1024 + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
                if bytes.len() > 4 * 1024 * 1024 {
                    return Err("server source exceeds the preflight read limit".into());
                }
                std::str::from_utf8(&bytes).map_err(|_| "server source is not UTF-8".to_owned())?;
                Ok(())
            })
            {
                out.push(format!("{name}: {path}: {e}"));
            }
        }
    }
    out
}

fn check_client_declaration(manifest: &Manifest) -> Result<(), Vec<String>> {
    use sixm_script::nui;
    let mut out = Vec::new();
    for path in manifest.files.iter().chain(&manifest.client_scripts) {
        if path.eq_ignore_ascii_case(nui::INDEX)
            || path.eq_ignore_ascii_case(nui::NET_INDEX)
            || path.eq_ignore_ascii_case(nui::NET_REQUEST_INDEX)
            || path.eq_ignore_ascii_case(sixm_script::fivem::INDEX)
        {
            out.push(format!("{path}: reserved NUI metadata filename"));
        }
    }
    if let Some(page) = &manifest.ui_page {
        if nui::mime_for(page) != Some("text/html; charset=utf-8") || !nui::valid_path(page) {
            out.push(format!("{page}: NUI ui_page must be a local HTML file"));
        }
        let mut seen = HashSet::new();
        for path in std::iter::once(page).chain(manifest.files.iter().filter(|p| *p != page)) {
            if !nui::valid_path(path) || !seen.insert(path.to_ascii_lowercase()) {
                out.push(format!("{path}: unsupported or duplicate NUI asset path"));
            }
        }
        if seen.len() > nui::MAX_FILES {
            out.push("too many NUI assets".into());
        }
    }
    if out.is_empty() { Ok(()) } else { Err(out) }
}

#[test]
fn preflight_reports_all_static_client_declaration_errors() {
    let manifest: Manifest = toml::from_str(r#"
        client_scripts = [".SIXM-FIVEM-V1"]
        files = ["paint.png", "PAINT.PNG", "../other.png"]
        ui_page = "wrong.txt"
    "#).unwrap();
    let errors = check_client_declaration(&manifest).unwrap_err();
    assert!(errors.iter().any(|e| e.contains("reserved")));
    assert!(errors.iter().any(|e| e.contains("ui_page")));
    assert!(errors.iter().any(|e| e.contains("PAINT.PNG")));
    assert!(errors.iter().any(|e| e.contains("../other.png")));
}

fn checked_asset(dir: &Path, relative: &str) -> Result<PathBuf, String> {
    let root = dir.canonicalize().map_err(|e| e.to_string())?;
    let real = inside(dir, relative)?.canonicalize().map_err(|e| e.to_string())?;
    if !real.starts_with(root) || !real.is_file() {
        return Err("not a file within the resource directory".into());
    }
    if matches!(relative, "resource.toml" | "fxmanifest.lua" | "__resource.lua")
        && real.metadata().map_err(|e| e.to_string())?.len() > 4 * 1024 * 1024
    {
        return Err("resource manifest larger than 4 MiB".into());
    }
    Ok(real)
}

/// Checks whether `rel` is declared by `supplier_dir`'s manifest (`public_only`:
/// client-readable/public entries only; otherwise any declared script/file).
pub(super) fn supplier_declared_file(
    supplier_dir: &Path,
    rel: &str,
    public_only: bool,
) -> Result<PathBuf, String> {
    let norm = rel.replace('\\', "/");
    let norm = norm.trim_start_matches("./").trim_start_matches('/');
    if norm.is_empty() || norm.starts_with('@') {
        return Err("invalid cross-resource file path".into());
    }
    let allowed = if let Some(fx_file) = fivem::file(supplier_dir) {
        fivem::local_declared_contains(supplier_dir, fx_file, norm, public_only)?
    } else if supplier_dir.join("resource.toml").is_file() {
        let text = std::fs::read_to_string(checked_asset(supplier_dir, "resource.toml")?)
            .map_err(|e| e.to_string())?;
        let m: Manifest = toml::from_str(&text).map_err(|e| e.to_string())?;
        m.client_scripts.iter().any(|p| p == norm)
            || m.files.iter().any(|p| p == norm)
            || (!public_only && m.server_scripts.iter().any(|p| p == norm))
    } else {
        false
    };
    if !allowed {
        return Err("file is not declared by the supplying resource".into());
    }
    checked_asset(supplier_dir, norm)
}

pub(super) fn checked_script_asset(dir: &Path, path: &str, client_only: bool) -> Result<PathBuf, String> {
    let Some(rest) = path.strip_prefix('@') else {
        return checked_asset(dir, path);
    };
    if !rest.to_ascii_lowercase().ends_with(".lua") {
        return Err("only .lua scripts may be imported from another resource".into());
    }
    let Some((other, rel)) = rest.split_once('/') else {
        return Err("invalid cross-resource script path".into());
    };
    if !good_name(other)
        || rel.is_empty()
        || rel.split('/').any(|seg| seg.starts_with('.') && seg != ".")
    {
        return Err("invalid cross-resource script path".into());
    }
    let resources_root = folders::root_of(dir)
        .ok_or_else(|| "no resources parent directory".to_owned())?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let other_dir = folders::place(&resources_root, other).canonicalize().map_err(|e| e.to_string())?;
    if !other_dir.starts_with(&resources_root) || !other_dir.is_dir() {
        return Err("imported resource directory is outside the resources folder".into());
    }
    supplier_declared_file(&other_dir, rel, client_only)
}

fn read_script(dir: &Path, path: &str, client_only: bool) -> Result<String, String> {
    let real = checked_script_asset(dir, path, client_only)?;
    std::fs::read_to_string(real).map_err(|e| format!("{path}: {e}"))
}

/// A resource's name: what its folder is called, plain.
pub(crate) fn good_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 48 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Topological autostart order for discovered `(name, autostart, dependencies)`
/// tuples, breaking ties alphabetically and reporting any dependency cycles.
fn start_order(resources: &[(String, bool, Vec<String>)]) -> (Vec<String>, Vec<String>) {
    let enabled: std::collections::BTreeSet<&str> = resources
        .iter()
        .filter(|(_, auto, _)| *auto)
        .map(|(name, _, _)| name.as_str())
        .collect();
    let mut indegree: BTreeMap<&str, usize> = enabled.iter().map(|&n| (n, 0)).collect();
    let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (name, auto, deps) in resources {
        if !*auto {
            continue;
        }
        let mut seen = HashSet::new();
        for dep in deps {
            let d = dep.as_str();
            if d != name && enabled.contains(d) && seen.insert(d) {
                *indegree.get_mut(name.as_str()).unwrap() += 1;
                dependents.entry(d).or_default().push(name.as_str());
            }
        }
    }
    let mut ready: std::collections::BTreeSet<&str> = indegree
        .iter()
        .filter(|&(_, &deg)| deg == 0)
        .map(|(&n, _)| n)
        .collect();
    let mut order = Vec::with_capacity(enabled.len());
    while let Some(next) = ready.pop_first() {
        order.push(next.to_owned());
        if let Some(children) = dependents.get(next) {
            for &child in children {
                let deg = indegree.get_mut(child).unwrap();
                *deg -= 1;
                if *deg == 0 {
                    ready.insert(child);
                }
            }
        }
    }
    let mut warnings = Vec::new();
    if order.len() < enabled.len() {
        let cycle: Vec<&str> = enabled
            .into_iter()
            .filter(|n| indegree.get(n).copied().unwrap_or(0) > 0)
            .collect();
        warnings.push(format!(
            "resources: dependency cycle among {}; starting them in name order",
            cycle.join(", ")
        ));
        for name in cycle {
            order.push(name.to_owned());
        }
    }
    (order, warnings)
}

impl Host {
    fn new(
        db: crate::database::Engine,
        net: crate::network::Engine,
        handle: Handle,
        dir: PathBuf,
        admins: Admins,
        (admin_tag, convars): (crate::config::AdminTag, crate::config::Convars),
        online: bool,
        log: Box<dyn Fn(String) + Send>,
    ) -> Host {
        let dir_for_held = dir.clone();
        Host {
            doors: Default::default(),
            props: Default::default(),
            online,
            db,
            net,
            session: Default::default(),
            handle,
            dir,
            admins,
            permissions: Default::default(),
            admin_tag,
            convars,
            log: Arc::from(log),
            world: registry::World::default(),
            projection: Default::default(),
            places: Default::default(),
            scope: Default::default(),
            seats: Default::default(),
            spawns: Default::default(),
            owners: Default::default(),
            running: BTreeMap::new(),
            map_parts: BTreeMap::new(),
            lending: Default::default(),
            calls: Default::default(), unknown_events: BTreeMap::new(),
            locales: Default::default(),
            later: Default::default(),
            commands: Default::default(),
            refusal_log: Default::default(),
            player_data: Default::default(),
            entity_data: Default::default(),
            followed: Default::default(),
            limits: Default::default(),
            asks: Default::default(),
            world_file: Default::default(),
            systems: Default::default(),
            parts: Default::default(),
            npcs: Default::default(),
            world_peds: Default::default(),
            watches: Default::default(),
            attached: Default::default(),
            fires: Default::default(),
            holds: Default::default(),
            downs: Default::default(),
            targets: Default::default(),
            joins: Default::default(),
            last_owner: 0,
            held: HeldFiles::for_resources(&dir_for_held),
            roads: Default::default(),
        }
    }

    fn say(&self, line: String) {
        (self.log)(line);
    }

    /// The resources in the folder, by name, with whether they start on
    /// their own. Kept cheap for `resources` and `refresh`.
    fn found(&self) -> Vec<(String, bool)> {
        let mut out = Vec::new();
        for (name, dir) in folders::scan(&self.dir).list {
            if !enabled(&name, self.online) { continue; }
            let manifest = dir.join("resource.toml");
            if good_name(&name) && manifest.is_file() {
                let auto = std::fs::read_to_string(&manifest).ok().and_then(|t| toml::from_str::<Manifest>(&t).ok()).is_none_or(|m| m.autostart);
                out.push((name, auto));
            } else if good_name(&name) && fivem::file(&dir).is_some() {
                out.push((name, true));
            }
        }
        out.sort();
        out
    }

    /// Reads the manifest lines of every FiveM resource in the folder, so
    /// `GetResourceMetadata` answers for one not running yet, as in FiveM:
    /// qbx_core and ox_inventory each check the other's version before
    /// either has started. One that can't be read is left out.
    fn found_with_deps(&self) -> Vec<(String, bool, Vec<String>)> {
        let mut installed = BTreeMap::new();
        let mut out = Vec::new();
        let scan = folders::scan(&self.dir).list;
        let names: HashSet<&str> = scan.iter().map(|(n, _)| n.as_str()).collect();
        for (name, dir) in &scan {
            if !enabled(name, self.online) { continue; }
            let manifest = dir.join("resource.toml");
            if good_name(name) && manifest.is_file() {
                let (auto, deps) = std::fs::read_to_string(&manifest)
                    .ok()
                    .and_then(|t| toml::from_str::<Manifest>(&t).ok())
                    .map_or((true, Vec::new()), |m| (m.autostart, m.dependencies));
                out.push((name.clone(), auto, deps));
            } else if good_name(name)
                && let Some(fx_file) = fivem::file(dir)
            {
                let deps = read(dir, fx_file)
                    .ok()
                    .and_then(|t| sixm_script::fivem::Manifest::read(&t).ok())
                    .map(|m| {
                        let mut deps: Vec<String> = m
                            .list("dependency")
                            .iter()
                            .filter(|d| !d.starts_with('/'))
                            .cloned()
                            .collect();
                        // A file imported from another resource (`@es_extended/imports.lua`)
                        // needs it running first, as FiveM's server.cfg order gives it:
                        // esx_notify names no dependency, yet calls es_extended at once.
                        // ox_lib is answered by sixm itself.
                        for script in m.scripts("server").iter().chain(m.scripts("client").iter()) {
                            let Some((other, _)) =
                                script.strip_prefix('@').and_then(|s| s.split_once('/'))
                            else {
                                continue;
                            };
                            if other != name
                                && !other.eq_ignore_ascii_case("ox_lib")
                                && good_name(other)
                                && names.contains(other)
                                && !deps.iter().any(|d| d == other)
                            {
                                deps.push(other.to_owned());
                            }
                        }
                        installed.insert(name.clone(), m.meta);
                        deps
                    })
                    .unwrap_or_default();
                out.push((name.clone(), true, deps));
            }
        }
        self.calls.set_installed(installed);
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// `woken`: the database's and the network's.
    /// Where built client files are kept across restarts ([`cache_key`]). None in tests, which
    /// run on folders of the source tree too ([`prepare`]'s own tests give one), but where a
    /// test made the folder.
    fn cache_dir(&self) -> Option<PathBuf> {
        #[cfg(test)]
        return Some(self.dir.join(".cache")).filter(|d| d.is_dir());
        #[cfg(not(test))]
        Some(self.dir.join(".cache"))
    }

    /// Starts `order` at the server's start: each is read, checked and built ([`prepare`]) on as
    /// many threads as the computer has, at most a few ahead of the one started next, and started
    /// here in `order`. Players joining meanwhile are answered at once (they get the resources as
    /// each starts, as with any later start); everything else that comes is kept, in order, for
    /// after: returned, or the shutdown that came (`Settle`) with nothing started past it.
    fn start_all(&mut self, order: Vec<String>, rx: &mpsc::Receiver<In>) -> (Option<In>, Vec<In>) {
        let started = Instant::now();
        // Area resources last: they have no scripts, so every resource that may decide who comes
        // in (a list, a ban) runs before anyone is let in, and the many area parts of a big map
        // start while players already play.
        let (mut order, areas): (Vec<String>, Vec<String>) = order.into_iter().partition(|n| !is_area(&folders::place(&self.dir, n)));
        let gate = order.len();
        order.extend(areas);
        let mut held = Vec::new();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16).min(order.len().max(1));
        let jobs: Vec<(String, PathBuf, Vec<String>)> = order.iter()
            .map(|n| (n.clone(), folders::place(&self.dir, n), self.net.page_requests(n))).collect();
        let (convars, cache) = (self.convars.public(), self.cache_dir());
        // Only resources that run now are kept.
        let names: HashSet<&str> = order.iter().map(String::as_str).collect();
        if let Some(Ok(entries)) = cache.as_ref().map(std::fs::read_dir) {
            for e in entries.flatten() {
                let file = e.file_name().to_string_lossy().into_owned();
                // `<name>.json`, and a part's files beside it ([`parts`]). Names have no dots.
                let of = file.split_once('.').filter(|(_, kind)| *kind == "json" || kind.ends_with(".z") || kind.ends_with(".zc")).map(|(n, _)| n);
                if !of.is_some_and(|n| names.contains(n)) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        let next = std::sync::atomic::AtomicUsize::new(0);
        let stop = std::sync::atomic::AtomicBool::new(false);
        // A worker takes the next one only while fewer than `ahead` wait to be started: what is
        // built is held in memory until then.
        let ahead = 2 * threads;
        let (room_tx, room_rx) = mpsc::sync_channel::<()>(ahead);
        for _ in 0..ahead {
            let _ = room_tx.send(());
        }
        let room_rx = Mutex::new(room_rx);
        let (done_tx, done_rx) = mpsc::channel::<(usize, Result<parts::Made, String>)>();
        let mut waiting = Vec::new();
        let mut settled = None;
        std::thread::scope(|scope| {
            for _ in 0..threads {
                let (jobs, next, stop, room_rx, done_tx, convars, cache) = (&jobs, &next, &stop, &room_rx, done_tx.clone(), &convars, &cache);
                scope.spawn(move || loop {
                    if room_rx.lock().unwrap_or_else(|e| e.into_inner()).recv().is_err() || stop.load(Ordering::Relaxed) {
                        return;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((name, dir, page)) = jobs.get(i) else { return };
                    let prepared = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        parts::make(name, dir, convars, page, cache.as_deref())
                    })).unwrap_or_else(|_| Err("its files couldn't be read (a fault while building them)".into()));
                    if done_tx.send((i, prepared)).is_err() {
                        return;
                    }
                });
            }
            drop(done_tx);
            let mut ready = BTreeMap::new();
            let mut at = 0;
            while at < jobs.len() {
                if let Some(p) = ready.remove(&at) {
                    let said = self.start_with(&jobs[at].0, Some(p));
                    self.say(said);
                    at += 1;
                    let _ = room_tx.send(());
                } else {
                    match done_rx.recv_timeout(Duration::from_millis(20)) {
                        Ok((i, p)) => { ready.insert(i, p); }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        // Every worker gone with this one not made (cannot happen but by a fault).
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            let said = self.start(&jobs[at].0);
                            self.say(said);
                            at += 1;
                        }
                    }
                }
                // Joins are answered between starts once every resource with scripts runs,
                // never only after all of them.
                for i in rx.try_iter() {
                    match i {
                        i @ In::Connecting { .. } => held.push(i),
                        i @ In::Settle(_) => { settled = Some(i); break; }
                        i => waiting.push(i),
                    }
                }
                if at >= gate {
                    for i in held.drain(..) {
                        if let In::Connecting { who, verdict, .. } = i {
                            self.connecting(who, verdict);
                        }
                    }
                }
                if settled.is_some() {
                    break;
                }
            }
            stop.store(true, Ordering::Relaxed);
            drop(room_tx);
        });
        if let Some(cache) = cache {
            let _ = std::thread::Builder::new().name("sweep-pictures".into()).spawn(move || parts::sweep_pictures(&cache));
        }
        // Joins that came before a shutdown, after what came before them.
        waiting.extend(held);
        if jobs.len() > 1 {
            self.say(format!("resources: {} started in {:.1} s on {threads} threads", jobs.len(), started.elapsed().as_secs_f32()));
        }
        (settled, waiting)
    }

    fn run(mut self, rx: mpsc::Receiver<In>, warnings: mpsc::Receiver<u32>, woken: (Woken, Woken)) {
        for problem in folders::scan(&self.dir).problems {
            self.say(problem);
        }
        let found = self.found_with_deps();
        if found.is_empty() {
            self.say(format!("resources: none in {} (a folder per resource, with a resource.toml or a FiveM fxmanifest.lua)", self.dir.display()));
        }
        let (order, cycle_warnings) = start_order(&found);
        for warning in cycle_warnings {
            self.say(warning);
        }
        let (settled, waiting) = self.start_all(order, &rx);
        // What came while they started, in the order it came: before a shutdown too.
        for i in waiting {
            self.take(i);
        }
        if let Some(i) = settled {
            self.take(i);
            return;
        }
        // The resource served last by each pump: a busy one can't keep the
        // later ones' callbacks waiting forever.
        let (mut last_database, mut last_network) = (None::<String>, None::<String>);
        let (mut database, mut network) = (Turn::new(woken.0), Turn::new(woken.1));
        // When the callbacks' turns ended and the rest of the pass began.
        let mut rest = None::<Instant>;
        loop {
            for id in warnings.try_iter().take(8) {
                (self.log)(format!("#{id} exceeded a resource queue budget: dropping work"));
            }
            if let Some(since) = rest.take() {
                database.passed(since.elapsed());
                network.passed(since.elapsed());
            }
            // Callbacks that wait for their time get it as soon as there is
            // some, not a whole tick later.
            let wait = TICK.min(database.wait()).min(network.wait());
            match rx.recv_timeout(wait) {
                Ok(i @ In::Settle(_)) => {
                    self.take(i);
                    break;
                }
                // Those waiting behind it too, while the rest of the pass has
                // nothing to do between them ([`drain`]).
                Ok(i) => {
                    if self.take_waiting(i, &rx) {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            if let Some(time) = database.time() {
                let start = Instant::now();
                let until = start + time;
                let mut more = false;
                for (name, resource) in round(&self.running, last_database.as_deref()) {
                    last_database = Some(name.clone());
                    match resource.db.pump_until(&resource.vm, until) {
                        Ok(left) => more |= left,
                        Err(error) => (self.log)(format!("[{name}] database callback: {error}")),
                    }
                    if Instant::now() >= until {
                        more = true;
                        break;
                    }
                }
                database.took(start.elapsed(), more);
            }
            if let Some(time) = network.time() {
                let start = Instant::now();
                // All share the time.
                let order = round(&self.running, last_network.as_deref());
                let all = order.map(|(name, r)| (name.as_str(), &r.net, &*r.vm));
                let shared = crate::network::share(all, time);
                network.took(start.elapsed(), shared.more);
                // The next turn starts behind whoever ran last.
                last_network = shared.last.or(last_network);
                for (name, line) in shared.lines {
                    (self.log)(format!("[{name}] {line}"));
                }
            }
            rest = Some(Instant::now());
            for (name, r) in &self.running {
                for e in r.vm.tick() {
                    (self.log)(format!("[{name}] error: {e}"));
                }
                let mut load = r.load.get();
                load.sample(&r.vm);
                r.load.set(load);
            }
            self.do_later();
            self.joins.borrow_mut().sweep();
            self.send_player_data();
            self.sample_places();
            self.sample_scope();
            self.sample_seats();
            self.sample_world_systems();
            self.sample_npcs();
            self.sample_world_peds();
            self.sample_fires();
            self.sample_watches();
            self.sample_holds();
            self.flush_downs();
            self.sample_targets();
            self.sample_objects();
            self.sample_car_owners();
            self.projection.tick(&self.handle,&self.world);
            self.doors.borrow_mut().send(&self.handle, None);
            self.props.borrow_mut().sync(&self.handle);
        }
    }

    fn take(&mut self, i: In) {
        match i {
            In::Joined(p, attempt) => {
                // A game back under the same id before its old connection was
                // seen to go gets no `Left`: its new game starts with nothing,
                // so what the old one was told doesn't count for it.
                self.npcs.borrow_mut().left(p.id);
                self.fires.borrow_mut().forget(p.id);
                self.world_peds.borrow_mut().left(p.id);
                self.targets.borrow_mut().left(p.id);
                self.systems.borrow_mut().left(p.id);
                self.doors.borrow_mut().send(&self.handle, Some(p.id));
                self.props.borrow_mut().sync(&self.handle);
                // What is waiting goes first: the snapshot is the latest, and the
                // joiner hears nothing older after it.
                self.send_player_data();
                let snapshot = self.player_data.borrow_mut().joined(p.id, &p.key);
                self.send(snapshot);
                let snapshot = self.entity_data.borrow_mut().joined(p.id, &p.key);
                self.send_entity(snapshot);
                let on = self.attached.borrow().joined(p.id);
                send_props(&self.handle, on);
                // Only holds still valid now are told to the joiner.
                self.check_holds(Instant::now());
                let on = self.holds.borrow().joined(p.id);
                send_holds(&self.handle, on);
                let mut player = player_json(&p, None, self.handle.zone(p.id), self.handle.fluxer(p.id), None);
                // The join `player_connecting` was asked about, as `p.join` there.
                let attempt = attempt.filter(|&n| self.joins.borrow_mut().ended(n));
                if let (Some(n), Json::Object(o)) = (attempt, &mut player) {
                    o.insert("join".into(), Json::from(n));
                }
                self.fire_all("player_joined", &[player]);
                self.downs.borrow_mut().joined(p.id);
            }
            In::Wake => {}
            In::ConnectEnded(n) => {
                // Only for a join the scripts were asked about.
                if self.joins.borrow_mut().ended(n) {
                    self.fire_all("player_connecting_failed", &[Json::from(n)]);
                }
            }
            In::Settle(done) => {
                // Stop callbacks can still submit their final saves. Only then
                // seal admission and fence all four workers.
                for (name, resource) in &self.running {
                    for e in resource.vm.stopping() {
                        (self.log)(format!("[{name}] error: {e}"));
                    }
                    self.saves_follow(name, &resource.dir);
                    resource.db.stop();
                    resource.net.stop();
                }
                self.db.settle(done);
            }
            In::Left(p, reason) => {
                let player = player_json(&p, None, self.handle.zone(p.id), None, None);
                self.fire_all("player_left", &[player, Json::from(reason)]);
                let _ = self.unknown_events.remove(&p.id);
                self.locales.borrow_mut().remove(&p.id);
                self.send_player_data();
                let gone = self.player_data.borrow_mut().left(p.id, &p.key);
                self.send(gone);
                self.entity_data.borrow_mut().left(p.id, &p.key);
                self.limits.borrow_mut().left(p.id);
                self.asks.borrow_mut().left(p.id);
                self.npcs.borrow_mut().left(p.id);
                self.fires.borrow_mut().forget(p.id);
                self.world_peds.borrow_mut().left(p.id);
                self.watches.borrow_mut().left(p.id);
                self.flush_watches();
                let off = self.attached.borrow_mut().left(p.id);
                send_props(&self.handle, off);
                self.systems.borrow_mut().left(p.id);
                self.holds.borrow_mut().left(p.id);
                self.flush_holds();
                self.downs.borrow_mut().left(p.id);
                self.targets.borrow_mut().left(p.id);
                self.seats.left(p.id);
            }
            In::Died { player, killer, weapon } => {
                let p = player_json(&player, None, self.handle.zone(player.id), None, None);
                let mut death = serde_json::json!({"weapon": weapon});
                if let Some(k) = killer {
                    death["killer"] = Json::from(k);
                }
                self.fire_all("player_died", &[p, death]);
                self.holds.borrow_mut().died(player.id);
                self.flush_holds();
            }
            In::Respawned(player) => {
                let p = player_json(&player, None, self.handle.zone(player.id), None, None);
                self.fire_all("player_respawned", &[p]);
            }
            In::Fired { player, shot, .. } => {
                // Nothing is built for a server whose resources don't listen.
                if self.running.values().any(|r| r.vm.handles("player_fired")) {
                    let p = player_json(&player, None, self.handle.zone(player.id), None, None);
                    self.fire_all("player_fired", &[p, shot_json(&shot)]);
                }
            }
            In::WantedChanged {
                player,
                level,
                previous,
                ..
            } => {
                let p = player_json(&player, None, self.handle.zone(player.id), None, None);
                self.fire_all(
                    "wanted_changed",
                    &[p, serde_json::json!({"level": level, "previous": previous})],
                );
            }
            In::WantedReconcile(slot) => {
                // Take and drop the slot guard before running script handlers:
                // a `wanted_changed` callback can change wanted policy while
                // the player's queue is still full and re-enter `ToThread`.
                let coalesced = slot.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(coalesced) = coalesced
                    && coalesced.level != coalesced.previous
                {
                    let p = player_json(
                        &coalesced.player,
                        None,
                        self.handle.zone(coalesced.player.id),
                        None,
                        None,
                    );
                    self.fire_all(
                        "wanted_changed",
                        &[
                            p,
                            serde_json::json!({
                                "level": coalesced.level,
                                "previous": coalesced.previous,
                            }),
                        ],
                    );
                }
            }
            In::Arrest {
                player,
                pre_bust,
                pos,
                wanted,
                previous,
                ..
            } => {
                let p = player_json(&player, None, self.handle.zone(player.id), None, None);
                if let Some((level, before)) = pre_bust {
                    self.fire_all(
                        "wanted_changed",
                        &[
                            p.clone(),
                            serde_json::json!({"level": level, "previous": before}),
                        ],
                    );
                }
                let info =
                    serde_json::json!({"x": pos[0], "y": pos[1], "z": pos[2], "wanted": wanted});
                self.fire_all("player_busted", &[p.clone(), info]);
                self.fire_all(
                    "wanted_changed",
                    &[p, serde_json::json!({"level": 0, "previous": previous})],
                );
            }
            In::Busted {
                player,
                pos,
                wanted,
                ..
            } => {
                let p = player_json(&player, None, self.handle.zone(player.id), None, None);
                let info =
                    serde_json::json!({"x": pos[0], "y": pos[1], "z": pos[2], "wanted": wanted});
                self.fire_all("player_busted", &[p, info]);
            }
            In::PedKilled {
                player,
                model,
                weapon,
                pos,
                is_law,
                ..
            } => {
                let p = player_json(&player, None, self.handle.zone(player.id), None, None);
                self.fire_all(
                    "ped_killed",
                    &[
                        p,
                        serde_json::json!({
                            "model": format!("{model:016x}"),
                            "weapon": weapon,
                            "x": pos[0],
                            "y": pos[1],
                            "z": pos[2],
                            "is_law": is_law,
                        }),
                    ],
                );
            }
            In::ShopRobbery { player, news, .. } => {
                let p = player_json(&player, None, self.handle.zone(player.id), None, None);
                self.fire_all("shop_robbery", &[p, shop_robbery_json(&news)]);
            }
            In::Event { from, name, args, .. } if name == world_systems::READY && args.is_empty() => {
                // This game takes the world system rules: told at the next pass.
                self.systems.borrow_mut().ready(from);
            }
            In::Event { from, name, args, .. } if name == npcs::READY && args.is_empty() => {
                // This game takes the server's people: told at the next pass.
                self.npcs.borrow_mut().ready(from);
            }
            In::Event { from, name, args, .. } if name == world_peds::READY && args.is_empty() => {
                // This game takes synced world ped directives: told at the next pass.
                self.world_peds.borrow_mut().ready(from);
            }
            In::Event { from, name, args, .. } if name == fire::READY && args.is_empty() => {
                // This game takes synced server fire events.
                let zone = self.handle.zone(from);
                let fi = self.fires.borrow_mut().ready(from, zone, Instant::now());
                fire::send(&self.handle, fi);
            }
            In::Event { from, name, args, .. } if name == LOCALE_EVENT => {
                // A player's game says its language: kept for `t_for`, then told.
                let code = args.first().and_then(Json::as_str).and_then(sixm_script::locale::normalize);
                let changed = code.is_some_and(|code| self.set_locale(from, code, Instant::now()));
                if changed && let Some(code) = self.locales.borrow().get(&from).map(|(c, _)| c.clone()) {
                    self.fire_all("player_locale_changed", &[Json::from(from), Json::from(code)]);
                }
            }
            In::Event { from, name, args, .. } if name == targets::READY && args.is_empty() => {
                // This game takes the actions it may show: told at the next pass.
                self.targets.borrow_mut().ready(from);
            }
            In::Event { from, name, args, .. } if name == state_asks::ASK => self.state_asked(from, &args),
            In::Event { from, name, args, .. } if name == npcs::PRESS => {
                // A game's press on a person: checked, then the scripts hear it.
                if let Some(id) = args.first().and_then(Json::as_u64) {
                    let (zone, at) = (self.handle.zone(from), self.handle.player(from).and_then(|(_, at)| at));
                    let heard = zone.is_some_and(|zone| self.npcs.borrow_mut().press(from, id, zone, at, Instant::now()).is_ok());
                    if heard {
                        self.fire_all("npc_interact", &[Json::from(from), Json::from(id)]);
                    }
                }
            }
            In::Event { from, name, args, .. } if name == props::PRESS => {
                // A game's press on a prop: checked against where the server put it, then
                // the resource that placed it hears it, with the prop's data.
                if let Some(id) = args.first().and_then(Json::as_u64) {
                    let (zone, at) = (self.handle.zone(from), self.handle.player(from).and_then(|(_, at)| at));
                    let heard = zone.and_then(|zone| self.props.borrow_mut().press(from, id, zone, at, Instant::now()).ok());
                    if let Some(p) = heard
                        && let Some(r) = self.running.get(&p.resource).filter(|r| r.owner == p.owner)
                    {
                        for e in r.vm.fire("prop_interact", &[Json::from(from), Json::from(id), p.data]) {
                            (self.log)(format!("[{}] error: {e}", p.resource));
                        }
                    }
                }
            }
            In::Event { from, name, args, .. } if name == targets::SELECT => {
                // A game's pick of an action: checked, then its resource hears it.
                let thing = args.get(1).and_then(targets::Thing::read);
                if let (Some(id), Some(thing), Some(zone)) = (args.first().and_then(Json::as_u64), thing, self.handle.zone(from)) {
                    let at = self.handle.player(from).and_then(|(_, at)| at);
                    let (h, npcs) = (&self.handle, &self.npcs);
                    let place = |t: &targets::Thing| match *t {
                        targets::Thing::Npc(n) => npcs.borrow().get(n).map(|(_, n)| (n.zone, n.pos)),
                        targets::Thing::Car(c) => h.object(c).filter(|o| o.kind == larp_net::ObjectKind::Vehicle).map(|o| (o.zone, o.pos)),
                        targets::Thing::Player(p) => Some((h.zone(p)?, h.player(p)?.1?)),
                        _ => None,
                    };
                    let picked = self.targets.borrow_mut().select(from, id, &thing, zone, at, place, Instant::now());
                    if let Ok(p) = picked
                        && let Some(r) = self.running.get(&p.resource).filter(|r| r.owner == p.owner)
                    {
                        for e in r.vm.fire("target_selected", &[Json::from(from), Json::from(id), p.what, p.data]) {
                            (self.log)(format!("[{}] error: {e}", p.resource));
                        }
                    }
                }
            }
            In::Event { from, name, args, .. } => {
                // Dropped before any resource hears it; not a kick.
                let over = self.limits.borrow_mut().check(from, &name, Instant::now());
                if let Some(over) = over {
                    if over.report {
                        (self.log)(format!("#{from} sent event {} faster than a resource's limit: dropping", log_event_name(&name)));
                        self.fire_all("net_limited", &[Json::from(from), Json::from(name)]);
                    }
                    self.do_later();
                    return;
                }
                let mut heard = false;
                for (rname, r) in &self.running {
                    if r.vm.listens(&name) {
                        heard = true;
                        for e in r.vm.fire_net(&name, Some(from), &args) {
                            (self.log)(format!("[{rname}] error: {e}"));
                        }
                    }
                }
                if !heard {
                    let now = Instant::now();
                    let (log_name, dropped) = self
                        .unknown_events
                        .entry(from)
                        .or_insert_with(|| UnknownEventLog::new(now))
                        .sample(now);
                    if let Some(dropped) = dropped {
                        (self.log)(format!("#{from} sent {dropped} more unknown events: dropped"));
                    }
                    if log_name {
                        let name = log_event_name(&name);
                        (self.log)(format!(
                            "#{from} sent event {name}, which no resource listens for: dropped"
                        ));
                    }
                }
            }
            In::Command { from, session, queued, line, .. } => {
                if !self.handle.current_command(from, session) { return }
                self.session.set(Some((Some(session), queued)));
                if let Err(e) = self.command(from, &line) {
                    self.handle.notice(from, &e);
                }
                self.session.set(None);
            }
            In::Announce(event, args, heard) => {
                self.fire_all(&event, &args);
                let _ = heard.send(());
            }
            In::Console(line, queued, reply) => {
                self.session.set(Some((None, queued)));
                let said = self.console(&line);
                self.session.set(None);
                let _ = reply.send(said);
            }
            In::Impact { from, impact, verdict, .. } => {
                let _ = verdict.send(self.impact(from, &impact));
            }
            In::Explosion { from, blast, verdict, .. } => {
                let _ = verdict.send(self.explosion(from, &blast));
            }
            In::Connecting { who, verdict, .. } => self.connecting(who, verdict),
        }
        self.do_later();
    }

    /// A game asks to change shared data ([`state_asks`]): done, or it is told why not.
    fn state_asked(&self, from: u32, args: &[Json]) {
        use state_asks::{ANSWER, Ask, BAD_VALUE, CHANGED, Scope};
        if !self.asks.borrow_mut().take(from, Instant::now()) { return }
        let Some(ask) = Ask::read(args) else { return };
        let (id, key) = (ask.id, ask.key.as_str());
        let (mine, old) = match ask.scope {
            Scope::Player => (id == from && id != player_data::SERVER, self.player_data.borrow().get(id, key).cloned()),
            // Whose game runs it, as the server has it: not as the game says.
            Scope::Entity => (self.handle.object(id).is_some_and(|o| o.owner == from), self.entity_data.borrow().get(id, key).cloned()),
        };
        let done = self.asks.borrow().check(&ask, mine, old.as_ref()).and_then(|()| {
            match ask.scope {
                Scope::Player => self.player_data.borrow_mut().set(id, key, ask.value.clone()),
                Scope::Entity => self.entity_data.borrow_mut().set(id, key, ask.value.clone()),
            }.map_err(|_| BAD_VALUE)
        });
        match done {
            Ok(()) => {
                let old = old.unwrap_or(Json::Null);
                if old != ask.value {
                    let event = match ask.scope { Scope::Player => "player_data_asked", Scope::Entity => "entity_data_asked" };
                    self.fire_all(event, &[Json::from(from), Json::from(id), Json::from(key), ask.value, old]);
                }
            }
            Err(why) => {
                // The value only to one who may have it: whose it is.
                let now = if why == CHANGED { old.unwrap_or(Json::Null) } else { Json::Null };
                self.handle.emit(Target::Player(from), ANSWER, vec![Json::from(ask.scope.word()), Json::from(id), Json::from(key), Json::from(why), now]);
            }
        }
    }

    /// Sends the player data changed since the last time.
    fn send_player_data(&self) {
        let out = self.player_data.borrow_mut().flush();
        self.send(out);
        // Entity data: an object gone since takes its data with it.
        let mut data = self.entity_data.borrow_mut();
        if !data.is_empty() {
            // A parked world car keeps its data too.
            let alive = self.handle.objects_or_world_cars_among(data.holders());
            data.keep_only(|o| alive.contains(&o));
        }
        // A car's `tank` follows its last driver's gauge once nobody sits in
        // it, a car that had none too: the next driver's game fills its copy
        // to it. Only then, so a car being driven sends nothing; and once
        // for each reading, so a script's set after it (a refuel) stays.
        // Only cars whose reading changed are looked at (`fuel_follow`).
        let mut followed = self.followed.borrow_mut();
        let mut emptied = Vec::new();
        let mut save = |car, fuel: f32| {
            let tank = data.get(car, "tank").and_then(Json::as_f64);
            if fuel_follow::tank_differs(tank, fuel) {
                let _ = data.set(car, "tank", Json::from(f64::from(fuel)));
            }
        };
        if let Some(batch) = self.handle.take_fuel_changes(followed.seen) {
            // A parked car's last gauge, unless a refuel came after it.
            let (tanks, empty) = followed.batch(batch.changes, batch.parked, batch.readings);
            for (car, fuel) in tanks {
                save(car, fuel);
            }
            emptied = empty;
        }
        for (car, fuel) in followed.due() {
            if self
                .handle
                .object(car)
                .is_some_and(|o| o.riders == 0 && o.fuel == Some(fuel))
            {
                followed.moved(car, fuel);
                save(car, fuel);
            }
        }
        drop(followed);
        let out = data.flush();
        drop(data);
        self.send_entity(out);
        // `car_fuel_empty(car, driver)`: a driver's gauge ran a car's tank
        // empty (a parked car's last gauge too: nobody drives it then).
        for car in emptied {
            let h = &self.handle;
            let driver = h.players().iter().map(|p| p.id).find(|&id| h.seat(id) == Some(Some((car, true))));
            self.fire_all("car_fuel_empty", &[Json::from(car), driver.map_or(Json::Null, Json::from)]);
        }
    }

    fn send_entity(&self, out: Vec<entity_data::Out>) {
        for o in out {
            self.handle.emit_to_key(o.id, &o.who, entity_data::EVENT, o.args);
        }
    }

    fn send(&self, out: Vec<player_data::Out>) {
        for o in out {
            self.handle.emit_to_key(o.id, &o.who, player_data::EVENT, o.args);
        }
    }

    fn do_later(&mut self) {
        // Rounds, as a handler may ask for more (at most a few, against loops).
        for _ in 0..8 {
            let later: Vec<Later> = std::mem::take(&mut *self.later.borrow_mut());
            if later.is_empty() {
                return;
            }
            for l in later {
                match l {
                    Later::Local(name, args) => self.fire_all(&name, &args),
                    Later::Others(from, event, args) => {
                        for (name, r) in self.running.iter().filter(|(n, _)| **n != from) {
                            for e in r.vm.fire(&event, &args) {
                                (self.log)(format!("[{name}] error: {e}"));
                            }
                        }
                    }
                    Later::Execute(line) => {
                        let said = self.console(&line);
                        if !said.is_empty() {
                            self.say(said);
                        }
                    }
                }
            }
        }
    }

    /// Whether every running resource lets `from`'s impact go on.
    fn impact(&self, from: u32, impact: &Impact) -> bool {
        if !self.running.values().any(|r| r.vm.handles("impact")) {
            return true;
        }
        let args = [Json::from(from), serde_json::to_value(impact).unwrap_or(Json::Null)];
        let mut go_on = true;
        for (name, r) in &self.running {
            if !r.vm.handles("impact") {
                continue;
            }
            let (yes, errors) = r.vm.ask("impact", &args);
            for e in errors {
                (self.log)(format!("[{name}] error: {e}"));
            }
            if !yes {
                (self.log)(format!("[{name}] cancelled #{from}'s impact on {}", impact.target));
                go_on = false;
            }
        }
        go_on
    }

    /// Whether every running resource lets `from`'s blast be shown to the others.
    fn explosion(&self, from: u32, blast: &larp_net::blast::Blast) -> bool {
        if !self.running.values().any(|r| r.vm.handles("explosion")) {
            return true;
        }
        let args = [Json::from(from), serde_json::to_value(blast).unwrap_or(Json::Null)];
        let mut go_on = true;
        for (name, r) in &self.running {
            if !r.vm.handles("explosion") {
                continue;
            }
            let (yes, errors) = r.vm.ask("explosion", &args);
            for e in errors {
                (self.log)(format!("[{name}] error: {e}"));
            }
            if !yes {
                (self.log)(format!("[{name}] cancelled #{from}'s explosion"));
                go_on = false;
            }
        }
        go_on
    }

    /// Only the command's owner can veto it. Reasons are single-line.
    fn refused(&self, owner: &str, vm: &Vm, source: u32, name: &str, args: &[String]) -> Option<String> {
        if !vm.handles("command") {
            return None;
        }
        let asked = [Json::from(source), Json::from(name), Json::from(args)];
        let (refused, errors) = vm.refusal("command", &asked);
        for e in errors {
            (self.log)(format!("[{owner}] error: {e}"));
        }
        refused.map(|reason| {
            let (allowed, suppressed) = self.refusal_log.borrow_mut().note(Instant::now());
            if suppressed > 0 {
                (self.log)(format!("command refusals: {suppressed} log entries suppressed"));
            }
            if allowed {
                let name = refusal_text(name, 64);
                let owner = refusal_text(owner, 64);
                (self.log)(format!("[{owner}] refused command /{name}"));
            }
            let reason = refusal_text(&reason, MOST_REASON);
            let why = reason.trim();
            if why.is_empty() {
                format!("/{} is not allowed right now", refusal_text(name, 64))
            } else {
                why.to_owned()
            }
        })
    }

    /// Asks the resources about a joining player (`player_connecting`): the
    /// first `return false, why` refuses them; `connecting.hold` makes them
    /// wait for that resource's `connecting.done`.
    fn connecting(&self, who: Joining, verdict: connecting::Verdict) {
        // The game stopped waiting while this was queued: nobody to ask for.
        if verdict.is_closed() {
            return;
        }
        let n = who.attempt;
        if !self.joins.borrow_mut().open(n, verdict) {
            return;
        }
        self.joins.borrow_mut().remember(&who);
        let p = serde_json::json!({ "join": n, "name": who.name, "key": who.key, "fluxer": who.fluxer });
        let mut refused = None;
        for (rname, r) in &self.running {
            if !r.vm.handles("player_connecting") {
                continue;
            }
            let (why, errors) = r.vm.refusal("player_connecting", std::slice::from_ref(&p));
            for e in errors {
                (self.log)(format!("[{rname}] error: {e}"));
            }
            if let Some(why) = why {
                (self.log)(format!("[{rname}] refused {:?} joining", refusal_text(&who.name, 32)));
                refused = Some(why);
                break;
            }
        }
        self.joins.borrow_mut().asked(n, refused);
    }

    /// Tells each game that takes them the world system rules of its
    /// player, when they changed.
    fn sample_world_systems(&mut self) {
        if self.systems.borrow().idle() {
            return;
        }
        let seen: Vec<world_systems::Seen> = self
            .handle
            .players()
            .iter()
            .filter_map(|p| Some(world_systems::Seen { id: p.id, zone: self.handle.zone(p.id)? }))
            .collect();
        let out = self.systems.borrow_mut().sync(&seen);
        for (to, args) in out {
            self.handle.emit(Target::Player(to), world_systems::EVENT, args);
        }
    }

    /// A resource stopped: its world system rules and part changes go.
    fn release_systems(&self, owner: u64) {
        self.systems.borrow_mut().stopped(owner);
        if let Some(bits) = self.parts.borrow_mut().stopped(owner) {
            self.handle.set_world(|w| w.empty_parts = Some(larp_net::proto::EmptyParts(bits)));
        }
    }

    /// Tells each player's game kept down or let up, then the scripts.
    fn flush_downs(&self) {
        let out = self.downs.borrow_mut().take();
        for t in out {
            self.handle.emit_for_feature(Target::Player(t.id), larp_net::world::ATTACHED_PROPS, attached::EVENT, down::args(t.on, t.ragdoll));
            if t.changed {
                self.fire_all("player_down", &[Json::from(t.id), Json::from(t.on)]);
            }
        }
    }

    /// Brings each game up to the people of its zone, and sends what the
    /// scripts changed.
    fn sample_npcs(&mut self) {
        if self.npcs.borrow().idle() {
            return;
        }
        let seen: Vec<npcs::Seen> = {
            let n = self.npcs.borrow();
            self.handle.player_zones().into_iter().map(|(id, zone)| npcs::Seen { id, zone, takes: n.takes(id) }).collect()
        };
        let out = {
            let mut n = self.npcs.borrow_mut();
            n.sync(&seen);
            n.take()
        };
        for o in out {
            self.handle.emit(Target::Player(o.to), npcs::EVENT, o.args);
        }
    }

    /// Pushes world ped directives for each opted-in client's zone.
    fn sample_world_peds(&mut self) {
        let changes = self.handle.take_world_ped_updates();
        if !self.world_peds.borrow().has_ready() {
            return;
        }
        let players = self.handle.player_zones();
        let needs_snap = self.world_peds.borrow().needs_snapshot(&players);
        if changes.is_empty() && !needs_snap {
            self.world_peds.borrow_mut().prune(&players);
            return;
        }
        let current = if needs_snap { self.handle.world_peds() } else { Vec::new() };
        let out = self.world_peds.borrow_mut().sync(&players, &current, &changes);
        for (to, args) in out {
            self.handle.emit(Target::Player(to), world_peds::EVENT, args);
        }
    }

    /// Expires timed-out server fires and syncs each opted-in client to its zone's fires.
    fn sample_fires(&mut self) {
        if self.fires.borrow().idle() {
            return;
        }
        let players = self.handle.player_zones();
        let out = self.fires.borrow_mut().sync(&players, Instant::now());
        fire::send(&self.handle, out);
    }

    /// What the scripts asked since, then the spectate rules against the
    /// network as that left it, then what they changed.
    fn sample_watches(&mut self) {
        self.flush_watches();
        let h = self.handle.clone();
        self.watches.borrow_mut().check(|p| watch_facts(&h, p));
        self.flush_watches();
    }

    /// Has the network hide or show the spectators that changed, tells their
    /// games, then the scripts.
    fn flush_watches(&self) {
        let (out, told) = self.watches.borrow_mut().take();
        apply_watches(&self.handle, out);
        for t in told {
            let (name, args) = t.event();
            self.fire_all(name, &args);
        }
    }

    /// Brings each game that takes them up to the actions it may show.
    fn sample_targets(&mut self) {
        if self.targets.borrow().idle() {
            return;
        }
        let seen: Vec<npcs::Seen> = {
            let t = self.targets.borrow();
            self.handle.player_zones().into_iter().map(|(id, zone)| npcs::Seen { id, zone, takes: t.takes(id) }).collect()
        };
        let out = {
            let mut t = self.targets.borrow_mut();
            t.sync(&seen);
            t.take()
        };
        for o in out {
            self.handle.emit(Target::Player(o.to), targets::EVENT, o.args);
        }
    }

    /// The game's own carry from each player's state, then the attach
    /// rules, a few times a second, then what changed.
    fn sample_holds(&mut self) {
        let h = self.handle.clone();
        let players: Vec<u32> = h.players().iter().map(|p| p.id).collect();
        let now = Instant::now();
        let downs = self.downs.clone();
        // Kept down here (`down`) counts as well as their game's word.
        let facts = |p| hold_facts(&h, p).map(|f| player_attach::Facts { down: f.down || downs.borrow().held(p), ..f });
        // Both ends checked first: nothing let go is updated below.
        self.check_holds(now);
        self.holds.borrow_mut().native(&players, |p| h.carry(p), facts, |o| hold_person(&h, o), now);
        self.flush_holds();
    }

    /// The attach rules against what the server knows now, both ends of
    /// every hold (a player carried with the game's own carry by the same
    /// down as when picked up), then what changed.
    fn check_holds(&self, now: Instant) {
        let h = self.handle.clone();
        let downs = self.downs.clone();
        let facts = |p| hold_facts(&h, p).map(|f| player_attach::Facts { down: f.down || downs.borrow().held(p), ..f });
        self.holds.borrow_mut().check(facts, now);
        self.holds.borrow_mut().check_objects(facts, |o| hold_person(&h, o), now);
        self.flush_holds();
    }

    /// Sends what changed in who is attached to whom, and tells the scripts.
    fn flush_holds(&self) {
        let (out, told) = self.holds.borrow_mut().take();
        send_holds(&self.handle, out);
        for t in told {
            let (name, args) = t.event();
            self.fire_all(name, &args);
        }
    }

    fn fire_all(&self, event: &str, args: &[Json]) {
        for (name, r) in &self.running {
            for e in r.vm.fire(event, args) {
                (self.log)(format!("[{name}] error: {e}"));
            }
        }
    }

    /// Runs command line `line` for `source` (0: the console).
    fn command(&self, source: u32, line: &str) -> Result<(), String> {
        let line = line.trim().trim_start_matches('/');
        let mut words = line.split_whitespace();
        let Some(name) = words.next() else { return Ok(()) };
        let args: Vec<String> = words.map(str::to_owned).collect();
        let name = name.to_lowercase();
        for (rname, r) in &self.running {
            let Some(info) = r.vm.command_info(&name) else { continue };
            // An admin, or whoever permissions.txt allows `command.<name>`.
            if info.restricted && source != 0 && !self.is_admin(source) && !self.allowed(source, &format!("command.{name}")) {
                return Err(format!("/{name}: only an admin may"));
            }
            if source != 0 {
                if let Some(why) = self.refused(rname, &r.vm, source, &name, &args) {
                    return Err(why);
                }
            }
            return match r.vm.command(&name, source, &args, line) {
                Some(Err(e)) => {
                    (self.log)(format!("[{rname}] error in /{name}: {e}"));
                    Err(format!("/{name} failed"))
                }
                _ => Ok(()),
            };
        }
        Err(format!("unknown command /{name}"))
    }

    fn is_admin(&self, id: u32) -> bool {
        // The connection that typed the command, not one that took its place.
        let session = self.session.get().and_then(|(s, _)| s);
        id == 0 || self.handle.who(id, session).is_some_and(|(key, account)| admin_key(&self.admins, &key, account.as_ref()))
    }

    /// Whether player `id` (the connection that typed the command) may
    /// `object` by `permissions.txt`.
    fn allowed(&self, id: u32, object: &str) -> bool {
        let session = self.session.get().and_then(|(s, _)| s);
        id == 0 || self.handle.who(id, session).is_some_and(|(key, account)| player_allowed(&self.permissions, &self.admins, &key, account.as_ref(), object))
    }

    /// A console line: the resources' own commands, else a resource's.
    fn console(&mut self, line: &str) -> String {
        let (word, rest) = line.trim().split_once(' ').map_or((line.trim(), ""), |(w, r)| (w, r.trim()));
        match word {
            // The permissions' own. A player in them is `#<id>`, by their key
            // or their Fluxer account, as `admin add`.
            "add_ace" | "remove_ace" | "add_principal" | "remove_principal" | "test_ace" | "list_aces" | "list_principals" => {
                let tested = crate::permissions::test_player(&self.permissions, line, |id| {
                    let (key, account) = self.handle.who(id, None)?;
                    Some((crate::permissions::identifiers(&key, account.as_ref()), admin_key(&self.admins, &key, account.as_ref())))
                });
                if let Some(said) = tested {
                    return said;
                }
                let named = crate::permissions::with_player(line, |id| {
                    self.handle.who(id, None).filter(|(key, _)| !key.starts_with("guest:")).map(|(key, account)| match account {
                        Some(a) => larp_net::server::fluxer_admin(&a.id),
                        None => key,
                    })
                });
                crate::permissions::console(&self.permissions, &named).unwrap_or_default()
            }
            "resources" if rest == "--json" => {
                let resources: Vec<_> = self.listed().into_iter().map(|(name, _)| {
                    let (r, part) = (self.running.get(&name), self.map_parts.get(&name));
                    serde_json::json!({
                        "name": name,
                        "running": r.is_some() || part.is_some(),
                        "version": r.map(|r| r.manifest.version.as_str()).or(part.map(|p| p.version.as_str())).unwrap_or(""),
                        "kib": r.map(|r| r.vm.memory() / 1024).or(part.map(|_| 0)),
                        // Script time per second, in microseconds: null until measured.
                        "script_us_per_s": r.and_then(|r| r.load.get().per_second()).map(|d| d.as_micros() as u64),
                    })
                }).collect();
                serde_json::json!({"sixm_status": 1, "resources": resources}).to_string()
            }
            "resources" => {
                let found = self.listed();
                let lines: Vec<String> = found
                    .iter()
                    .map(|(name, auto)| match self.running.get(name) {
                        Some(r) => format!(
                            "  {name} {}: running{}, {} KiB{}{}, {}",
                            r.manifest.version,
                            if r.has_client { ", sent to players" } else { "" },
                            r.vm.memory() / 1024,
                            r.load.get().per_second().map_or(String::new(), |d| format!(", scripts {:.1} ms/s", d.as_secs_f64() * 1e3)),
                            if r.manifest.description.is_empty() { String::new() } else { format!(" ({})", r.manifest.description) },
                            r.lease.report()
                        ),
                        None if self.map_parts.contains_key(name) => {
                            let p = &self.map_parts[name];
                            format!("  {name} {}: running, sent to players near it{}", p.version,
                                if p.description.is_empty() { String::new() } else { format!(" ({})", p.description) })
                        }
                        None => format!("  {name}: stopped{}", if *auto { "" } else { " (autostart off)" }),
                    })
                    .collect();
                format!("{} resources in {}\n{}", found.len(), self.dir.display(), lines.join("\n"))
            }
            "start" | "ensure" if !rest.is_empty() => {
                let name = self.spelled(rest);
                if (self.running.contains_key(&name) || self.map_parts.contains_key(&name)) && word == "start" {
                    return format!("{name} is running (restart {name} loads it again)");
                }
                self.start(&name)
            }
            "restart" if !rest.is_empty() => self.start(&self.spelled(rest)),
            "stop" if !rest.is_empty() => self.stop(&self.spelled(rest)),
            "downloads" => self.handle.streams().status(),
            "refresh" => {
                let found = self.found_with_deps();
                let mut said = format!("{} resources: {}", found.len(), found.iter().map(|(n, _, _)| n.as_str()).collect::<Vec<_>>().join(", "));
                for problem in folders::scan(&self.dir).problems {
                    said.push('\n');
                    said.push_str(&problem);
                }
                said
            }
            _ => match self.command(0, line) {
                Ok(()) => String::new(),
                Err(e) => e,
            },
        }
    }

    /// Where the host moved the folder of a running resource while it ran (into a category, say),
    /// what it saved since goes there too, not to a folder that is gone. `was`: where it started.
    /// Where its folder was deleted, nothing waits for it any more.
    fn saves_follow(&self, name: &str, was: &Path) {
        let now = folders::now(was);
        if now != was {
            crate::store::moved(&was.join("store.json"), &now.join("store.json"));
        } else if !was.exists() && self.dir.is_dir() && crate::store::forget(&was.join("store.json")) {
            self.say(format!("[{name}] its folder is gone: what it saved last is not kept"));
        }
    }

    /// The resource `name` means: on a disk that opens a folder by any spelling (Windows), the one
    /// its folder has, so `start Police` never runs a second copy of `police`.
    fn spelled(&self, name: &str) -> String {
        if self.running.contains_key(name) || self.map_parts.contains_key(name) || !good_name(name) || !enabled(name, self.online) {
            return name.to_owned();
        }
        folders::spelled(&self.dir, name).unwrap_or_else(|| name.to_owned())
    }

    /// [`Host::found`], and those that run though their folder is gone.
    fn listed(&self) -> Vec<(String, bool)> {
        let mut out = self.found();
        for name in self.running.keys().chain(self.map_parts.keys()) {
            if !out.iter().any(|(n, _)| n == name) {
                out.push((name.clone(), true));
            }
        }
        out.sort();
        out
    }

    fn stop(&mut self, name: &str) -> String {
        match self.running.remove(name) {
            Some(r) => {
                names::release(name);
                self.handle.streams().remove(name);
                if name == VOICE_RESOURCE { self.handle.set_voice_policy(None); }
                self.refresh_wanted();
                self.refresh_world_file();
                // Not called from here on, not even by its own stopping.
                self.calls.withdraw(name);
                r.lease.seal();
                for e in r.vm.stopping() {
                    (self.log)(format!("[{name}] error: {e}"));
                }
                self.saves_follow(name, &r.dir);
                // After its last callback, which may still set a limit or place a prop.
                self.limits.borrow_mut().stopped(r.owner);
                self.asks.borrow_mut().stopped(r.owner);
                self.npcs.borrow_mut().stopped(r.owner);
                self.watches.borrow_mut().stopped(r.owner);
                self.release_systems(r.owner);
                self.props.borrow_mut().stopped(r.owner);
                let off = self.attached.borrow_mut().stopped(r.owner);
                send_props(&self.handle, off);
                let fi_off = self.fires.borrow_mut().stopped(r.owner);
                fire::send(&self.handle, fi_off);
                self.holds.borrow_mut().stopped(r.owner);
                self.downs.borrow_mut().stopped(r.owner);
                self.targets.borrow_mut().stopped(r.owner);
                // Nobody waits on a resource that is gone.
                self.joins.borrow_mut().stopped(r.owner);
                r.db.stop();
                r.net.stop();
                if r.has_client {
                    self.handle.stop_resource(name);
                }
                self.held.clear(name, &[]);
                self.lend(name, Default::default());
                self.refresh_commands();
                let stopped = [Json::from(name)];
                for (other, r) in &self.running {
                    for e in r.vm.fire("other_resource_stopping", &stopped) {
                        (self.log)(format!("[{other}] error: {e}"));
                    }
                }
                format!("{name} stopped")
            }
            None if self.stop_part(name) => format!("{name} stopped"),
            None => format!("{name} is not running"),
        }
    }

    /// Loads resource `name` (again, if running).
    fn start(&mut self, name: &str) -> String {
        self.start_with(name, None)
    }

    /// Starts `name`, from what [`parts::make`] made of it already (`made`), or making it now.
    fn start_with(&mut self, name: &str, made: Option<Result<parts::Made, String>>) -> String {
        // A start as slow as a big map part's on a busy server.
        #[cfg(test)]
        if name.starts_with("slowstart_") {
            std::thread::sleep(Duration::from_millis(300));
        }
        if !enabled(name, self.online) {
            return "online is optional: enable it in server.toml and use its exact lowercase name".into();
        }
        if !good_name(name) {
            return format!("`{name}` is no resource name (letters, digits, - and _)");
        }
        let dir = folders::place(&self.dir, name);
        // An ox_lib folder (FiveM servers keep one) isn't run: the FiveM layer
        // answers `lib` itself and skips `@ox_lib/init.lua`, and ox_lib's own
        // scripts ask for Lua 5.4 and its page for more than a game is sent.
        if name.eq_ignore_ascii_case("ox_lib") && dir.join("fxmanifest.lua").is_file() {
            return format!(
                "{name} not started: sixm answers ox_lib itself (`lib` in every FiveM resource), so its folder isn't run; it may be removed"
            );
        }
        // The client's files, checked and built before anything runs: on another thread
        // already at the server's start, or here.
        let made = made.unwrap_or_else(|| parts::make(name, &dir, &self.convars.public(), &self.net.page_requests(name), self.cache_dir().as_deref()));
        let prepared = match made {
            Ok(parts::Made::Part(part)) => return self.start_part(name, &dir, *part),
            Ok(parts::Made::Whole(p)) => *p,
            Err(e) => return format!("{name} not started: {e}"),
        };
        // Before the new copy reads them.
        if let Some(old) = self.running.get(name) {
            self.saves_follow(name, &old.dir);
        }
        let lends = prepared.lends.clone();
        self.last_owner += 1;
        let owner = self.last_owner;
        let loaded = (|| -> Result<Running, String> {
            let Prepared { manifest, fx, voice, built, variants, cached, lends: _ } = prepared;
            let Built { bundle, picks, large_models, warnings: model_warnings, area } = built;
            // No count of running resources with models, area ones or others: each game takes
            // what its model store, memory and pictures really have room for.
            let world = world_file::of(&bundle.files, name, self.running.iter()
                .filter(|(_, r)| r.manifest.world.is_some()).map(|(n, _)| n.as_str()))?;
            if world.is_some() {
                // Its own scripts may read it as they load.
                self.set_world_file(world.clone());
            }
            let store = self.handle.streams();
            let files = store.scan(name, &dir, manifest.stream, manifest.stream_required)?;
            let publication = store.preflight(name, files)?;
            for warning in model_warnings {
                self.say(format!("[{name}] warning: {warning}"));
            }
            if cached {
                self.say(format!("[{name}] client files unchanged since they were last built: taken as built"));
            }
            let log = self.log.clone();
            let vm = Vm::new(name, Limits::SERVER, move |l| log(l))?;
            vm.join(&self.calls);
            let lease = self.world.load(name)?;
            let cars = Cars(self.handle.clone(), Arc::new(()));
            self.api(&vm, cars.1.clone(), owner, picks.clone())?;
            world_cars::bind(&vm, &self.handle, cars.1.clone())?;
            // `net.time()` and `GetNetworkTime`: the clock this server's games read too.
            sixm_script::net_time::set_source(&vm, || Some(larp_net::net_clock::server_ms()))?;
            world_peds::bind(&vm, &self.handle, cars.1.clone())?;
            fire::bind(&vm, &self.handle, &self.fires, owner)?;
            // `car_fuel` and `car_set_fuel`, made of `object` and `entity_data`.
            vm.load("car_fuel", include_str!("car_fuel.luau"))?;
            vm.load("car_props", include_str!("car_props.luau"))?;
            world_file::bind(&vm, self.world_file.clone())?;
            self.bind_locale(&vm, &manifest, &bundle.files)?;
            vm.load("player_describe", include_str!("player_describe.luau"))?;
            explosions::bind(&vm, &self.handle)?;
            // An area resource without server scripts has nobody to read its maps: no copy is kept.
            if !(manifest.area && manifest.server_scripts.is_empty()) {
                maps::bind(&vm, &manifest, &bundle.files)?;
            }
            let roads = roads::bind(&vm, &self.roads, &bundle.files, &self.handle)?;
            if fx.is_none(){ areas::bind(&vm, lease.0.clone(), self.handle.clone())?; }
            let db = self.db.bind(&vm)?;
            let net = self.net.bind(&vm)?;
            store_api(&vm, dir.join("store.json"))?;
            let at = dir.clone();
            crate::data::api(&vm, move || folders::now(&at))?;
            random_api(&vm)?;
            let convars = self.convars.all();
            convar_api(&vm, convars.clone())?;
            if name == "weapons" {
                vm.set("weapon_list", read(&dir, "weapons.txt")?)?;
            }
            if let Some(fx) = &fx {
                let (later, me) = (self.later.clone(), name.to_owned());
                vm.function("__fivem", "others", move |lua, (event, args): (String, Variadic<Value>)| {
                    later.borrow_mut().push(Later::Others(me.clone(), event, to_json(lua, args)?));
                    Ok(())
                })?;
                fivem::files_api(&vm, &dir, name, &self.calls)?;
                let at = dir.clone();
                vm.fivem_kvp_at(move || folders::now(&at).join("kvp.json"))?;
                let mut info = fx.said.info("server");
                info.convars = convars;
                vm.enable_fivem(&info)?;
                vm.load("mysql", include_str!("mysql.luau"))?;
                let mut sources = Vec::new();
                for path in &manifest.server_scripts {
                    let source = read_script(&dir, path, false)?;
                    vm.load_fivem(path, &source).map_err(|e| format!("{path}: {e}"))?;
                    sources.push(source);
                }
                for note in &fx.notes {
                    self.say(format!("[{name}] {note}"));
                }
                let missing = vm.fivem_missing(sources.iter().map(String::as_str));
                if !missing.is_empty() {
                    self.say(format!("[{name}] its server scripts use what sixm doesn't have: {}", missing.join(", ")));
                }
            } else {
                for path in &manifest.server_scripts {
                    vm.load(path, &read(&dir, path)?).map_err(|e| format!("{path}: {e}"))?;
                }
            }
            let has_client = has_client(&manifest);
            store.publish(publication)?;
            if name == VOICE_RESOURCE { self.handle.set_voice_policy(voice); }
            if has_client {
                let Variants { inline, levelless, legacy, keyless } = variants.unwrap_or_else(|| Variants::of(&bundle, &manifest, &picks));
                let models = !manifest.models.is_empty();
                let area = area.map(|a| ([a.low[0].floor() as i32, a.low[1].floor() as i32, a.high[0].ceil() as i32, a.high[1].ceil() as i32],
                    Some(a.reach.ceil() as u16)));
                // Past what released games read per resource: only games that take more get it.
                let past = sixm_script::content::within_released(&bundle.files).err();
                if let Some(why) = &past {
                    self.say(format!("[{name}] past what games before uncapped content read per resource ({why}): \
                        those players are told to update"));
                }
                self.handle.set_needs_uncapped(name, past.is_some());
                self.handle.set_area_cost(name, area.is_some().then(|| area_cost(&bundle, &manifest)));
                // An area resource's files are kept on disk ([`HeldFiles`]), read when a game asks.
                let mut files = Vec::new();
                let say = |l: String| self.say(l);
                let mut hold = |b: Bundle, kind: &str| -> Held {
                    if area.is_none() {
                        return Held::Here(b);
                    }
                    let (held, at) = self.held.keep(b, kind, &say);
                    files.extend(at);
                    held
                };
                let (bundle, inline, legacy, keyless, levelless) = (hold(bundle, "main"), inline.map(|b| hold(b, "inline")),
                    legacy.map(|b| hold(b, "legacy")), keyless.map(|b| hold(b, "keyless")), levelless.map(|b| hold(b, "levelless")));
                // Every variant in one go: what each game had is noted before any of them changes.
                self.handle.start_resource_held(bundle, inline, legacy, keyless, levelless, large_models, models, area);
                // What an earlier start of it kept goes now that games are told of these.
                self.held.clear(name, &files);
            } else {
                self.held.clear(name, &[]);
            }
            Ok(Running {
                db,
                net,
                lease,
                load: std::cell::Cell::new(sixm_script::Load::new(&vm)),
                vm: std::rc::Rc::new(vm),
                manifest,
                has_client,
                world_file: world,
                picks,
                _cars: cars,
                _roads: roads,
                owner,
                dir: dir.clone(),
            })
        })();
        match loaded {
            Ok(r) => {
                let again = self.running.contains_key(name);
                let had_client = self.running.get(name).is_some_and(|o| o.has_client);
                if let Some(old) = self.running.remove(name) {
                    self.calls.withdraw(name);
                    old.lease.seal();
                    for e in old.vm.stopping() {
                        (self.log)(format!("[{name}] error: {e}"));
                    }
                    self.saves_follow(name, &old.dir);
                    // After its last callback, which may still set a limit or place a prop.
                    self.limits.borrow_mut().stopped(old.owner);
                    self.asks.borrow_mut().stopped(old.owner);
                    self.npcs.borrow_mut().stopped(old.owner);
                    self.watches.borrow_mut().stopped(old.owner);
                    self.release_systems(old.owner);
                    self.props.borrow_mut().stopped(old.owner);
                    let off = self.attached.borrow_mut().stopped(old.owner);
                    send_props(&self.handle, off);
                    let fi_off = self.fires.borrow_mut().stopped(old.owner);
                    fire::send(&self.handle, fi_off);
                    self.holds.borrow_mut().stopped(old.owner);
                    self.downs.borrow_mut().stopped(old.owner);
                    self.targets.borrow_mut().stopped(old.owner);
                    // The new copy can take its own holds before the old one stops.
                    self.joins.borrow_mut().stopped(old.owner);
                    old.db.stop();
                    old.net.stop();
                    let stopped = [Json::from(name)];
                    for (other, r) in &self.running {
                        for e in r.vm.fire("other_resource_stopping", &stopped) {
                            (self.log)(format!("[{other}] error: {e}"));
                        }
                    }
                }
                // A part of a map until now: it runs scripts from here on.
                let part = self.map_parts.remove(name);
                if part.is_some() {
                    self.tell_others("other_resource_stopping", name);
                }
                if (had_client || part.is_some()) && !r.has_client {
                    self.handle.stop_resource(name);
                }
                let what = format!(
                    "{name} {}{}: {} server, {} client scripts",
                    r.manifest.version,
                    if again || part.is_some() { " restarted" } else { " started" },
                    r.manifest.server_scripts.len(),
                    r.manifest.client_scripts.len()
                );
                r.db.activate();
                self.lend(name, lends);
                names::commit(name, &r.picks);
                for (model, key) in names::given(name) {
                    self.say(format!("[{name}] model {model:?} is on donor {key:#018x}"));
                }
                if let Some(weather) = r.world_file.as_ref().and_then(|w| w.weather.as_deref())
                    && let Err(e) = crate::weather::choose(&self.handle, weather, true)
                {
                    self.say(format!("[{name}] {e}"));
                }
                self.running.insert(name.to_owned(), r);
                self.refresh_wanted();
                self.refresh_world_file();
                // Only now: a resource that failed to start was never callable.
                self.calls.publish(&self.running[name].vm);
                self.refresh_commands();
                let r = &self.running[name];
                // Players already in, for a resource that greets them.
                for e in r.vm.fire("resource_started", &[Json::from(name)]) {
                    (self.log)(format!("[{name}] error: {e}"));
                }
                let started = [Json::from(name)];
                for (other, r) in &self.running {
                    if other != name {
                        for e in r.vm.fire("other_resource_started", &started) {
                            (self.log)(format!("[{other}] error: {e}"));
                        }
                    }
                }
                what
            }
            Err(e) => {
                // What its scripts set before they failed goes with them.
                self.limits.borrow_mut().stopped(owner);
                self.asks.borrow_mut().stopped(owner);
                self.npcs.borrow_mut().stopped(owner);
                self.watches.borrow_mut().stopped(owner);
                self.release_systems(owner);
                self.props.borrow_mut().stopped(owner);
                let off = self.attached.borrow_mut().stopped(owner);
                send_props(&self.handle, off);
                let fi_off = self.fires.borrow_mut().stopped(owner);
                fire::send(&self.handle, fi_off);
                self.holds.borrow_mut().stopped(owner);
                self.downs.borrow_mut().stopped(owner);
                self.targets.borrow_mut().stopped(owner);
                self.joins.borrow_mut().stopped(owner);
                self.refresh_world_file();
                format!("{name} not started: {e}")
            }
        }
    }

    /// Wanted levels are off while any running resource's manifest says
    /// `wanted = false`.
    /// The map this server runs on now, for `world.map()` and the hub.
    fn set_world_file(&self, world: Option<Arc<sixm_script::world_file::World>>) {
        self.handle.set_other_map(world.is_some());
        *self.world_file.lock().unwrap_or_else(|e| e.into_inner()) = world;
    }

    fn refresh_world_file(&self) {
        self.set_world_file(self.running.values().find_map(|r| r.world_file.clone()));
    }

    fn refresh_wanted(&self) {
        let off = self.running.values().map(|r| r.manifest.wanted).chain(self.map_parts.values().map(|p| p.wanted)).any(|w| w == Some(false));
        self.handle.set_resource_wanted(!off);
    }

    fn refresh_commands(&self) {
        let mut all = Vec::new();
        for (rname, r) in &self.running {
            for c in r.vm.commands() {
                all.push((c, rname.clone()));
            }
        }
        *self.commands.borrow_mut() = all;
    }

    /// Keeps `from`'s language: true when it is new for them. A player
    /// changing it faster than [`LOCALE_EVERY`] is not heard.
    fn set_locale(&self, from: u32, code: String, now: Instant) -> bool {
        let mut all = self.locales.borrow_mut();
        match all.get(&from) {
            Some((had, _)) if *had == code => false,
            Some((_, at)) if now.saturating_duration_since(*at) < LOCALE_EVERY => false,
            _ => {
                all.insert(from, (code, now));
                true
            }
        }
    }

    /// `locale.*`, `t`, `t_for` and `player_locale` for a resource, with the
    /// language files in its bundle.
    fn bind_locale(&self, vm: &Vm, manifest: &Manifest, files: &BTreeMap<String, String>) -> Result<(), String> {
        use sixm_script::locale;
        let default = manifest.default_locale()?;
        let (strings, warnings) = locale::Strings::load(files.iter().map(|(p, t)| (p.as_str(), t.as_str())), &default);
        for w in warnings {
            self.say(format!("[{}] warning: {w}", vm.name()));
        }
        let all = self.locales.clone();
        let here = default.clone();
        locale::bind(
            vm,
            std::rc::Rc::new(strings),
            locale::Readers {
                here: std::rc::Rc::new(move || here.clone()),
                player: Some(std::rc::Rc::new(move |id| {
                    let id = u32::try_from(id).ok()?;
                    all.borrow().get(&id).map(|(code, _)| code.clone())
                })),
            },
        )
    }

    /// The server's functions for a resource's scripts.
    fn api(
        &self,
        vm: &Vm,
        instance: Arc<()>,
        owner: u64,
        picks: BTreeMap<String, u64>,
    ) -> Result<(), String> {
        doors::bind(vm, self.doors.clone(), self.handle.world().empty_world)?;
        spectate_api(vm, &self.handle, &self.watches, owner)?;
        world_system_api(vm, &self.handle, &self.systems, &self.parts, owner)?;
        props::bind(vm, self.props.clone(), owner, picks)?;
        {
            // The join number: `p.join` of `player_connecting`, or that table.
            fn join_of(v: &Value) -> mlua::Result<u32> {
                let n = match v {
                    Value::Table(t) => t.raw_get::<Value>("join")?,
                    other => other.clone(),
                };
                match n {
                    Value::Integer(n) => u32::try_from(n).ok(),
                    Value::Number(n) if n.fract() == 0.0 && (0.0..=u32::MAX as f64).contains(&n) => Some(n as u32),
                    _ => None,
                }
                .ok_or_else(|| mlua::Error::runtime("a joining player (from player_connecting) is needed"))
            }
            let joins = self.joins.clone();
            vm.function("connecting", "hold", move |_, p: Value| {
                Ok(joins.borrow_mut().hold(join_of(&p)?, owner))
            })?;
            let joins = self.joins.clone();
            vm.function("connecting", "done", move |_, (p, why): (Value, Option<String>)| {
                Ok(joins.borrow_mut().done(join_of(&p)?, owner, why))
            })?;
            // `is_admin` and `permission.allowed` for them: they have no number yet.
            let (joins, admins) = (self.joins.clone(), self.admins.clone());
            vm.function("connecting", "is_admin", move |_, p: Value| {
                let (n, joins) = (join_of(&p)?, joins.borrow());
                let who = joins.who(n);
                Ok(who.is_some_and(|(key, account)| admin_key(&admins, key, account.as_ref())))
            })?;
            let (joins, admins) = (self.joins.clone(), self.admins.clone());
            let permissions = self.permissions.clone();
            vm.function(
                "connecting",
                "allowed",
                move |_, (p, object): (Value, String)| {
                    let (n, joins) = (join_of(&p)?, joins.borrow());
                    let who = joins.who(n);
                    Ok(crate::permissions::valid_name(&object)
                        && who.is_some_and(|(key, account)| {
                            player_allowed(&permissions, &admins, key, account.as_ref(), &object)
                        }))
                },
            )?;
        }
        if vm.name() == VOICE_RESOURCE {
            let h = self.handle.clone();
            vm.function("voice", "set_mode", move |_, (id, mode): (u32, u8)| {
                Ok(h.set_voice_mode(id, mode))
            })?;
            // voice.set_route(id, talk, hears, near, team): talk on channel
            // `talk` (nil: to no one), hear `hears` at any distance and
            // `near` near the talker, team key on `team`; no `hears` puts
            // them back on the server's default.
            let h = self.handle.clone();
            vm.function(
                "voice",
                "set_route",
                move |_,
                      (id, talk, hears, near, team): (
                    u32,
                    Option<u32>,
                    Option<Vec<u32>>,
                    Option<Vec<u32>>,
                    Option<u32>,
                )| {
                    Ok(h.set_voice_route(
                        id,
                        hears.map(|hears| VoiceRoute {
                            talk,
                            hears,
                            near: near.unwrap_or_default(),
                            team,
                        }),
                    ))
                },
            )?;
            let h = self.handle.clone();
            vm.function("voice", "audience", move |_, id: u32| {
                Ok(h.voice_audience(id))
            })?;
            let h = self.handle.clone();
            vm.function("voice", "on_channels", move |_, id: u32| {
                Ok(h.voice_on_channels(id))
            })?;
            let h = self.handle.clone();
            vm.function(
                "voice",
                "join",
                move |_, (id, channel, how): (u32, u32, Option<String>)| {
                    // No word is "talk", as it was before there were words; one that is not a word joins no one.
                    let how = match how.as_deref() {
                        None => Some(VoiceHow::Talk),
                        Some(word) => VoiceHow::parse(word),
                    };
                    Ok(how.is_some_and(|how| h.join_voice_channel_as(id, channel, how)))
                },
            )?;
            let h = self.handle.clone();
            vm.function("voice", "leave", move |_, (id, channel): (u32, u32)| Ok(h.leave_voice_channel(id, channel)))?;
            // voice.silence(id, on): staff mute a player for everyone (the
            // server passes on none of their voice) or lift it; voice.silenced
            // reads it. Ends when they leave.
            let h = self.handle.clone();
            vm.function("voice", "silence", move |_, (id, on): (u32, bool)| Ok(h.set_voice_silenced(id, on)))?;
            let h = self.handle.clone();
            vm.function("voice", "silenced", move |_, id: u32| Ok(h.voice_silenced(id)))?;
        }
        let h = self.handle.clone();
        vm.function("net", "emit", move |lua, (target, name, args): (i64, String, Variadic<Value>)| {
            if let Some(why) = own_event_hint(&name) {
                return Err(mlua::Error::runtime(format!("net.emit: {name} is the server's own ({why})")));
            }
            let to = if target < 0 { Target::All } else { Target::Player(target as u32) };
            h.emit(to, &name, to_json(lua, args)?);
            Ok(())
        })?;
        let data = self.player_data.clone();
        vm.function("player_data", "set", move |lua, (id, key, value): (u32, String, Value)| {
            let value = to_json(lua, Variadic::from_iter([value]))?.pop().unwrap_or(Json::Null);
            if let Some(why) = player_data::bad_key(&key) {
                return Err(mlua::Error::runtime(format!("player_data.set: {why}")));
            }
            Ok(match data.borrow_mut().set(id, &key, value) {
                Ok(()) => (true, None),
                Err(why) if why == "no such player" => (false, Some(why)),
                Err(why) => return Err(mlua::Error::runtime(format!("player_data.set: {why}"))),
            })
        })?;
        let data = self.player_data.clone();
        vm.function("player_data", "get", move |lua, (id, key): (u32, String)| {
            match data.borrow().get(id, &key) {
                Some(v) => sixm_script::to_lua(lua, v),
                None => Ok(Value::Nil),
            }
        })?;
        let data = self.player_data.clone();
        vm.function("player_data", "private", move |_, (id, key, on): (u32, String, Option<bool>)| {
            if let Some(why) = player_data::bad_key(&key) {
                return Err(mlua::Error::runtime(format!("player_data.private: {why}")));
            }
            Ok(match data.borrow_mut().set_private(id, &key, on.unwrap_or(true)) {
                Ok(()) => (true, None),
                Err(why) if why == "no such player" => (false, Some(why)),
                Err(why) => return Err(mlua::Error::runtime(format!("player_data.private: {why}"))),
            })
        })?;
        let (data, h, followed) = (self.entity_data.clone(), self.handle.clone(), self.followed.clone());
        vm.function("entity_data", "set", move |lua, (obj, key, value): (u32, String, Value)| {
            let value = to_json(lua, Variadic::from_iter([value]))?.pop().unwrap_or(Json::Null);
            if let Some(why) = entity_data::bad_key(&key) {
                return Err(mlua::Error::runtime(format!("entity_data.set: {why}")));
            }
            // A parked world car or world ped keeps its data: it is made again under its id.
            if !value.is_null() && h.object(obj).is_none() && h.world_car(obj).is_none() && h.world_ped(obj).is_none() {
                return Ok((false, Some("no such object".to_owned())));
            }
            let locked = value == Json::Bool(true);
            Ok(match data.borrow_mut().set(obj, &key, value) {
                Ok(()) => {
                    // A car's lock (`car_lock`) is the server's too: no
                    // player's game takes it or sits at its wheel past it.
                    if key == "locked" {
                        h.set_car_locked(obj, locked);
                    }
                    if key == "trunk_locked" {
                        h.set_car_trunk_locked(obj, locked);
                    }
                    // A script's tank (a refuel, `car_set_fuel`): the gauge
                    // read before it no longer follows onto the car.
                    if key == "tank" {
                        followed.borrow_mut().retire(obj, h.retire_car_fuel(obj));
                    }
                    (true, None)
                }
                Err(why) => return Err(mlua::Error::runtime(format!("entity_data.set: {why}"))),
            })
        })?;
        let data = self.entity_data.clone();
        vm.function("entity_data", "get", move |lua, (obj, key): (u32, Option<String>)| {
            let data = data.borrow();
            match key {
                Some(key) => data.get(obj, &key).map_or(Ok(Value::Nil), |v| sixm_script::to_lua(lua, v)),
                None => sixm_script::to_lua(lua, &Json::Object(data.all(obj).map(|m| m.clone().into_iter().collect()).unwrap_or_default())),
            }
        })?;
        // player_data.allow(key, rule?) / entity_data.allow(key, rule?): games may ask to
        // change that key on their own player / on an object they run; `false` for
        // the rule closes it again.
        for (table, scope) in [("player_data", state_asks::Scope::Player), ("entity_data", state_asks::Scope::Entity)] {
            let asks = self.asks.clone();
            vm.function(table, "allow", move |lua, (key, rule): (String, Value)| {
                let fail = |why: String| mlua::Error::runtime(format!("{table}.allow: {why}"));
                if rule == Value::Boolean(false) { return Ok(asks.borrow_mut().close(owner, scope, &key)); }
                let rule = to_json(lua, Variadic::from_iter([rule]))?.pop().unwrap_or(Json::Null);
                let rule = state_asks::Rule::read(&rule).map_err(fail)?;
                asks.borrow_mut().allow(owner, scope, &key, rule).map_err(fail)?;
                Ok(true)
            })?;
        }
        let data = self.player_data.clone();
        vm.function("player_data", "is_private", move |_, (id, key): (u32, String)| Ok(data.borrow().is_private(id, &key)))?;
        npc_api(vm, &self.npcs, owner)?;
        props_api(vm, &self.handle, &self.attached, owner)?;
        holds_api(vm, &self.handle, &self.holds, owner)?;
        down_api(vm, &self.handle, &self.downs, owner)?;
        target_api(vm, &self.targets, owner)?;
        let limits = self.limits.clone();
        vm.function("net", "limit", move |_, (name, count, ms): (Value, Value, Value)| {
            let fail = |why: &str| mlua::Error::runtime(format!("net.limit: {why}"));
            let Value::String(name) = name else { return Err(fail("the event's name is a string")) };
            let name = name.to_str().map_err(|_| fail("the event's name is UTF-8 text"))?.to_owned();
            if count.is_nil() {
                return Ok(limits.borrow_mut().clear(owner, &name));
            }
            let count = whole(&count).and_then(|n| u32::try_from(n).ok()).ok_or_else(|| fail("count is a whole number, or nil to take the limit away"))?;
            let ms = whole(&ms).ok_or_else(|| fail("ms is a whole number of milliseconds"))?;
            limits.borrow_mut().set(owner, &name, count, ms).map_err(|why| fail(&why))?;
            Ok(true)
        })?;
        let h = self.handle.clone();
        vm.function("", "players", move |lua, ()| {
            let list: Vec<Json> = h.players().iter().map(|p| {
                let mut j = player_json(p, h.player(p.id).and_then(|(_, pos)| pos), h.zone(p.id), h.fluxer(p.id), h.seat(p.id));
                with_weapon(&mut j, h.weapon(p.id));
                with_carried(&mut j, h.carried(p.id));
                with_health(&mut j, h.health(p.id), h.armour(p.id), h.max_health(p.id));
                with_motion(&mut j, h.motion(p.id));
                with_ping(&mut j, h.ping(p.id));
                with_online(&mut j, h.online(p.id));
                j
            }).collect();
            sixm_script::to_lua(lua, &Json::Array(list))
        })?;
        if vm.name() == "moderation" {
            let (h, admins, session) = (self.handle.clone(), self.admins.clone(), self.session.clone());
            let moves = std::rc::Rc::new(std::cell::RefCell::new(larp_net::server::Moves::default()));
            let (step, step_handle, step_admins) = (moves.clone(), h.clone(), admins.clone());
            let (refuse, refuse_handle) = (moves.clone(), h.clone());
            // A game's refusal of the move it was asked for (its own words).
            vm.function("", "move_refused", move |_, (src, reason): (u32, String)| {
                refuse.borrow_mut().refused(&refuse_handle, src, &reason);
                Ok(())
            })?;
            vm.function("", "step_move_group", move |_, enabled: bool| {
                let roles = step_admins.read().unwrap_or_else(|e| e.into_inner());
                Ok(step.borrow_mut().step_group(&step_handle, &roles, enabled))
            })?;
            let permissions = self.permissions.clone();
            vm.function("", "moderate", move |_, (src, action, id, reason, selected): (u32, String, u32, String, Option<String>)| {
                let Some(context) = session.get() else { return Ok("Run this command directly.".to_owned()) };
                if (src == 0) != context.0.is_none() { return Ok("Admin access required.".to_owned()) }
                // A player permissions.txt allows the command (command.kick)
                // acts as an admin for it: never against an admin, and
                // moving players stays the admins'. Asked before the admins
                // are locked below.
                let by_permission = moderation_command(&action)
                    .filter(|_| src != 0)
                    .and_then(|command| h.who(src, context.0).filter(|(key, account)| {
                        player_allowed(&permissions, &admins, key, account.as_ref(), &format!("command.{command}"))
                    }))
                    .map(|(key, _)| key);
                let roles = admins.read().unwrap_or_else(|e| e.into_inner());
                if let Some(key) = by_permission {
                    let mut roles = roles.clone();
                    roles.insert(key);
                    return Ok(h.moderate(src, context, &roles, &action, id, &reason, selected.as_deref()));
                }
                if action == "tp_group" {
                    return Ok(moves.borrow_mut().start_group(&h, &roles, context, src, id, reason == "force"));
                }
                if matches!(action.as_str(), "goto" | "bring" | "acceptbring" | "tp") {
                    return Ok(moves.borrow_mut().run(&h, &roles, context, src, &action, id, &reason));
                }
                Ok(h.moderate(src, context, &roles, &action, id, &reason, selected.as_deref()))
            })?;
        }
        let h = self.handle.clone();
        vm.function("", "player", move |lua, id: u32| match h.player(id) {
            Some((p, pos)) => {
                let mut j = player_json(&p, pos, h.zone(id), h.fluxer(id), h.seat(id));
                with_weapon(&mut j, h.weapon(id));
                with_carried(&mut j, h.carried(id));
                with_health(&mut j, h.health(id), h.armour(id), h.max_health(id));
                with_motion(&mut j, h.motion(id));
                with_ping(&mut j, h.ping(id));
                with_online(&mut j, h.online(id));
                sixm_script::to_lua(lua, &j)
            }
            None => Ok(Value::Nil),
        })?;
        let h = self.handle.clone();
        vm.function("", "notice", move |_, (id, text): (u32, String)| {
            h.notice(id, &text);
            Ok(())
        })?;
        let h = self.handle.clone();
        vm.function("", "kick", move |_, (id, reason): (u32, Option<String>)| Ok(h.kick(id, reason.as_deref().unwrap_or("kicked"))))?;
        let h = self.handle.clone();
        // The model is a string: a Lua number can't hold 64 bits.
        let fleet = instance.clone();
        // The same token holds the start zone this resource chose, if it did.
        let holder = instance.clone();
        // And the server's radio station it put on the air: it goes off when
        // this resource stops.
        {
            let (sh, station_holder) = (self.handle.clone(), instance.clone());
            vm.function("station", "set", move |_, (name, url, volume): (String, String, Option<f64>)| {
                Ok(match crate::station::Config::new(&name, &url, volume) {
                    Ok(config) => {
                        crate::station::set(&sh, &station_holder, config);
                        (true, None)
                    }
                    Err(why) => (false, Some(why)),
                })
            })?;
            let (sh, station_holder) = (self.handle.clone(), instance.clone());
            vm.function("station", "clear", move |_, ()| Ok(crate::station::clear(&sh, &station_holder)))?;
            vm.function("station", "get", move |lua, ()| match crate::station::get() {
                Some((c, status)) => sixm_script::to_lua(lua, &serde_json::json!({
                    "name": c.name, "url": c.url, "volume": c.volume,
                    "state": status.state, "error": status.error, "listeners": status.listeners,
                })),
                None => Ok(Value::Nil),
            })?;
        }
        // And any god mode anticheat exemptions held by this resource.
        let anticheat_holder = instance.clone();
        vm.function("", "spawn_car", move |_, (id, model, options): (u32, String, Value)| {
            let (mut handoff, mut place, mut version) = (false, None, Some(0));
            if let Value::Table(t) = &options {
                handoff = matches!(t.raw_get::<Value>("handoff")?, Value::Boolean(true));
                // `at = {x, y, z}` and `heading` (degrees): a held car there.
                if let Value::Table(at) = t.raw_get::<Value>("at")? {
                    let pos: [f32; 3] = [at.raw_get(1)?, at.raw_get(2)?, at.raw_get(3)?];
                    let heading: Option<f32> = t.raw_get("heading")?;
                    place = Some((pos, heading.unwrap_or(0.)));
                }
                // One of the model's presets: its police version, say. Only a
                // held car carries looks, so without `handoff` it is refused.
                if let Some(hex) = t.raw_get::<Option<String>>("version")? {
                    if !handoff {
                        return Err(mlua::Error::runtime("spawn_car: version needs handoff=true"));
                    }
                    version = u32::from_str_radix(&hex, 16).ok();
                }
            }
            let Some(version) = version else { return Ok(None) };
            Ok(u64::from_str_radix(&model, 16).ok().and_then(|model| {
                // Without a handoff, `at` places a plain car: it replaces nothing.
                if handoff { h.spawn_held_car_at(&fleet, id, model, place, version) } else { h.spawn_car_at(id, model, place) }
            }))
        })?;
        let (h, mine) = (self.handle.clone(), instance.clone());
        vm.function("", "remove_held_car", move |_, id: u32| {
            Ok(h.remove_held_car(&instance, id))
        })?;
        let h = self.handle.clone();
        // A world car only if it is this resource's, as `world_car.remove`.
        vm.function("", "remove_object", move |_, object: u32| Ok(h.remove_object_for(&mine, object)))?;
        let h = self.handle.clone();
        vm.function("", "set_car_looks", move |lua, (object, looks): (u32, Value)| {
            let set = lua
                .from_value::<CarLooks>(looks)
                .map_err(|_| "give {kit, parts = {{slot, item}, ...}, dirt}, hashes as hex strings")
                .and_then(CarLooks::checked);
            Ok(match set.and_then(|set| h.set_car_looks(object, set)) {
                Ok(_) => (true, None),
                Err(why) => (false, Some(why)),
            })
        })?;
        let h = self.handle.clone();
        vm.function("", "car_looks", move |lua, object: u32| {
            match h.car_looks(object) {
                Some(looks) => sixm_script::to_lua(lua, &car_looks_json(&looks)),
                None => Ok(Value::Nil),
            }
        })?;
        let h = self.handle.clone();
        vm.function("", "car_model", move |_, object: u32| Ok(h.car_model(object).map(|m| format!("{m:016x}"))))?;
        let h = self.handle.clone();
        vm.function("", "objects", move |lua, ()| {
            let list: Vec<Json> = h.objects().iter().map(object_json).collect();
            sixm_script::to_lua(lua, &Json::Array(list))
        })?;
        let h = self.handle.clone();
        let observer = holder.clone();
        vm.function("", "set_spectator", move |_, (id, on, at): (u32, bool, Option<mlua::Table>)| {
            let point = match at {
                Some(t) => Some([t.get("x")?, t.get("y")?, t.get("z")?]),
                None => None,
            };
            Ok(h.set_spectator(&observer, id, on, point))
        })?;
        let h = self.handle.clone();
        vm.function("", "object", move |lua, id: u32| match h.object(id) {
            Some(o) => sixm_script::to_lua(lua, &object_json(&o)),
            None => Ok(Value::Nil),
        })?;
        let h = self.handle.clone();
        vm.function("", "set_zone", move |_, (id, zone): (u32, u32)| Ok(h.set_zone(id, zone)))?;
        let h = self.handle.clone();
        vm.function("", "set_join_zone", move |_, (zone, own): (u32, Option<bool>)| Ok(h.set_join_zone(&holder, zone, own.unwrap_or(false))))?;
        // How far others are synced to one player, and how far one shared
        // object is synced (m, kept within 50 to 2000); nil: the server's own.
        let h = self.handle.clone();
        vm.function("", "set_player_sync_distance", move |_, (id, m): (u32, Option<f32>)| Ok(h.set_player_sync_distance(id, m)))?;
        let h = self.handle.clone();
        vm.function("", "set_object_sync_distance", move |_, (obj, m): (u32, Option<f32>)| Ok(h.set_object_sync_distance(obj, m)))?;
        let h = self.handle.clone();
        vm.function("", "sync_distance", move |_, ()| Ok(h.sync_distance()))?;
        let h = self.handle.clone();
        vm.function("", "set_zone_ambient", move |_, (zone, on): (u32, bool)| { h.set_zone_ambient(zone, on); Ok(()) })?;
        let h = self.handle.clone();
        vm.function("", "set_object_zone", move |_, (obj, zone): (u32, u32)| Ok(h.set_object_zone(obj, zone)))?;
        let h = self.handle.clone();
        vm.function("", "set_zone_lockdown", move |_, (zone, mode): (u32, String)| {
            let mode = larp_net::server::Lockdown::from_word(&mode);
            if let Some(mode) = mode { h.set_zone_lockdown(zone, mode); }
            Ok(mode.is_some())
        })?;
        let h = self.handle.clone();
        vm.function("", "zone_lockdown", move |_, zone: u32| Ok(h.zone_lockdown(zone).word()))?;
        let h = self.handle.clone();
        vm.function(
            "",
            "set_zone_wanted",
            move |_, (zone, on): (u32, Option<bool>)| {
                h.set_zone_wanted(zone, on);
                Ok(())
            },
        )?;
        let (h, admins) = (self.handle.clone(), self.admins.clone());
        vm.function("", "is_admin", move |_, id: u32| Ok(id == 0 || h.who(id, None).is_some_and(|(key, account)| admin_key(&admins, &key, account.as_ref()))))?;
        // permissions.txt, read only: changed by the console's add_ace and the rest.
        let (h, admins, permissions) = (self.handle.clone(), self.admins.clone(), self.permissions.clone());
        vm.function("permission", "allowed", move |_, (id, object): (u32, String)| {
            Ok(id == 0
                || (crate::permissions::valid_name(&object)
                    && h.who(id, None).is_some_and(|(key, account)| player_allowed(&permissions, &admins, &key, account.as_ref(), &object))))
        })?;
        let permissions = self.permissions.clone();
        vm.function("permission", "principal_allowed", move |_, (principal, object): (String, String)| {
            Ok(crate::permissions::valid_name(&principal)
                && crate::permissions::valid_name(&object)
                && permissions.read().unwrap_or_else(|e| e.into_inner()).principal_allowed(&principal, &object))
        })?;
        let h = self.handle.clone();
        vm.function("anticheat", "exempt", move |_, (id, on): (u32, bool)| {
            Ok(h.set_anticheat_exempt(&anticheat_holder, id, on))
        })?;
        let h = self.handle.clone();
        vm.function("anticheat", "note_heal", move |_, id: u32| {
            Ok(h.note_anticheat_heal(id))
        })?;
        // Which families of the F9 console's tools player `id` may use (`[console]`).
        let (h, admins) = (self.handle.clone(), self.admins.clone());
        vm.function("", "console_access", move |lua, id: u32| {
            let Some((key, account)) = h.who(id, None) else { return Ok(Value::Nil) };
            let bits = h.console().bits(admin_key(&admins, &key, account.as_ref()));
            sixm_script::to_lua(lua, &larp_net::proto::ConsoleAccess::table(bits))
        })?;
        // The chat resource's admin tags, as `[admin_tag]` sets them.
        if vm.name() == "chat" {
            let tag = serde_json::to_value(&self.admin_tag).map_err(|e| e.to_string())?;
            vm.function("chat", "admin_tag", move |lua, ()| {
                sixm_script::to_lua(lua, &tag)
            })?;
        }
        let h = self.handle.clone();
        vm.function("world", "get", move |lua, ()| {
            let w = h.world();
            let weather = crate::weather::name_of(w.weather).map_or_else(|| format!("0x{:08x}", w.weather), str::to_owned);
            sixm_script::to_lua(lua, &serde_json::json!({
                "hour": w.hour, "minute": w.minute, "minute_ms": w.ms_per_minute,
                "weather": weather, "cycle": crate::weather::cycling(),
                "traffic": w.traffic.map_or(1.0, |v| v.value()),
                "people": w.people.map_or(1.0, |v| v.value()),
                "nameplates": w.nameplates != Some(false),
                "wanted": w.effective_wanted(),
                "wanted_ai": w.effective_wanted(),
                "max_wanted": w.max_wanted.unwrap_or(larp_net::MAX_WANTED_LEVEL).min(larp_net::MAX_WANTED_LEVEL),
                "cops": w.cops != Some(false),
                "blocked_peds": w.blocked_peds.map(|b| b.hexes()).unwrap_or_default(),
            }))
        })?;
        // The setters answer true, or false and why.
        let h = self.handle.clone();
        vm.function("world", "set_traffic", move |_, value: f64| Ok(set_density(&h, value, |w, v| w.traffic = Some(v))))?;
        let h = self.handle.clone();
        vm.function("world", "set_people", move |_, value: f64| Ok(set_density(&h, value, |w, v| w.people = Some(v))))?;
        // Nothing is sent when it is already so, so a script may call it every tick.
        let h = self.handle.clone();
        vm.function("world", "set_nameplates", move |_, on: bool| {
            h.set_world(|w| w.nameplates = Some(on));
            Ok(true)
        })?;
        let h = self.handle.clone();
        vm.function("world", "set_cops", move |_, on: bool| {
            h.set_world(|w| w.cops = Some(on));
            Ok(true)
        })?;
        let h = self.handle.clone();
        // `world.set_blocked_peds(models)`: the game's own people of those models
        // are hidden in every game that knows the setting. An empty list shows them again.
        vm.function("world", "set_blocked_peds", move |_, models: Vec<String>| {
            match larp_net::proto::BlockedPeds::parse(&models) {
                Ok(list) => {
                    h.set_world(|w| w.blocked_peds = list);
                    Ok((true, None::<String>))
                }
                Err(why) => Ok((false, Some(why))),
            }
        })?;
        let h = self.handle.clone();
        vm.function("world", "set_time", move |_, time: String| {
            // Tried on a copy first: a refused time is not sent to everyone.
            if let Err(e) = crate::set_time(&mut h.world(), &time) {
                return Ok((false, Some(e)));
            }
            h.set_world(|w| { let _ = crate::set_time(w, &time); });
            Ok((true, None))
        })?;
        let h = self.handle.clone();
        vm.function("world", "set_minute_ms", move |_, ms: f64| {
            let ok = ms == 0.0 || (ms.fract() == 0.0 && (100.0..=3_600_000.0).contains(&ms));
            if ok {
                h.set_world(|w| w.ms_per_minute = ms as u32);
            }
            Ok((ok, (!ok).then_some("give 0 to stop the clock, or a whole number from 100 to 3600000")))
        })?;
        let h = self.handle.clone();
        vm.function("world", "set_weather", move |_, (name, instant): (String, Option<bool>)| {
            Ok(match crate::weather::choose(&h, &name, instant.unwrap_or(false)) {
                Ok(queued) => (true, queued.then(|| "queued".to_owned())),
                Err(e) => (false, Some(e)),
            })
        })?;
        let h = self.handle.clone();
        vm.function("world", "set_wanted_ai", move |_, on: bool| {
            h.set_world(|w| {
                w.wanted = Some(on);
                if on && w.max_wanted.is_none() {
                    w.max_wanted = Some(larp_net::MAX_WANTED_LEVEL);
                }
            });
            Ok(true)
        })?;
        let h = self.handle.clone();
        vm.function("world", "set_max_wanted", move |_, level: Value| {
            let Some(n) = parse_wanted_level(&level) else {
                return Ok((false, Some("expected a whole number from 0 to 6")));
            };
            h.set_world(|w| w.max_wanted = Some(n));
            Ok((true, None))
        })?;
        let h = self.handle.clone();
        vm.function("wanted", "get", move |_, id: u32| Ok(h.wanted_level(id)))?;
        let h = self.handle.clone();
        vm.function("wanted", "set", move |_, (id, level): (u32, Value)| {
            let Some(n) = parse_wanted_level(&level) else {
                return Err(mlua::Error::runtime(format!(
                    "wanted level must be between 0 and {}",
                    larp_net::MAX_WANTED_LEVEL,
                )));
            };
            Ok(h.set_wanted(id, n))
        })?;
        let h = self.handle.clone();
        vm.function("wanted", "clear", move |_, id: u32| Ok(h.clear_wanted(id)))?;
        let commands = self.commands.clone();
        vm.function("", "commands", move |lua: &Lua, ()| {
            let list: Vec<Json> = commands
                .borrow()
                .iter()
                .map(|(c, resource)| {
                    serde_json::json!({"name": c.name, "help": c.help, "restricted": c.restricted, "resource": resource,
                        "usage": c.usage, "details": c.details, "complete": c.complete})
                })
                .collect();
            sixm_script::to_lua(lua, &Json::Array(list))
        })?;
        let later = self.later.clone();
        vm.function("", "execute", move |_, line: String| {
            later.borrow_mut().push(Later::Execute(line));
            Ok(())
        })?;
        let later = self.later.clone();
        vm.function("", "emit", move |lua, (name, args): (String, Variadic<Value>)| {
            later.borrow_mut().push(Later::Local(name, to_json(lua, args)?));
            Ok(())
        })?;
        let later = self.later.clone();
        // `{select = false}` only gives it; anything else gives and selects,
        // as it always did.
        vm.function("", "give_weapon", move |_, (id, name, opts): (u32, String, Option<mlua::Table>)| {
            let select = match opts {
                Some(t) => t.raw_get::<Option<bool>>("select")?.unwrap_or(true),
                None => true,
            };
            if id != 0 && !name.is_empty() && name.len() <= 40 {
                let mut args = vec![Json::from(id), Json::from(name)];
                if !select { args.push(Json::from("give")); }
                later.borrow_mut().push(Later::Local("weapons:script".into(), args));
            }
            Ok(())
        })?;
        // A weapon the player carries, or bare hands ("unarmed"), in their
        // hand. The weapons resource checks the rest; no receipt.
        let later = self.later.clone();
        vm.function("", "select_weapon", move |_, (id, what): (u32, String)| {
            if id != 0 && !what.is_empty() && what.len() <= 40 {
                later.borrow_mut().push(Later::Local("weapons:select".into(), vec![Json::from(id), Json::from(what)]));
            }
            Ok(())
        })?;
        // The weapons resource checks everything else and reports on
        // `weapons:taken`, refusals included (`no such player` for id 0,
        // `not a weapon` for an empty or long hash), so every call gets its
        // one answer. A long hash is cut, as it can only be refused.
        let later = self.later.clone();
        vm.function("", "take_weapon", move |_, (id, hash): (u32, String)| {
            later.borrow_mut().push(Later::Local("weapons:take".into(), vec![Json::from(id), Json::from(hash_head(hash))]));
            Ok(())
        })?;
        // `set_ammo(id, hash, n)` and `add_ammo(id, hash, n)`: the weapons
        // resource asks the player's game and reports on `weapons:ammo`, as
        // above for what it refuses.
        let ammo_ask = |later: std::rc::Rc<std::cell::RefCell<Vec<Later>>>, how: &'static str| {
            move |_: &mlua::Lua, (id, hash, n): (u32, String, f64)| {
                later.borrow_mut().push(Later::Local("weapons:ammo_ask".into(), vec![Json::from(id), Json::from(hash_head(hash)), Json::from(how), Json::from(n)]));
                Ok(())
            }
        };
        vm.function("", "set_ammo", ammo_ask(self.later.clone(), "set"))?;
        vm.function("", "add_ammo", ammo_ask(self.later.clone(), "add"))?;
        vm.set("SERVER", true)?;
        Ok(())
    }
}

/// At most the first 40 bytes of a weapon hash a script passed, cut between
/// characters: anything longer is refused by the weapons resource anyway.
fn hash_head(mut hash: String) -> String {
    let mut end = hash.len().min(40);
    while !hash.is_char_boundary(end) {
        end -= 1;
    }
    hash.truncate(end);
    hash
}

/// What a script gives `set_car_looks`. Hashes are hex strings, as a script's
/// number cannot hold every one; `dirt` runs from 0 (clean) to 1, and the
/// stored dirt stays when it is left out. The kit is needed: a game fits
/// nothing for a kit that is not the model's own.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct CarLooks {
    kit: Option<String>,
    parts: Vec<(String, String)>,
    dirt: Option<f64>,
}

impl CarLooks {
    fn checked(self) -> Result<larp_net::proto::VehicleLooks, &'static str> {
        let hash = |text: &str| {
            let digits = text.strip_prefix("0x").unwrap_or(text);
            if digits.is_empty() || digits.len() > 8 {
                return None;
            }
            u32::from_str_radix(digits, 16).ok()
        };
        let Some(kit) = self.kit.as_deref().map(hash) else {
            return Err("a kit is needed");
        };
        let Some(kit) = kit else {
            return Err("a hash is not up to 8 hex digits");
        };
        if self.parts.len() > larp_net::MAX_VEHICLE_LOOKS_PARTS {
            return Err("too many parts");
        }
        let mut parts = Vec::with_capacity(self.parts.len());
        for (slot, item) in &self.parts {
            let (Some(slot), Some(item)) = (hash(slot), hash(item)) else {
                return Err("a hash is not up to 8 hex digits");
            };
            parts.push((slot, item));
        }
        let dirt = match self.dirt {
            Some(d) if (0.0..=1.0).contains(&d) => Some((d * 255.0).round() as u8),
            Some(_) => return Err("dirt is a number from 0 to 1"),
            None => None,
        };
        Ok(larp_net::proto::VehicleLooks {
            kit,
            parts,
            dirt_level: dirt,
            ..Default::default()
        })
    }
}

/// The looks `car_looks` hands a script, in the shape `set_car_looks` takes.
/// A Lua number that is a whole number from 0.
fn whole(v: &Value) -> Option<u64> {
    match *v {
        Value::Integer(n) => u64::try_from(n).ok(),
        Value::Number(n) if n.fract() == 0.0 && (0.0..=u64::MAX as f64).contains(&n) => Some(n as u64),
        _ => None,
    }
}

fn car_looks_json(looks: &larp_net::proto::VehicleLooks) -> Json {
    let hex = |v: u32| Json::from(format!("{v:x}"));
    let mut out = serde_json::json!({
        "kit": hex(looks.kit),
        "parts": looks.parts.iter().map(|&(slot, item)| Json::from(vec![hex(slot), hex(item)])).collect::<Vec<_>>(),
    });
    if let Some(dirt) = looks.dirt_level {
        out["dirt"] = Json::from(f64::from(dirt) / 255.0);
    }
    out
}

/// `world_system.set` and `world_system.get`, `world.set_part` and
/// `world.get_parts` for resource copy `owner`.
fn world_system_api(
    vm: &Vm,
    handle: &Handle,
    systems: &std::rc::Rc<std::cell::RefCell<world_systems::Systems>>,
    parts: &std::rc::Rc<std::cell::RefCell<world_systems::Parts>>,
    owner: u64,
) -> Result<(), String> {
    use world_systems::{Scope, Seen};
    fn system_of(v: &Value) -> mlua::Result<u32> {
        let hash = match v {
            Value::String(s) => larp_net::world::world_system(&s.to_string_lossy()),
            Value::Integer(n) => u32::try_from(*n).ok().filter(|h| *h != 0),
            Value::Number(n) if n.fract() == 0.0 && (1.0..=f64::from(u32::MAX)).contains(n) => Some(*n as u32),
            _ => None,
        };
        hash.ok_or_else(|| mlua::Error::runtime("a world system is a known name (\"ATMs\", \"PlayerVehicles\"...) or its hash, 1 to 8 hex digits"))
    }
    // `{player = id}` or `{zone = n}` (or `bucket`), not both; none is everyone.
    fn scope_of(opts: &Option<mlua::Table>) -> mlua::Result<Scope> {
        let Some(t) = opts else { return Ok(Scope::All) };
        let number = |k: &str| -> mlua::Result<Option<u32>> {
            match t.raw_get::<Value>(k)? {
                Value::Nil => Ok(None),
                v => whole(&v).and_then(|n| u32::try_from(n).ok()).map(Some).ok_or_else(|| mlua::Error::runtime(format!("{k} is a whole number from 0"))),
            }
        };
        let zone = match (number("zone")?, number("bucket")?) {
            (Some(_), Some(_)) => return Err(mlua::Error::runtime("a zone, or a bucket: not both")),
            (z, b) => z.or(b),
        };
        match (number("player")?, zone) {
            (Some(_), Some(_)) => Err(mlua::Error::runtime("a player, or a zone: not both")),
            (Some(p), None) => Ok(Scope::Player(p)),
            (None, Some(z)) => Ok(Scope::Zone(z)),
            (None, None) => Ok(Scope::All),
        }
    }
    let (h, state) = (handle.clone(), systems.clone());
    vm.function("world_system", "set", move |_, (name, on, opts): (Value, Option<bool>, Option<mlua::Table>)| {
        let system = system_of(&name)?;
        let scope = scope_of(&opts)?;
        if let Scope::Player(p) = scope
            && h.player(p).is_none()
        {
            return Ok((false, Some("no such player")));
        }
        Ok(match state.borrow_mut().set(owner, system, on, scope) {
            Ok(()) => (true, None),
            Err(why) => (false, Some(why)),
        })
    })?;
    let (h, state) = (handle.clone(), systems.clone());
    vm.function("world_system", "get", move |_, (name, opts): (Value, Option<mlua::Table>)| {
        let system = system_of(&name)?;
        let player = match scope_of(&opts)? {
            Scope::All => None,
            Scope::Player(p) => Some(Seen { id: p, zone: h.zone(p).unwrap_or(0) }),
            Scope::Zone(z) => Some(Seen { id: u32::MAX, zone: z }),
        };
        Ok(state.borrow().get(system, player))
    })?;
    let (h, state) = (handle.clone(), parts.clone());
    vm.function("world", "set_part", move |_, (name, on): (String, Option<bool>)| {
        let Some(bit) = larp_net::proto::EmptyParts::bit(&name) else {
            return Ok((false, Some("no such part (server.toml's names: block_atms, block_personal_vehicles...)")));
        };
        let w = h.world();
        if !w.empty_world {
            return Ok((false, Some("the server is not an empty world")));
        }
        let now = w.empty_parts.unwrap_or(larp_net::proto::EmptyParts::ALL).0;
        let bits = state.borrow_mut().set(owner, bit, on, now);
        h.set_world(|w| w.empty_parts = Some(larp_net::proto::EmptyParts(bits)));
        Ok((true, None))
    })?;
    let h = handle.clone();
    vm.function("world", "get_parts", move |lua, ()| {
        let w = h.world();
        let t = lua.create_table()?;
        for (bit, name) in larp_net::proto::EmptyParts::NAMES {
            t.raw_set(name, w.empty_part(bit))?;
        }
        Ok(t)
    })?;
    Ok(())
}

/// `world.set_traffic` and `world.set_people`: true, or false and why.
fn set_density(
    handle: &Handle,
    value: f64,
    set: fn(&mut larp_net::World, larp_net::proto::Density),
) -> (bool, Option<&'static str>) {
    let Ok(value) = larp_net::proto::Density::try_from(value) else {
        return (false, Some("give a number from 0 to 1"));
    };
    handle.set_world(|w| set(w, value));
    (true, None)
}

/// Parses a Luau value as a whole wanted level from `0` to [`larp_net::MAX_WANTED_LEVEL`].
fn parse_wanted_level(value: &Value) -> Option<u8> {
    let n = match *value {
        Value::Integer(i) => i as f64,
        Value::Number(x) if x.is_finite() => x,
        _ => return None,
    };
    (n.fract() == 0.0 && (0.0..=f64::from(larp_net::MAX_WANTED_LEVEL)).contains(&n))
        .then_some(n as u8)
}

/// What a resource keeps between runs: `store.get(key)` and
/// `store.set(key, value)` (nil removes), in `store.json` in its folder.
fn store_api(vm: &Vm, file: std::path::PathBuf) -> Result<(), String> {
    vm.store(file, 4 * 1024 * 1024)
}

/// `random.token(bytes?)`: that many bytes (1 to 64, 16 by default) from the
/// system's secure random source, as lower-case hex. `math.random` can be
/// guessed; this is for codes nobody should guess.
fn random_api(vm: &Vm) -> Result<(), String> {
    vm.function("random", "token", |_, bytes: Value| {
        let n = match bytes {
            Value::Nil => 16,
            v => whole(&v)
                .filter(|n| (1..=64).contains(n))
                .ok_or_else(|| mlua::Error::runtime("random.token: give a whole number of bytes from 1 to 64"))?,
        } as usize;
        let mut buf = [0u8; 64];
        getrandom::fill(&mut buf[..n]).map_err(|e| mlua::Error::runtime(format!("random.token: no random numbers ({e})")))?;
        Ok(buf[..n].iter().map(|b| format!("{b:02x}")).collect::<String>())
    })
}

/// `convar.get(name, default?)`: the host's `[convars]` or `[convars_players]`
/// setting, as `GetConvar` reads it, so a key stays in server.toml.
fn convar_api(vm: &Vm, convars: BTreeMap<String, String>) -> Result<(), String> {
    vm.function("convar", "get", move |lua, (name, default): (Value, Value)| {
        let Value::String(name) = name else {
            return Err(mlua::Error::runtime("convar.get: give the setting's name as text"));
        };
        // A name that isn't UTF-8 can't be a key: server.toml names are ASCII.
        match name.to_str().ok().and_then(|n| convars.get(&*n)) {
            Some(v) => lua.create_string(v).map(Value::String),
            None => Ok(default),
        }
    })
}

/// A shared object for `objects()`. The model is text: a Lua number can't
/// hold 64 bits.
fn object_json(o: &larp_net::server::ObjectView) -> Json {
    let [x, y, z] = o.pos;
    let mut j = serde_json::json!({
        "id": o.id, "owner": o.owner, "first_owner": o.first_owner, "zone": o.zone,
        "kind": if o.kind == larp_net::ObjectKind::Ped { "ped" } else { "vehicle" },
        "model": format!("{:016x}", o.model),
        "pos": {"x": x, "y": y, "z": z},
        "ambient": o.ambient, "parked": o.parked, "driving": o.driving, "riders": o.riders,
        "heading": o.heading, "world": o.world,
        "occupants": o.seats.iter().map(|&(player, seat)| serde_json::json!({"player": player, "seat": seat})).collect::<Vec<_>>(),
    });
    if let Some(quiet) = o.quiet {
        j["quiet"] = serde_json::json!(quiet);
    }
    if let Some(fuel) = o.fuel {
        j["fuel"] = serde_json::json!(fuel);
    }
    j
}

/// `down` and `is_down` for resource copy `owner`.
fn down_api(vm: &Vm, handle: &Handle, all: &std::rc::Rc<std::cell::RefCell<down::Downs>>, owner: u64) -> Result<(), String> {
    let (h, state) = (handle.clone(), all.clone());
    vm.function("", "down", move |_, (id, on, opts): (u32, bool, Option<mlua::Table>)| {
        let ragdoll = match opts {
            None => true,
            Some(t) => match t.raw_get::<mlua::Value>("ragdoll")? {
                mlua::Value::Nil => true,
                mlua::Value::Boolean(b) => b,
                _ => return Err(mlua::Error::runtime("down: opts.ragdoll is true or false")),
            },
        };
        let here = h.player(id).is_some();
        Ok(match state.borrow_mut().down(owner, id, on, ragdoll, here) {
            Ok(changed) => (changed, None),
            Err(why) => (false, Some(why)),
        })
    })?;
    // Down by a resource here, or as the player's own game says (a client
    // resource's `health.down`).
    let (h, state) = (handle.clone(), all.clone());
    vm.function("", "is_down", move |_, id: u32| Ok(state.borrow().held(id) || h.down(id)))?;
    Ok(())
}

/// A person's fields as a script gives them (`npc.create`, `npc.set`): each
/// one there, checked. `false` takes an optional one away.
fn npc_change(t: &mlua::Table) -> mlua::Result<npcs::Change> {
    let fail = |why: String| mlua::Error::runtime(why);
    let number = |k: &str| -> mlua::Result<Option<f32>> {
        match t.raw_get::<Value>(k)? {
            Value::Nil => Ok(None),
            Value::Integer(n) => Ok(Some(n as f32)),
            Value::Number(n) if n.is_finite() => Ok(Some(n as f32)),
            _ => Err(fail(format!("{k} is a number"))),
        }
    };
    let flag = |k: &str| -> mlua::Result<Option<bool>> {
        match t.raw_get::<Value>(k)? {
            Value::Nil => Ok(None),
            Value::Boolean(b) => Ok(Some(b)),
            _ => Err(fail(format!("{k} is true or false"))),
        }
    };
    let words = |k: &str| -> mlua::Result<Option<Option<String>>> {
        match t.raw_get::<Value>(k)? {
            Value::Nil => Ok(None),
            Value::Boolean(false) => Ok(Some(None)),
            Value::String(s) => Ok(Some(Some(s.to_str()?.to_owned()))),
            _ => Err(fail(format!("{k} is text, or false for none"))),
        }
    };
    let model = match t.raw_get::<Value>("model")? {
        Value::Nil => None,
        Value::String(s) => Some(
            sixm_script::fivem::ped_model(&s.to_string_lossy())
                .ok_or_else(|| fail(format!("model {} is not 1 to 16 hex digits nor a name from the peds list", s.to_string_lossy())))?,
        ),
        _ => return Err(fail("a model is text: its hex, or a name from the peds list".into())),
    };
    let preset = match t.raw_get::<Value>("preset")? {
        Value::Nil => None,
        Value::Boolean(false) => Some(None),
        Value::String(s) => {
            let text = s.to_string_lossy();
            let key = (text.len() == 8).then(|| u32::from_str_radix(&text, 16).ok()).flatten();
            Some(Some(key.ok_or_else(|| fail(format!("preset {text} is not 8 hex digits, as skin.preset gives it")))?))
        }
        _ => return Err(fail("a preset is 8 hex digits, or false for none".into())),
    };
    let scenario = match t.raw_get::<Value>("scenario")? {
        Value::Nil => None,
        Value::Boolean(false) => Some(None),
        Value::String(s) => {
            let text = s.to_string_lossy();
            let hex = text.strip_prefix("0x").unwrap_or(&text);
            let hash = (!hex.is_empty() && hex.len() <= 8).then(|| u32::from_str_radix(hex, 16).ok()).flatten().filter(|h| *h != 0);
            Some(Some(hash.ok_or_else(|| fail(format!("scenario {text} is not a hash of 1 to 8 hex digits")))?))
        }
        v @ (Value::Integer(_) | Value::Number(_)) => {
            let hash = whole(&v).and_then(|n| u32::try_from(n).ok()).filter(|h| *h != 0);
            Some(Some(hash.ok_or_else(|| fail("a scenario's hash is a whole number from 1 to 0xFFFFFFFF".into()))?))
        }
        _ => return Err(fail("a scenario is its hash, or false for none".into())),
    };
    let anim = match t.raw_get::<Value>("anim")? {
        Value::Nil => None,
        Value::Boolean(false) => Some(None),
        Value::Table(a) => {
            let name = |k: &str| -> mlua::Result<String> {
                match a.raw_get::<Value>(k)? {
                    Value::String(s) => Ok(s.to_str()?.to_owned()),
                    _ => Err(fail(format!("an anim's {k} is a name"))),
                }
            };
            let looped = match a.raw_get::<Value>("loop")? {
                Value::Nil => true,
                Value::Boolean(b) => b,
                _ => return Err(fail("an anim's loop is true or false".into())),
            };
            Some(Some(npcs::Anim { dict: name("dict")?, clip: name("clip")?, looped }))
        }
        _ => return Err(fail("an anim is {dict, clip, loop?}, or false for none".into())),
    };
    if matches!(scenario, Some(Some(_))) && matches!(anim, Some(Some(_))) {
        return Err(fail("a scenario or an anim: not both".into()));
    }
    let zone = match (t.raw_get::<Value>("zone")?, t.raw_get::<Value>("bucket")?) {
        (Value::Nil, Value::Nil) => None,
        (v, Value::Nil) | (Value::Nil, v) => {
            Some(whole(&v).and_then(|n| u32::try_from(n).ok()).ok_or_else(|| fail("a zone is a whole number from 0".into()))?)
        }
        _ => return Err(fail("a zone, or a bucket: not both".into())),
    };
    Ok(npcs::Change {
        model,
        pos: [number("x")?, number("y")?, number("z")?],
        heading: number("heading")?,
        zone,
        preset,
        scenario,
        anim,
        invincible: flag("invincible")?,
        frozen: flag("frozen")?,
        name: words("name")?,
        interact: words("interact")?,
    })
}

/// A person as scripts read it (`npc.get`, `npc.list`).
fn npc_json(id: u64, resource: &str, n: &npcs::Npc) -> Json {
    let mut o = serde_json::json!({
        "id": id,
        "resource": resource,
        "model": format!("{:016x}", n.model),
        "x": n.pos[0], "y": n.pos[1], "z": n.pos[2],
        "heading": n.heading,
        "zone": n.zone,
        "invincible": n.invincible,
        "frozen": n.frozen,
    });
    if let Some(p) = n.preset {
        o["preset"] = Json::from(format!("{p:08x}"));
    }
    if let Some(s) = n.scenario {
        o["scenario"] = Json::from(format!("{s:08x}"));
    }
    if let Some(a) = &n.anim {
        o["anim"] = npcs::anim_json(a);
    }
    if let Some(name) = &n.name {
        o["name"] = Json::from(name.as_str());
    }
    if let Some(w) = &n.interact {
        o["interact"] = Json::from(w.as_str());
    }
    o
}

/// `npc.create`, `npc.set`, `npc.remove`, `npc.get` and `npc.list` for
/// resource copy `owner`. What changes is sent at the host's next pass.
fn npc_api(vm: &Vm, all: &std::rc::Rc<std::cell::RefCell<npcs::Npcs>>, owner: u64) -> Result<(), String> {
    let (state, resource) = (all.clone(), vm.name().to_owned());
    vm.function("npc", "create", move |_, t: mlua::Table| {
        let c = npc_change(&t).map_err(|e| mlua::Error::runtime(format!("npc.create: {e}")))?;
        let (Some(model), [Some(x), Some(y), Some(z)]) = (c.model, c.pos) else {
            return Err(mlua::Error::runtime("npc.create: a model and x, y, z are needed"));
        };
        let mut n = npcs::Npc::new(model, [x, y, z]);
        let c = npcs::Change { model: None, pos: [None; 3], ..c };
        c.apply_to(&mut n);
        Ok(match state.borrow_mut().create(owner, &resource, n, Instant::now()) {
            Ok(id) => (Some(id), None),
            Err(why) => (None, Some(why)),
        })
    })?;
    let state = all.clone();
    vm.function("npc", "set", move |_, (id, t): (u64, mlua::Table)| {
        let c = npc_change(&t).map_err(|e| mlua::Error::runtime(format!("npc.set: {e}")))?;
        Ok(match state.borrow_mut().set(owner, id, &c, Instant::now()) {
            Ok(()) => (true, None),
            Err(why) => (false, Some(why)),
        })
    })?;
    let state = all.clone();
    vm.function("npc", "remove", move |_, id: u64| Ok(state.borrow_mut().remove(owner, id)))?;
    let state = all.clone();
    vm.function("npc", "get", move |lua, id: u64| match state.borrow().get(id) {
        Some((resource, n)) => sixm_script::to_lua(lua, &npc_json(id, resource, n)),
        None => Ok(Value::Nil),
    })?;
    let state = all.clone();
    vm.function("npc", "list", move |lua, zone: Option<u32>| {
        let list: Vec<Json> = state
            .borrow()
            .all()
            .filter(|(_, _, n)| zone.is_none_or(|z| n.zone == z))
            .map(|(id, resource, n)| npc_json(id, resource, n))
            .collect();
        sixm_script::to_lua(lua, &Json::from(list))
    })?;
    Ok(())
}

/// A player as scripts see them. `car`, when known: the shared car they are
/// in and whether they drive it, or false for none.
/// Sends what changed in the props, to the games that take them.
fn send_props(h: &Handle, out: Vec<attached::Out>) {
    for o in out {
        let to = o.to.map_or(Target::All, Target::Player);
        h.emit_for_feature(to, larp_net::world::ATTACHED_PROPS, attached::EVENT, o.args);
    }
}

/// A list of player ids, as `can_see` takes it: none for nil.
fn player_list(v: Value) -> mlua::Result<Option<std::collections::BTreeSet<u32>>> {
    match v {
        Value::Nil => Ok(None),
        Value::Table(t) => {
            let mut out = std::collections::BTreeSet::new();
            for v in t.sequence_values::<Value>() {
                let id = whole(&v?).and_then(|n| u32::try_from(n).ok());
                out.insert(id.ok_or_else(|| mlua::Error::runtime("can_see is a list of player ids"))?);
            }
            Ok(Some(out))
        }
        _ => Err(mlua::Error::runtime("can_see is a list of player ids, or nil for everyone")),
    }
}

/// An action as a script gives it (`target.add`), with its data.
fn target_of(lua: &mlua::Lua, t: &mlua::Table) -> mlua::Result<(targets::Target, Json)> {
    let fail = |why: &str| mlua::Error::runtime(why.to_owned());
    let label: String = match t.raw_get::<Value>("label")? {
        Value::String(s) => s.to_str()?.to_owned(),
        _ => return Err(fail("a label is needed")),
    };
    let id = |k: &str| -> mlua::Result<Option<u64>> {
        match t.raw_get::<Value>(k)? {
            Value::Nil => Ok(None),
            v => whole(&v).and_then(|n| u64::try_from(n).ok()).map(Some).ok_or_else(|| fail(&format!("{k} is a whole number from 0"))),
        }
    };
    let id32 = |k: &str| -> mlua::Result<Option<u32>> {
        id(k)?.map(|n| u32::try_from(n).map_err(|_| fail(&format!("{k} is a whole number up to 0xFFFFFFFF")))).transpose()
    };
    let kind_name = match t.raw_get::<Value>("kind")? {
        Value::String(s) => s.to_str()?.to_owned(),
        _ => return Err(fail("a kind is needed: npc, car, player, model or zone")),
    };
    let kind = match kind_name.as_str() {
        "npc" => targets::Kind::Npc(id("npc")?.ok_or_else(|| fail("a kind npc needs npc, the person's id"))?),
        "car" => targets::Kind::Car(id32("car")?),
        "player" => targets::Kind::Player(id32("player")?),
        "model" => {
            let m = match t.raw_get::<Value>("model")? {
                Value::String(s) => {
                    let text = s.to_string_lossy();
                    let hex = text.strip_prefix("0x").unwrap_or(&text).to_owned();
                    (!hex.is_empty() && hex.len() <= 16).then(|| u64::from_str_radix(&hex, 16).ok()).flatten()
                }
                _ => None,
            };
            targets::Kind::Model(m.ok_or_else(|| fail("a kind model needs model, 1 to 16 hex digits"))?)
        }
        "zone" => {
            let Value::Table(z) = t.raw_get::<Value>("zone")? else {
                return Err(fail("a kind zone needs zone = {x, y, z, radius}"));
            };
            let n = |k: &str| -> mlua::Result<f32> {
                match z.raw_get::<Value>(k)? {
                    Value::Integer(n) => Ok(n as f32),
                    Value::Number(n) => Ok(n as f32),
                    _ => Err(fail(&format!("zone.{k} is a number"))),
                }
            };
            targets::Kind::Zone { at: [n("x")?, n("y")?, n("z")?], radius: n("radius")? }
        }
        other => return Err(fail(&format!("no kind {other}: npc, car, player, model or zone"))),
    };
    let distance = match t.raw_get::<Value>("distance")? {
        Value::Nil => targets::DISTANCE,
        Value::Integer(n) => n as f32,
        Value::Number(n) => n as f32,
        _ => return Err(fail("a distance is a number of metres")),
    };
    let icon = match t.raw_get::<Value>("icon")? {
        Value::Nil => None,
        Value::String(s) => Some(s.to_str()?.to_owned()),
        _ => return Err(fail("an icon is text")),
    };
    // A zone of the server's, named `bucket` as FiveM does; an action on a
    // sphere has its own `zone`.
    let (bucket, zone) = (t.raw_get::<Value>("bucket")?, t.raw_get::<Value>("zone")?);
    let zone = if matches!(kind, targets::Kind::Zone { .. }) { (bucket, Value::Nil) } else { (bucket, zone) };
    let zone = match zone {
        (Value::Nil, Value::Nil) => None,
        (v, Value::Nil) | (Value::Nil, v) => {
            Some(whole(&v).and_then(|n| u32::try_from(n).ok()).ok_or_else(|| fail("a zone (bucket) is a whole number from 0"))?)
        }
        _ => return Err(fail("a zone, or a bucket: not both")),
    };
    let can_see = player_list(t.raw_get("can_see")?)?;
    let data = match t.raw_get::<Value>("data")? {
        Value::Nil => Json::Null,
        v => sixm_script::to_json(lua, mlua::Variadic::from_iter([v])).map_err(|e| fail(&format!("data: {e}")))?.pop().unwrap_or_default(),
    };
    Ok((targets::Target { label, icon, distance, kind, zone, can_see }, data))
}

/// An action as scripts read it (`target.get`).
fn target_json(id: u64, resource: &str, t: &targets::Target) -> Json {
    let mut o = serde_json::json!({"id": id, "resource": resource, "kind": t.kind.name(), "label": t.label, "distance": t.distance});
    if let Some(i) = &t.icon {
        o["icon"] = Json::from(i.as_str());
    }
    match &t.kind {
        targets::Kind::Npc(n) => o["npc"] = Json::from(*n),
        targets::Kind::Car(Some(c)) => o["car"] = Json::from(*c),
        targets::Kind::Player(Some(p)) => o["player"] = Json::from(*p),
        targets::Kind::Model(m) => o["model"] = Json::from(format!("{m:016x}")),
        targets::Kind::Zone { at, radius } => o["zone"] = serde_json::json!({"x": at[0], "y": at[1], "z": at[2], "radius": radius}),
        _ => {}
    }
    if let Some(z) = t.zone {
        o["bucket"] = Json::from(z);
    }
    if let Some(c) = &t.can_see {
        o["can_see"] = Json::from(c.iter().copied().collect::<Vec<_>>());
    }
    o
}

/// `target.add`, `target.remove`, `target.can_see` and `target.get` for
/// resource copy `owner`. What changes is sent at the host's next pass.
fn target_api(vm: &Vm, all: &std::rc::Rc<std::cell::RefCell<targets::Targets>>, owner: u64) -> Result<(), String> {
    let (state, resource) = (all.clone(), vm.name().to_owned());
    vm.function("target", "add", move |lua, t: mlua::Table| {
        let (target, data) = target_of(lua, &t).map_err(|e| mlua::Error::runtime(format!("target.add: {e}")))?;
        Ok(match state.borrow_mut().add(owner, &resource, target, data, Instant::now()) {
            Ok(id) => (Some(id), None),
            Err(why) => (None, Some(why)),
        })
    })?;
    let state = all.clone();
    vm.function("target", "remove", move |_, id: u64| Ok(state.borrow_mut().remove(owner, id)))?;
    let state = all.clone();
    vm.function("target", "can_see", move |_, (id, who): (u64, Value)| {
        let who = player_list(who).map_err(|e| mlua::Error::runtime(format!("target.can_see: {e}")))?;
        Ok(match state.borrow_mut().can_see(owner, id, who, Instant::now()) {
            Ok(()) => (true, None),
            Err(why) => (false, Some(why)),
        })
    })?;
    let state = all.clone();
    vm.function("target", "get", move |lua, id: u64| match state.borrow().get(id) {
        Some((resource, t)) => sixm_script::to_lua(lua, &target_json(id, resource, t)),
        None => Ok(Value::Nil),
    })?;
    Ok(())
}

/// Sends what changed in who is attached to whom, to the games that take
/// the props' event (the same event, kinds of its own).
fn send_holds(h: &Handle, out: Vec<player_attach::Out>) {
    for o in out {
        let to = o.to.map_or(Target::All, Target::Player);
        h.emit_for_feature(to, larp_net::world::ATTACHED_PROPS, attached::EVENT, o.args);
    }
}

/// What the server knows of shared person `object` for the attach rules
/// (None: no such object, or not a person).
fn hold_person(h: &Handle, object: u32) -> Option<player_attach::Person> {
    h.object(object).filter(|v| v.kind == larp_net::ObjectKind::Ped).map(|v| player_attach::Person {
        zone: v.zone,
        pos: v.pos,
        owner: v.owner,
        ambient: v.ambient,
        driving: v.driving,
    })
}

/// What the server knows of player `id` for the attach rules.
fn hold_facts(h: &Handle, id: u32) -> Option<player_attach::Facts> {
    let (_, pos) = h.player(id)?;
    Some(player_attach::Facts {
        zone: h.zone(id)?,
        in_vehicle: h.in_vehicle(id).unwrap_or(false),
        alive: h.alive(id) != Some(false),
        pos,
        down: h.down(id),
    })
}

/// A script's `{x, y, z}`, missing ones 0; None for no table.
fn xyz(t: Option<mlua::Table>) -> mlua::Result<Option<[f32; 3]>> {
    let Some(t) = t else { return Ok(None) };
    let get = |k: &str| t.raw_get::<Option<f32>>(k).map(|v| v.unwrap_or(0.));
    Ok(Some([get("x")?, get("y")?, get("z")?]))
}

/// `attach_player`, `detach_player` and `attached_to` for resource copy `owner`.
fn holds_api(vm: &Vm, handle: &Handle, all: &std::rc::Rc<std::cell::RefCell<player_attach::Holds>>, owner: u64) -> Result<(), String> {
    let (h, state) = (handle.clone(), all.clone());
    vm.function("", "attach_player", move |_, (id, to, opts): (u32, u32, Option<mlua::Table>)| {
        let fail = |why: &str| mlua::Error::runtime(format!("attach_player: {why}"));
        let mode = match opts.as_ref().map(|t| t.raw_get::<Option<String>>("mode")).transpose()?.flatten() {
            None => player_attach::Mode::Escort,
            Some(m) => player_attach::Mode::parse(&m).ok_or_else(|| fail("mode is \"escort\", \"carry\" or \"custom\""))?,
        };
        let (mut tag, mut offset, mut rotation) = mode.preset();
        if let Some(t) = &opts {
            match t.raw_get::<Value>("bone")? {
                Value::Nil => {}
                Value::String(s) => tag = attached::bone(Some(&s.to_string_lossy()), None).map_err(|why| fail(&why))?,
                Value::Integer(n) => tag = attached::bone(None, Some(n as f64)).map_err(|why| fail(&why))?,
                Value::Number(n) => tag = attached::bone(None, Some(n)).map_err(|why| fail(&why))?,
                _ => return Err(fail("a bone is a name or a tag")),
            }
            offset = xyz(t.raw_get("offset")?)?.unwrap_or(offset);
            rotation = xyz(t.raw_get("rotation")?)?.unwrap_or(rotation);
        }
        if !player_attach::fits(offset, rotation) {
            return Err(fail(&format!("offset within {} m and turns within {} degrees", player_attach::FURTHEST, player_attach::MOST_TURN)));
        }
        let hold = player_attach::Hold { to, mode, tag, offset, rotation };
        let done = state.borrow_mut().attach(owner, id, hold, |p| hold_facts(&h, p), Instant::now());
        Ok(match done {
            Ok(()) => (true, None),
            Err(why) => (false, Some(why)),
        })
    })?;
    let state = all.clone();
    vm.function("", "detach_player", move |_, id: u32| Ok(state.borrow_mut().detach(id)))?;
    let state = all.clone();
    vm.function("", "native_carry", move |_, on: Option<bool>| {
        let mut s = state.borrow_mut();
        if let Some(on) = on {
            s.set_native(owner, on);
        }
        Ok(s.native_allowed())
    })?;
    let state = all.clone();
    vm.function("", "attached_to", move |_, id: u32| {
        let on = state.borrow().attached_to(id);
        Ok((on.map(|(to, _)| to), on.map(|(_, mode)| mode.name())))
    })?;
    Ok(())
}

/// `props.attach` and `props.detach` for resource copy `owner`.
fn props_api(vm: &Vm, handle: &Handle, all: &std::rc::Rc<std::cell::RefCell<attached::Props>>, owner: u64) -> Result<(), String> {
    let (h, state) = (handle.clone(), all.clone());
    vm.function("props", "attach", move |_, (id, model, bone, offset, rotation): (u32, String, Value, Option<mlua::Table>, Option<mlua::Table>)| {
        let fail = |why: &str| mlua::Error::runtime(format!("props.attach: {why}"));
        let model = attached::model(&model).ok_or_else(|| fail("the model is up to 16 hex digits, not 0"))?;
        let tag = match &bone {
            Value::String(s) => attached::bone(Some(&s.to_string_lossy()), None),
            Value::Integer(n) => attached::bone(None, Some(*n as f64)),
            Value::Number(n) => attached::bone(None, Some(*n)),
            _ => attached::bone(None, None),
        }.map_err(|why| fail(&why))?;
        let xyz = |t: Option<mlua::Table>| -> mlua::Result<[f32; 3]> {
            let Some(t) = t else { return Ok([0.; 3]) };
            let get = |k: &str| t.raw_get::<Option<f32>>(k).map(|v| v.unwrap_or(0.));
            Ok([get("x")?, get("y")?, get("z")?])
        };
        let (offset, rotation) = (xyz(offset)?, xyz(rotation)?);
        if !attached::fits(offset, rotation) {
            return Err(fail(&format!("offset within {} m and turns within {} degrees", attached::FURTHEST, attached::MOST_TURN)));
        }
        if h.player(id).is_none() {
            return Ok((None, Some("no such player".to_owned())));
        }
        let prop = attached::Prop { holder: id, model, tag, offset, rotation };
        let made = state.borrow_mut().attach(owner, prop, Instant::now());
        Ok(match made {
            Ok((n, out)) => {
                send_props(&h, vec![out]);
                (Some(n), None)
            }
            Err(why) => (None, Some(why)),
        })
    })?;
    let (h, state) = (handle.clone(), all.clone());
    vm.function("props", "detach", move |_, n: u64| {
        let out = state.borrow_mut().detach(owner, n);
        Ok(out.map(|o| send_props(&h, vec![o])).is_some())
    })?;
    Ok(())
}

/// What a script is told when it sends an event only the server (or the game) may send:
/// `net.emit` refuses these names, so a script cannot pass itself off as the server.
fn own_event_hint(name: &str) -> Option<&'static str> {
    Some(match name {
        n if n == player_data::EVENT => "use player_data.set",
        n if n == npcs::EVENT => "use npc.create",
        n if n == world_peds::EVENT => "use world_ped.create",
        n if n == fire::EVENT => "use fire.start",
        n if n == larp_net::world_sync::EVENT || n == larp_net::world_sync::READY => "use world sync",
        n if n == world_systems::EVENT => "use world_system.set",
        n if n == targets::EVENT => "use target.add",
        n if n == entity_data::EVENT => "use entity_data.set",
        n if n == state_asks::ANSWER => "the server answers player_data.ask and entity_data.ask",
        n if n == larp_net::world::SPECTATE_EVENT => "use spectate",
        n if n == larp_net::blast::EVENT => "explosions in server.toml",
        n if n == larp_net::boarding::READY => "vehicle boarding handshake",
        n if n == larp_net::drive_by::EVENT || n == larp_net::drive_by::READY => "drive-by handshake",
        n if n == props::EVENT => "use prop.place / prop.remove / prop.clear",
        n if n == attached::EVENT => "use props.attach",
        n if n == larp_net::stash_bag::EVENT => {
            "the game and the server keep the stolen-goods bag between them"
        }
        n if n == larp_net::robbery::EVENT => "scripts hear shop_robbery instead",
        n if n == larp_net::doors::EVENT => {
            "the game and the server tell each other which doors are forced"
        }
        _ => return None,
    })
}

/// What `shop_robbery` gives scripts: `{kind = "start", x, y, z, room}` or
/// `{kind = "loot", x, y, z, room, robber, things = {{model, x, y, z, done}, ...}}`.
fn shop_robbery_json(news: &larp_net::server::ShopRobbery) -> Json {
    use larp_net::server::ShopRobbery;
    match news {
        ShopRobbery::Started { at, room } => serde_json::json!({
            "kind": "start", "x": at[0], "y": at[1], "z": at[2], "room": room,
        }),
        ShopRobbery::Took { at, room, robber, things } => serde_json::json!({
            "kind": "loot", "x": at[0], "y": at[1], "z": at[2], "room": room, "robber": robber,
            "things": things.iter().map(|t| serde_json::json!({
                "model": format!("{:016x}", t.model),
                "x": t.at[0], "y": t.at[1], "z": t.at[2],
                "done": t.done,
            })).collect::<Vec<_>>(),
        }),
    }
}

/// What `player_fired` gives a script for one shot: `{weapon, at, aim?, in_car, count}`.
fn shot_json(shot: &Shot) -> Json {
    let mut j = serde_json::json!({
        "weapon": shot.weapon,
        "at": shot.at,
        "in_car": shot.in_car,
        "count": shot.count,
    });
    if let Some(aim) = shot.aim {
        j["aim"] = serde_json::json!(aim);
    }
    j
}

fn player_json(p: &PlayerInfo, pos: Option<[f32; 3]>, zone: Option<u32>, fluxer: Option<larp_net::fluxer::Account>, car: Option<Option<(u32, bool)>>) -> Json {
    let mut j = serde_json::json!({"id": p.id, "name": p.name, "key": p.key, "zone": zone.unwrap_or(0)});
    // Signed in with Fluxer: who on Fluxer (ids are text: too long for a number).
    if let Some(a) = fluxer {
        j["fluxer"] = serde_json::json!({"id": a.id, "username": a.username, "name": a.shown()});
    }
    if let Some([x, y, z]) = pos {
        j["pos"] = serde_json::json!({"x": x, "y": y, "z": z});
    }
    match car {
        Some(Some((object, driver))) => j["car"] = serde_json::json!({"object": object, "driver": driver}),
        Some(None) => j["car"] = Json::Bool(false),
        None => {}
    }
    j
}

/// `ping`: the round trip to the player in whole milliseconds, as their
/// connection last measured it. Only `player` and `players` carry it.
fn with_ping(player: &mut Json, ping: Option<u32>) {
    if let Some(p) = ping {
        player["ping"] = Json::from(p);
    }
}

/// `online`: whole seconds since the player was let in. Only `player` and
/// `players` carry it.
fn with_online(player: &mut Json, online: Option<std::time::Duration>) {
    if let Some(d) = online {
        player["online"] = Json::from(d.as_secs());
    }
}

/// `heading` (degrees, 0 to 360) and `velocity` `{x, y, z}` (m/s): which way
/// the player faces and how fast they move, their vehicle's in one, as their
/// last state said. Absent before any. Only `player` and `players` carry them.
fn with_motion(player: &mut Json, motion: Option<(f32, [f32; 3])>) {
    if let Some((heading, [x, y, z])) = motion {
        if heading.is_finite() {
            player["heading"] = Json::from(f64::from(heading.rem_euclid(360.0)));
        }
        if x.is_finite() && y.is_finite() && z.is_finite() {
            player["velocity"] = serde_json::json!({"x": x, "y": y, "z": z});
        }
    }
}

/// `weapon`: the hash of what the player's last state said they hold, as hex
/// like the weapons resource's names. Their game's claim; absent when none is
/// known. Only `player` and `players` carry it, as with `car`.
fn with_weapon(player: &mut Json, weapon: Option<u64>) {
    if let Some(w) = weapon {
        player["weapon"] = Json::String(format!("{w:08x}"));
    }
}

/// `carried`: every weapon the player's game last said they carry (in the hand
/// or stowed, without unarmed), as 8 lower-case hex digits. Their game's claim;
/// absent before their first report or from a game that doesn't send them.
fn with_carried(player: &mut Json, carried: Option<Vec<u32>>) {
    if let Some(weapons) = carried {
        player["carried"] = Json::Array(
            weapons
                .into_iter()
                .map(|w| Json::String(format!("{w:08x}")))
                .collect(),
        );
    }
}

/// `health`: the player's health as their last state said, the game's own
/// figure (0 when dead). Their game's claim; absent before their first
/// state. Only `player` and `players` carry it.
fn with_health(player: &mut Json, health: Option<i16>, armour: Option<f32>, max_health: Option<i16>) {
    if let Some(hp) = health {
        player["health"] = Json::from(hp);
    }
    // `max_health`: the most `health` can be, on the same scale. Their
    // game's claim too; absent before their first state and from a game
    // that does not send it.
    if let Some(max) = max_health {
        player["max_health"] = Json::from(max);
    }
    // `armour`: the same for what they wear, the game's own number.
    if let Some(a) = armour {
        player["armour"] = Json::from(a);
    }
}

/// Every entry once, from the one after `after` (which need not be there
/// any more) round to it.
/// The resources' thread looks around this often when nothing wakes it.
const TICK: Duration = Duration::from_millis(20);

/// Set while the resources' thread knows that something is ready for a
/// script and has not looked yet. However many answers come meanwhile,
/// one message wakes it.
#[derive(Clone, Default)]
struct Woken(Arc<AtomicBool>);

impl Woken {
    fn waker(&self, tx: &mpsc::Sender<In>) -> impl Fn() + Send + Sync + use<> {
        let (woken, tx) = (self.0.clone(), tx.clone());
        move || {
            if !woken.swap(true, Ordering::AcqRel) {
                let _ = tx.send(In::Wake);
            }
        }
    }
}

/// The time one kind of callback (the database's answers, or the
/// network's) may take of the resources' thread. Only time limits them: as
/// many run as fit. They may take [`Turn::MOST`] at once, and it comes back
/// at one part in [`Turn::ONE_IN`] of the time that passes: 2 ms in every
/// 20 ms. A pass of the thread that was made for them counts as theirs
/// too, all of it, so answers that come one by one and wake the thread
/// each time cannot make it spin: past a tenth of its time they are taken
/// together. Players' events, timers and what goes to the games keep the
/// rest.
struct Turn {
    left: Duration,
    /// When `left` was last counted up.
    at: Instant,
    /// Callbacks wait for more time.
    more: bool,
    /// This pass is theirs: something was ready, or was waiting.
    theirs: bool,
    woken: Woken,
}

impl Turn {
    const MOST: Duration = Duration::from_millis(2);
    /// Less than this is not worth a turn.
    const LEAST: Duration = Duration::from_micros(250);
    const ONE_IN: u32 = 10;

    fn new(woken: Woken) -> Turn {
        Turn { left: Turn::MOST, at: Instant::now(), more: false, theirs: false, woken }
    }

    /// The time the callbacks may take now, if it is worth a turn.
    fn time(&mut self) -> Option<Duration> {
        let now = Instant::now();
        self.left = (self.left + (now - self.at) / Turn::ONE_IN).min(Turn::MOST);
        self.at = now;
        if self.left < Turn::LEAST {
            // `woken` stays as it is: once set, nothing wakes the thread
            // for this kind until it has time again.
            self.more |= self.woken.0.load(Ordering::Acquire);
            return None;
        }
        // From here on, what gets ready wakes the thread again.
        self.theirs = self.woken.0.swap(false, Ordering::AcqRel) || self.more;
        Some(self.left)
    }

    /// They took `time`; `more` if that ended it and some may still wait.
    fn took(&mut self, time: Duration, more: bool) {
        self.left = self.left.saturating_sub(time);
        self.more = more;
    }

    /// The rest of the pass took `time`.
    fn passed(&mut self, time: Duration) {
        if std::mem::take(&mut self.theirs) {
            self.left = self.left.saturating_sub(time);
        }
    }

    /// How long until callbacks that wait have time again; a tick if none
    /// waits.
    fn wait(&self) -> Duration {
        if self.more {
            Turn::LEAST.saturating_sub(self.left) * Turn::ONE_IN
        } else {
            TICK
        }
    }
}

fn round<'a, V>(
    running: &'a BTreeMap<String, V>,
    after: Option<&str>,
) -> impl Iterator<Item = (&'a String, &'a V)> + use<'a, V> {
    use std::ops::Bound::{Excluded, Included, Unbounded};
    let (later, earlier) = match after {
        Some(a) => (
            running.range::<str, _>((Excluded(a), Unbounded)),
            running.range::<str, _>((Unbounded, Included(a))),
        ),
        None => (
            running.range::<str, _>((Unbounded, Unbounded)),
            running.range::<str, _>((Unbounded, Excluded(""))),
        ),
    };
    later.chain(earlier)
}

/// Hides or shows each spectator that changed, then tells their game.
fn apply_watches(h: &Handle, out: Vec<spectate::Out>) {
    for o in out {
        // Back in sight before their game is told to come back.
        h.spectate(o.admin, o.target);
        h.emit(Target::Player(o.admin), larp_net::world::SPECTATE_EVENT, o.args);
    }
}

/// What the server knows of player `id` for the spectate rules.
fn watch_facts(h: &Handle, id: u32) -> Option<spectate::Facts> {
    let (_, pos) = h.player(id)?;
    Some(spectate::Facts {
        zone: h.zone(id)?,
        in_vehicle: h.in_vehicle(id).unwrap_or(false),
        pos,
        watching: h.spectating(id),
        takes: h.takes_spectate(id),
    })
}

/// `spectate` and `spectating` for resource copy `owner`.
fn spectate_api(vm: &Vm, handle: &Handle, all: &std::rc::Rc<std::cell::RefCell<spectate::Watches>>, owner: u64) -> Result<(), String> {
    let (h, state) = (handle.clone(), all.clone());
    // Applied, sent and told at the host's next pass (20 ms at most): the
    // scripts' events are not fired from inside a script's call.
    vm.function("", "spectate", move |_, (admin, target): (u32, Option<u32>)| {
        let done = match target {
            Some(t) => state.borrow_mut().start(owner, admin, t, |p| watch_facts(&h, p)),
            None if state.borrow_mut().stop(admin) => Ok(()),
            None => Err("not spectating"),
        };
        Ok(match done {
            Ok(()) => (true, None),
            Err(why) => (false, Some(why)),
        })
    })?;
    let state = all.clone();
    vm.function("", "spectating", move |_, id: u32| Ok(state.borrow().spectating(id)))?;
    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod folders_tests;

#[cfg(test)]
mod store_tests;

#[cfg(test)]
mod car_fuel_tests;

#[cfg(test)]
mod car_props_tests;
#[cfg(test)]
mod describe_tests;

#[cfg(test)]
mod down_tests;

#[cfg(test)]
mod drain_tests;

#[cfg(test)]
mod world_cars_tests;

#[cfg(test)]
pub(crate) fn database_fixture(dir: &Path) -> Result<Vec<String>, String> {
    let (manifest, fx) = fivem::load(dir, "fxmanifest.lua")?;
    assert!(fx.notes.is_empty(), "{:?}", fx.notes);
    Ok(manifest.server_scripts)
}

#[cfg(test)]
mod wanted_tests {
    use super::*;
    use larp_net::server::{ServerOptions, start};
    use larp_net::{Client, Identity};

    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_resource(tag: &str, script: &str) -> TempDir {
        let root = std::env::temp_dir().join(format!("sixm-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("resources").join("police");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("resource.toml"),
            "server_scripts = [\"server.luau\"]\n",
        )
        .unwrap();
        std::fs::write(dir.join("server.luau"), script).unwrap();
        TempDir(root)
    }

    /// A resource that asks twenty times, each time from the callback of
    /// the answer before, and says how long all of it took. One ask goes
    /// first and is not timed: opening the database or the first connection
    /// can take a slow machine longer than all twenty answers.
    fn chain(tag: &str, ask: &str) -> f64 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let script = format!(
            "local PORT, n, t0 = {port}, 0, now()
            local function step()
                n = n + 1
                if n == 2 then t0 = now() end
                if n > 21 then print('CHAIN:' .. (now() - t0)) return end
                {ask}
            end
            step()"
        );
        let root = temp_resource(tag, &script);
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut asked = [0; 1024];
                let _ = stream.read(&mut asked);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
            }
        });
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            max_players: 8,
            ..Default::default()
        };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let logs = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log_sink = logs.clone();
        let dir = root.0.join("resources");
        let net = crate::network::Settings {
            allow: vec![format!("127.0.0.1:{port}")],
            local_per_second: 1000,
            ..Default::default()
        };
        let resources = Resources::configured(
            crate::database::Engine::new(dir.join("../data"), Default::default()),
            crate::network::Engine::new(Some(net)).unwrap(),
            &server,
            dir,
            Admins::default(),
            Default::default(),
            false,
            move |line| log_sink.lock().unwrap().push(line),
        );
        let until = Instant::now() + Duration::from_secs(10);
        let took = loop {
            let said = logs.lock().unwrap().iter().find_map(|l| {
                l.split_once("CHAIN:").map(|(_, t)| t.trim().parse::<f64>().unwrap())
            });
            if let Some(took) = said {
                break took;
            }
            assert!(Instant::now() < until, "{:?}", logs.lock().unwrap());
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(resources.settle(Duration::from_secs(2)));
        drop((resources, server));
        took
    }

    #[test]
    fn callbacks_get_a_tenth_of_the_time_and_a_flood_wakes_the_thread_once() {
        let (tx, rx) = mpsc::channel();
        let woken = Woken::default();
        let wake = woken.waker(&tx);
        let flood = || (0..1000).for_each(|_| wake());
        let mut turn = Turn::new(woken);
        // However many are ready, one message wakes the thread.
        flood();
        assert_eq!(rx.try_iter().count(), 1);
        assert_eq!(turn.wait(), TICK);
        // It looks, with all its time. The callbacks take little, but the
        // pass was made for them: the rest of it is theirs too.
        let time = turn.time().unwrap();
        assert!(time > Turn::MOST - Turn::LEAST && time <= Turn::MOST, "{time:?}");
        turn.took(Duration::from_micros(100), false);
        turn.passed(Duration::from_micros(400));
        let left = turn.left;
        assert!(left <= Turn::MOST - Duration::from_micros(500), "{left:?}");
        // A pass for something else is not: a player's event, a tick.
        assert!(turn.time().is_some());
        turn.took(Duration::ZERO, false);
        turn.passed(Duration::from_micros(400));
        assert!(turn.left >= left, "{:?}", turn.left);
        // They use their time up.
        let time = turn.time().unwrap();
        turn.took(time, true);
        // What gets ready now wakes the thread again, once. It has no time
        // for it:
        flood();
        assert_eq!(rx.try_iter().count(), 1);
        assert!(turn.time().is_none());
        // so nothing wakes it for more until it had some: it sleeps, and for
        // no longer than it takes to earn the least worth a turn.
        flood();
        assert_eq!(rx.try_iter().count(), 0);
        let wait = turn.wait();
        assert!(!wait.is_zero() && wait <= Turn::LEAST * Turn::ONE_IN, "{wait:?}");
        std::thread::sleep(wait);
        let time = turn.time().unwrap();
        assert!(time >= Turn::LEAST && time < Turn::MOST, "{time:?}");
        flood();
        assert_eq!(rx.try_iter().count(), 1);
        // Nothing left to run: back to the tick.
        turn.took(Duration::ZERO, false);
        assert_eq!(turn.wait(), TICK);
    }

    /// The fastest of the chains run until one took less than `under`, or
    /// 10 s passed. A busy machine may hold up any one chain, so it gets
    /// more tries; a thread that is not woken can never go under 0.4 s, so
    /// no number of tries passes it.
    fn fastest_chain(tag: &str, ask: &str, under: f64) -> f64 {
        let start = Instant::now();
        let mut best = f64::INFINITY;
        while best >= under && start.elapsed() < Duration::from_secs(10) {
            best = best.min(chain(tag, ask));
        }
        best
    }

    // Without being woken, each answer waits for the next tick: twenty of
    // them take 0.4 s.
    #[test]
    fn a_reply_wakes_the_thread_for_its_callback() {
        let took = fastest_chain(
            "wake-http",
            "http.request('http://127.0.0.1:' .. PORT .. '/', step)",
            0.3,
        );
        assert!(took < 0.3, "twenty requests, one after another: {took} s");
    }

    #[test]
    fn a_database_answer_wakes_the_thread_for_its_callback() {
        let took = fastest_chain("wake-db", "db.scalar('SELECT 1', step)", 0.3);
        assert!(took < 0.3, "twenty queries, one after another: {took} s");
    }

    #[test]
    fn wanted_script_apis_control_world_zones_and_players() {
        let script = r#"
register_command("check_world", function()
    local w = world.get()
    assert(w.wanted == true and w.wanted_ai == true, "default wanted")
    assert(w.max_wanted == 6, "default max_wanted")

    assert(world.set_wanted_ai(false) == true)
    w = world.get()
    assert(w.wanted == false and w.wanted_ai == false, "disabled wanted")
    assert(w.max_wanted == 6, "default max_wanted preserved")

    assert(world.set_wanted_ai(true) == true)
    w = world.get()
    assert(w.wanted == true and w.wanted_ai == true, "re-enabled wanted")
    assert(w.max_wanted == 6, "default max_wanted preserved")

    local ok, err = world.set_max_wanted(3)
    assert(ok == true and err == nil, "set_max_wanted(3)")
    assert(world.get().max_wanted == 3, "updated max_wanted")

    ok, err = world.set_max_wanted(0)
    assert(ok == true and err == nil, "set_max_wanted(0)")
    assert(world.get().max_wanted == 0)

    ok, err = world.set_max_wanted(6)
    assert(ok == true and err == nil, "set_max_wanted(6)")
    assert(world.get().max_wanted == 6)

    for _, bad in ipairs({ -1, 7, 2.5, 0/0, math.huge, "3", true }) do
        ok, err = world.set_max_wanted(bad)
        assert(ok == false and err == "expected a whole number from 0 to 6", "reject " .. tostring(bad))
    end
    ok, err = world.set_max_wanted(nil)
    assert(ok == false and err == "expected a whole number from 0 to 6", "reject nil")
    assert(world.get().max_wanted == 6, "invalid calls keep max_wanted")

    assert(world.set_max_wanted(4) == true)
    assert(world.set_wanted_ai(false) == true)
    w = world.get()
    assert(w.wanted_ai == false and w.max_wanted == 4, "disabling keeps max_wanted")
    assert(world.set_wanted_ai(true) == true)
    assert(world.get().max_wanted == 4, "re-enabling keeps explicit max_wanted")
    assert(world.set_max_wanted(6) == true)
end)

register_command("check_zone", function(_, args)
    local zone = tonumber(args[1])
    local mode = args[2]
    if mode == "on" then
        set_zone_wanted(zone, true)
    elseif mode == "off" then
        set_zone_wanted(zone, false)
    else
        set_zone_wanted(zone, nil)
    end
end)

register_command("check_player", function(_, args)
    local id = tonumber(args[1])
    assert(wanted.get(99999) == nil, "absent player get")
    assert(wanted.set(99999, 2) == false, "absent player set")
    assert(wanted.clear(99999) == false, "absent player clear")

    assert(wanted.get(id) == 0, "initial wanted level")
    assert(wanted.set(id, 6) == true, "set wanted level")
    assert(wanted.get(id) == 0, "waits for client report without optimistic drift")
    assert(wanted.clear(id) == true, "clear wanted level")
    assert(wanted.get(id) == 0, "cleared wanted level")

    for _, bad in ipairs({ -1, 7, 2.5 }) do
        local ok, err = pcall(wanted.set, id, bad)
        assert(
            ok == false and string.find(tostring(err), "wanted level must be between 0 and 6", 1, true),
            "reject " .. tostring(bad)
        )
    end
end)
"#;
        let root = temp_resource("wanted-api", script);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            max_players: 8,
            ..Default::default()
        };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let logs = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log_sink = logs.clone();
        let resources = Resources::start(
            &server,
            root.0.join("resources"),
            Admins::default(),
            move |line| log_sink.lock().unwrap().push(line),
        );
        assert!(resources.console("resources").contains("police"));

        let out = resources.console("check_world");
        assert_eq!(out, "", "logs: {:?}", logs.lock().unwrap());
        assert_eq!(server.world().wanted, Some(true));
        assert_eq!(server.world().max_wanted, Some(6));

        let handle = server.handle();
        assert_eq!(handle.zone_wanted(7), None);
        assert_eq!(resources.console("check_zone 7 on"), "");
        assert_eq!(handle.zone_wanted(7), Some(true));
        assert_eq!(resources.console("check_zone 7 off"), "");
        assert_eq!(handle.zone_wanted(7), Some(false));
        assert_eq!(resources.console("check_zone 7 inherit"), "");
        assert_eq!(handle.zone_wanted(7), None);

        let addr = server.addr.to_string();
        let client = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while server.players().is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        let id = server
            .players()
            .into_iter()
            .next()
            .expect("player joined")
            .id;

        let out = resources.console(&format!("check_player {id}"));
        assert_eq!(out, "", "logs: {:?}", logs.lock().unwrap());
        // Once the client reports the new wanted level, wanted.get reflects it.
        client.wanted_changed(4);
        let until = Instant::now() + Duration::from_secs(5);
        while handle.wanted_level(id) != Some(4) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(handle.wanted_level(id), Some(4));
        client.wanted_changed(0);
        let until = Instant::now() + Duration::from_secs(5);
        while handle.wanted_level(id) != Some(0) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(handle.wanted_level(id), Some(0));
        assert!(resources.settle(Duration::from_secs(2)));
        drop((client, resources, server));
    }

    #[test]
    fn shop_robberies_reach_server_resources() {
        let script = r#"
local got = {}
on("shop_robbery", function(p, what)
    table.insert(got, { id = p.id, what = what })
end)
register_command("dump", function()
    print("DUMP:" .. json.encode(got))
end)
"#;
        let root = temp_resource("shop-robbery", script);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let logs = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log_sink = logs.clone();
        let resources = Resources::start(&server, root.0.join("resources"), Admins::default(), move |line| {
            log_sink.lock().unwrap().push(line)
        });
        let client = Client::connect(&server.addr.to_string(), "robber", Identity::generate().unwrap()).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        let mut seq = 1u32;
        let id = loop {
            client.send_state(larp_net::PlayerState { seq, pos: [10.0, 20.0, 30.0], health: 200, ..Default::default() });
            seq += 1;
            if let Some(p) = server.players().into_iter().next()
                && server.handle().player(p.id).and_then(|(_, pos)| pos).is_some()
            {
                break p.id;
            }
            assert!(Instant::now() < until, "the player never stood anywhere");
            std::thread::sleep(Duration::from_millis(20));
        };
        let rob = larp_net::robbery::EVENT;
        client.emit(rob, larp_net::robbery::ask([11.0, 20.0, 30.0], 7));
        let cash = larp_net::robbery::Loot { model: 0x00ab_cdef_0123_4567, at: [12.0, 21.0, 30.0], done: larp_net::robbery::GONE };
        client.emit(rob, larp_net::robbery::took(&[cash]));
        client.emit(rob, larp_net::robbery::took(&[cash]));
        client.command("dump");
        let until = Instant::now() + Duration::from_secs(10);
        let dump = loop {
            if let Some(json) = logs.lock().unwrap().iter().find_map(|l| l.split_once("DUMP:").map(|(_, j)| j.to_owned())) {
                break json;
            }
            assert!(Instant::now() < until, "no dump: {:?}", logs.lock().unwrap());
            std::thread::sleep(Duration::from_millis(10));
        };
        let events: Json = serde_json::from_str(&dump).unwrap();
        let events = events.as_array().expect("events");
        assert_eq!(events.len(), 2, "{events:?}");
        let start = &events[0]["what"];
        assert_eq!(events[0]["id"].as_f64(), Some(f64::from(id)));
        assert_eq!((start["kind"].as_str(), start["x"].as_f64(), start["room"].as_f64()), (Some("start"), Some(11.0), Some(7.0)));
        let loot = &events[1]["what"];
        assert_eq!((loot["kind"].as_str(), loot["robber"].as_f64(), loot["room"].as_f64()), (Some("loot"), Some(f64::from(id)), Some(7.0)));
        let things = loot["things"].as_array().expect("things");
        assert_eq!(things.len(), 1);
        assert_eq!(things[0]["model"], "00abcdef01234567");
        assert_eq!((things[0]["x"].as_f64(), things[0]["done"].as_f64()), (Some(12.0), Some(3.0)));
        assert!(resources.settle(Duration::from_secs(2)));
        drop((client, resources, server));
    }

    #[test]
    fn wanted_events_reach_server_resources() {
        let script = r#"
local got = {}
on("wanted_changed", function(p, info)
    table.insert(got, {
        kind = "wanted_changed",
        id = p.id,
        name = p.name,
        zone = p.zone,
        level = info.level,
        previous = info.previous,
    })
end)
on("player_busted", function(p, info)
    table.insert(got, {
        kind = "player_busted",
        id = p.id,
        name = p.name,
        zone = p.zone,
        x = info.x,
        y = info.y,
        z = info.z,
        wanted = info.wanted,
    })
end)
on("ped_killed", function(p, info)
    table.insert(got, {
        kind = "ped_killed",
        id = p.id,
        name = p.name,
        zone = p.zone,
        model = info.model,
        weapon = info.weapon,
        x = info.x,
        y = info.y,
        z = info.z,
        is_law = info.is_law,
    })
end)
register_command("dump", function()
    print("DUMP:" .. json.encode(got))
end)
"#;
        let root = temp_resource("wanted-events", script);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            max_players: 8,
            ..Default::default()
        };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let logs = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log_sink = logs.clone();
        let resources = Resources::start(
            &server,
            root.0.join("resources"),
            Admins::default(),
            move |line| log_sink.lock().unwrap().push(line),
        );
        assert!(resources.console("resources").contains("police"));

        let addr = server.addr.to_string();
        let client = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while server.players().is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        let player = server.players().into_iter().next().expect("player joined");
        assert!(server.handle().set_zone(player.id, 4));

        // Report a state near the bust and ped-kill coordinates so reach checks pass.
        let until = Instant::now() + Duration::from_secs(10);
        let mut seq = 1u32;
        while server
            .handle()
            .player(player.id)
            .and_then(|(_, pos)| pos)
            .is_none()
            && Instant::now() < until
        {
            client.send_state(larp_net::PlayerState {
                seq,
                pos: [10.0, 20.0, 30.0],
                ..Default::default()
            });
            seq += 1;
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            server
                .handle()
                .player(player.id)
                .and_then(|(_, pos)| pos)
                .is_some(),
            "server received player state",
        );

        client.wanted_changed(3);
        client.busted([10.0, 20.0, 30.0], 3);
        client.ped_killed(0x0011_2233_4455_6677, 0x4567, [1.5, -2.5, 3.25], true);
        client.ped_killed(0xabcd, 0, [0.0, 0.0, 0.0], false);
        client.command("dump");

        let until = Instant::now() + Duration::from_secs(10);
        let dump_line = loop {
            if let Some(json) = logs
                .lock()
                .unwrap()
                .iter()
                .find_map(|line| line.split_once("DUMP:").map(|(_, json)| json.to_owned()))
            {
                break json;
            }
            assert!(
                Instant::now() < until,
                "timed out waiting for dump output: {:?}",
                logs.lock().unwrap(),
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        let parsed: Json = serde_json::from_str(&dump_line).unwrap();
        let events = parsed.as_array().expect("events array");
        assert_eq!(events.len(), 5);

        assert_eq!(events[0]["kind"], "wanted_changed");
        assert_eq!(events[0]["id"].as_f64(), Some(f64::from(player.id)));
        assert_eq!(events[0]["name"], "alice");
        assert_eq!(events[0]["zone"].as_f64(), Some(4.0));
        assert_eq!(events[0]["level"].as_f64(), Some(3.0));
        assert_eq!(events[0]["previous"].as_f64(), Some(0.0));

        assert_eq!(events[1]["kind"], "player_busted");
        assert_eq!(events[1]["id"].as_f64(), Some(f64::from(player.id)));
        assert_eq!(events[1]["name"], "alice");
        assert_eq!(events[1]["zone"].as_f64(), Some(4.0));
        assert_eq!(events[1]["x"].as_f64(), Some(10.0));
        assert_eq!(events[1]["y"].as_f64(), Some(20.0));
        assert_eq!(events[1]["z"].as_f64(), Some(30.0));
        assert_eq!(events[1]["wanted"].as_f64(), Some(3.0));

        assert_eq!(events[2]["kind"], "wanted_changed");
        assert_eq!(events[2]["id"].as_f64(), Some(f64::from(player.id)));
        assert_eq!(events[2]["level"].as_f64(), Some(0.0));
        assert_eq!(events[2]["previous"].as_f64(), Some(3.0));

        assert_eq!(events[3]["kind"], "ped_killed");
        assert_eq!(events[3]["id"].as_f64(), Some(f64::from(player.id)));
        assert_eq!(events[3]["name"], "alice");
        assert_eq!(events[3]["zone"].as_f64(), Some(4.0));
        assert_eq!(events[3]["model"], "0011223344556677");
        assert_eq!(events[3]["weapon"].as_f64(), Some(f64::from(0x4567u32)));
        assert_eq!(events[3]["x"].as_f64(), Some(1.5));
        assert_eq!(events[3]["y"].as_f64(), Some(-2.5));
        assert_eq!(events[3]["z"].as_f64(), Some(3.25));
        assert_eq!(events[3]["is_law"], true);

        assert_eq!(events[4]["kind"], "ped_killed");
        assert_eq!(events[4]["model"], "000000000000abcd");
        assert_eq!(events[4]["weapon"].as_f64(), Some(0.0));
        assert_eq!(events[4]["x"].as_f64(), Some(0.0));
        assert_eq!(events[4]["y"].as_f64(), Some(0.0));
        assert_eq!(events[4]["z"].as_f64(), Some(0.0));
        assert_eq!(events[4]["is_law"], false);

        assert!(resources.settle(Duration::from_secs(2)));
        drop((client, resources, server));
    }

    #[test]
    fn a_shot_is_given_as_the_weapon_place_aim_and_count() {
        let shot = Shot { weapon: 7, at: [1.0, 2.0, 3.0], aim: Some([4.0, 5.0, 6.0]), in_car: false, count: 2 };
        let j = shot_json(&shot);
        assert_eq!((j["weapon"].as_u64(), j["in_car"].as_bool(), j["count"].as_u64()), (Some(7), Some(false), Some(2)));
        assert_eq!(j["at"], serde_json::json!([1.0, 2.0, 3.0]));
        assert_eq!(j["aim"], serde_json::json!([4.0, 5.0, 6.0]));
        // No aim is a missing field, not a zero place.
        assert!(shot_json(&Shot { aim: None, ..shot }).get("aim").is_none());
    }

    /// Drives one shooting player at `server` and returns what the resource
    /// printed after the shot reached it (`settle`) and `dump` ran.
    fn shoot_and_dump(tag: &str, script: &str) -> Vec<String> {
        let root = temp_resource(tag, script);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let logs = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log_sink = logs.clone();
        let resources = Resources::start(&server, root.0.join("resources"), Admins::default(), move |line| {
            log_sink.lock().unwrap().push(line)
        });
        let client = Client::connect(&server.addr.to_string(), "alice", Identity::generate().unwrap()).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while server.players().is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        let id = server.players().into_iter().next().expect("player joined").id;
        let mut seq = 1u32;
        // A resource that listens is waited for; one that does not, for a second of states.
        let end = if script.contains("player_fired") { until } else { Instant::now() + Duration::from_secs(1) };
        while !logs.lock().unwrap().iter().any(|l| l.contains("SHOT:")) && Instant::now() < end {
            client.send_state(larp_net::PlayerState {
                seq,
                pos: [10.0, 20.0, 30.0],
                health: 100,
                weapon: 0x99,
                flags: larp_net::proto::flags::SHOOTING,
                aim: [1.0, 1.0, 1.0],
                ..Default::default()
            });
            seq += 1;
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(server.handle().player(id).is_some_and(|(_, at)| at == Some([10.0, 20.0, 30.0])));
        assert!(resources.settle(Duration::from_secs(2)));
        let out = logs.lock().unwrap().clone();
        drop((client, resources, server));
        out
    }

    #[test]
    fn a_resource_that_listens_hears_player_fired() {
        let logs = shoot_and_dump(
            "fired-heard",
            r#"
on("player_fired", function(p, shot)
    print("SHOT:" .. json.encode({id = p.id, weapon = shot.weapon, at = shot.at, aim = shot.aim, in_car = shot.in_car, count = shot.count}))
end)
"#,
        );
        let line = logs.iter().find_map(|l| l.split_once("SHOT:").map(|(_, j)| j.to_owned())).expect("heard");
        let j: Json = serde_json::from_str(&line).unwrap();
        assert_eq!(j["weapon"].as_u64(), Some(0x99));
        // The script's JSON writes 10.0 as 10: compare as numbers.
        let list = |v: &Json| v.as_array().map(|a| a.iter().filter_map(Json::as_f64).collect::<Vec<_>>());
        assert_eq!(list(&j["at"]), Some(vec![10.0, 20.0, 30.0]));
        assert_eq!(list(&j["aim"]), Some(vec![1.0, 1.0, 1.0]));
        assert_eq!(j["in_car"], false);
        assert!(j["count"].as_u64().is_some_and(|n| n >= 1));
    }

    #[test]
    fn a_server_with_no_listener_hears_nothing_and_no_error() {
        let logs = shoot_and_dump("fired-unheard", "on(\"player_died\", function() end)\n");
        assert!(logs.iter().all(|l| !l.contains("SHOT:") && !l.contains("error")), "{logs:?}");
    }

    #[test]
    fn wanted_callbacks_respect_player_queue_budget() {
        let (player_queue, warnings) = PlayerQueueBudget::new();
        let (tx, rx) = mpsc::channel();
        let scripts = ToThread {
            tx,
            player_queue,
            pending_wanted: Mutex::default(),
            connecting: Default::default(),
            admitted: Default::default(),
        };
        let p1 = PlayerInfo {
            id: 1,
            name: "alice".into(),
            key: "k1".into(),
            fluxer: None,
        };
        let p2 = PlayerInfo {
            id: 2,
            name: "bob".into(),
            key: "k2".into(),
            fluxer: None,
        };

        let held = scripts.player_queue.reserve(p1.id, PLAYER_SHARE).unwrap();
        // Stateless ped_killed drops when the player's queue budget is full.
        scripts.ped_killed(&p1, 1, 2, [1.0, 2.0, 3.0], true);
        assert_eq!(warnings.try_iter().collect::<Vec<_>>(), [p1.id]);
        assert!(rx.try_recv().is_err());

        // Committed wanted edges under a full budget coalesce into one bounded
        // reconciliation item (never dropped and never growing unboundedly).
        scripts.wanted_changed(&p1, 2, 0);
        scripts.wanted_changed(&p1, 5, 2);
        scripts.wanted_changed(&p1, 3, 5);
        // An accepted arrest batch stays together atomically even at 0 free
        // budget and seals the prior reconciliation slot strictly before it.
        scripts.arrest(&p1, Some((4, 3)), [1.0, 2.0, 3.0], 4, 4);

        match rx.try_recv() {
            Ok(In::WantedReconcile(slot)) => {
                let c = slot.lock().unwrap().take().expect("coalesced state");
                assert_eq!((c.player.id, c.level, c.previous), (1, 3, 0));
            }
            Ok(_) => panic!("expected coalesced WantedReconcile first"),
            Err(e) => panic!("missing coalesced WantedReconcile: {e}"),
        }
        assert!(matches!(
            rx.try_recv(),
            Ok(In::Arrest {
                player,
                pre_bust: Some((4, 3)),
                wanted: 4,
                previous: 4,
                ..
            }) if player.id == 1
        ));
        assert!(rx.try_recv().is_err());

        // Coalesced round-trip (0 -> 4 -> 0) reconciles to a no-op (level == previous).
        scripts.wanted_changed(&p1, 4, 0);
        scripts.wanted_changed(&p1, 0, 4);
        match rx.try_recv() {
            Ok(In::WantedReconcile(slot)) => {
                let c = slot.lock().unwrap().take().expect("coalesced round-trip");
                assert_eq!((c.level, c.previous), (0, 0));
            }
            Ok(_) => panic!("expected WantedReconcile"),
            Err(e) => panic!("missing WantedReconcile: {e}"),
        }
        assert!(rx.try_recv().is_err());

        // A coalesced drop followed by an admitted edge once budget frees up
        // keeps exact FIFO order: reconcile(2<-0) then WantedChanged(3<-2).
        scripts.wanted_changed(&p1, 2, 0);
        drop(held);
        scripts.wanted_changed(&p1, 3, 2);
        match rx.try_recv() {
            Ok(In::WantedReconcile(slot)) => {
                let c = slot.lock().unwrap().take().expect("sealed reconcile");
                assert_eq!((c.level, c.previous), (2, 0));
            }
            Ok(_) => panic!("expected sealed WantedReconcile before admitted edge"),
            Err(e) => panic!("missing sealed WantedReconcile: {e}"),
        }
        assert!(matches!(
            rx.try_recv(),
            Ok(In::WantedChanged { player, level: 3, previous: 2, .. }) if player.id == 1
        ));
        assert!(rx.try_recv().is_err());

        // Another player's queue budget remains completely independent.
        scripts.wanted_changed(&p2, 2, 0);
        scripts.arrest(&p2, None, [4.0, 5.0, 6.0], 2, 2);
        scripts.ped_killed(&p2, 3, 4, [4.0, 5.0, 6.0], false);
        assert!(matches!(rx.try_recv(), Ok(In::WantedChanged { player, .. }) if player.id == 2));
        assert!(matches!(rx.try_recv(), Ok(In::Arrest { player, .. }) if player.id == 2));
        assert!(matches!(rx.try_recv(), Ok(In::PedKilled { player, .. }) if player.id == 2));
        assert!(rx.try_recv().is_err());

        assert_eq!(scripts.player_queue.charges().total, 0);
    }

    #[test]
    fn wanted_reconcile_handler_can_change_policy_while_queue_is_full() {
        let script = r#"
local seen = {}
on("wanted_changed", function(_p, info)
    table.insert(seen, tostring(info.previous) .. "->" .. tostring(info.level))
    if info.level == 3 then
        world.set_wanted_ai(false)
    end
end)
register_command("dump_reconcile", function()
    print("RECONCILE:" .. table.concat(seen, ","))
end)
"#;
        let root = temp_resource("wanted-reconcile-reentrant", script);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            max_players: 4,
            ..Default::default()
        };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let logs = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log_sink = logs.clone();

        let (tx, rx) = mpsc::channel();
        let (player_queue, warnings) = PlayerQueueBudget::new();
        server.set_scripts(Arc::new(ToThread {
            tx: tx.clone(),
            player_queue: player_queue.clone(),
            pending_wanted: Mutex::default(),
            connecting: Default::default(),
            admitted: Default::default(),
        }));
        let handle = server.handle();
        let dir = root.0.join("resources");
        let thread = std::thread::Builder::new()
            .name("test-reconcile-resources".into())
            .spawn(move || {
                Host::new(
                    crate::database::Engine::new(dir.join("../data"), Default::default()),
                    Default::default(),
                    handle,
                    dir,
                    Admins::default(),
                    Default::default(),
                    false,
                    Box::new(move |line| log_sink.lock().unwrap().push(line)),
                )
                .run(rx, warnings, Default::default())
            })
            .expect("test resources thread");
        let resources = Resources { tx };
        assert!(resources.console("resources").contains("police"));

        let addr = server.addr.to_string();
        let client = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        while server.players().is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        let player = server.players().into_iter().next().expect("player joined");

        // Hold alice's entire queue budget so both the initial wanted raise (0->3)
        // and the re-entrant policy clear (3->0) from inside the `wanted_changed`
        // handler take the `In::WantedReconcile` path on the same thread.
        let held = player_queue.reserve(player.id, PLAYER_SHARE).unwrap();
        assert!(server.world().effective_wanted());
        client.wanted_changed(3);

        // `world.set_wanted_ai(false)` runs only inside the Luau handler for `0->3`,
        // proving `In::WantedReconcile` fired and re-entered `ToThread` while `held`
        // still occupied 100% of alice's queue budget.
        let until = Instant::now() + Duration::from_secs(5);
        while server.world().effective_wanted() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!server.world().effective_wanted());
        assert_eq!(server.handle().wanted_level(player.id), Some(0));

        // `dump_reconcile` queues behind `In::WantedReconcile(3->0)` on `tx`.
        let _ = resources.console("dump_reconcile");
        drop(held);
        let until = Instant::now() + Duration::from_secs(5);
        let line = loop {
            if let Some(found) = logs
                .lock()
                .unwrap()
                .iter()
                .find_map(|l| l.split_once("RECONCILE:").map(|(_, v)| v.to_owned()))
            {
                break found;
            }
            assert!(
                Instant::now() < until,
                "timed out waiting for reconcile output (deadlock?): {:?}",
                logs.lock().unwrap(),
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(line, "0->3,3->0");

        assert!(resources.settle(Duration::from_secs(2)));
        drop((client, resources, server));
        thread.join().unwrap();
    }

    #[test]
    fn net_emit_rejects_reserved_fire_event() {
        let script = r#"
local ok, err = pcall(function()
    net.emit(-1, "sixm:fire", "start", 1, 0, 0, 0, 5, true)
end)
assert(not ok, "net.emit must reject sixm:fire")
assert(string.find(tostring(err), "sixm:fire", 1, true), tostring(err))
print("FIRE_RESERVED_OK")
"#;
        let root = temp_resource("fire-reserved", script);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            max_players: 4,
            ..Default::default()
        };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let logs = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log_sink = logs.clone();
        let resources = Resources::start(
            &server,
            root.0.join("resources"),
            Admins::default(),
            move |line| log_sink.lock().unwrap().push(line),
        );
        let until = Instant::now() + Duration::from_secs(5);
        while !logs
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("FIRE_RESERVED_OK"))
        {
            assert!(
                Instant::now() < until,
                "fire-reserved script did not confirm rejection: {:?}",
                logs.lock().unwrap()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(resources.settle(Duration::from_secs(2)));
        drop((resources, server));
    }
}
